//! Replays the recording that the account's file "fixture" names. Writes how it was started to "launch.json" and
//! every line it was told to "told.ndjson". Output that the recording has in files is in the folder that the account's
//! file "tasks" names. No program ends while the account has a file "runs".
//! To sign in works when the account's file "login" is empty. It waits while that says "waits", and fails with any other
//! words.
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json, value::RawValue};
use std::collections::HashMap;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use std::{env, fs};

fn sign_in(account: &Path) -> Result<ExitCode> {
    fs::write(account.join("login.pid"), std::process::id().to_string())?;
    println!("Opening browser to sign in…");
    loop {
        match fs::read_to_string(account.join("login"))?.trim() {
            "" => return Ok(ExitCode::SUCCESS),
            "waits" => std::thread::sleep(Duration::from_millis(1)),
            why => {
                eprintln!("\x1b[31m{why}\x1b[0m\n");
                return Ok(ExitCode::FAILURE);
            }
        }
    }
}

fn main() -> Result<ExitCode> {
    let account = env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| Path::new(&p).join(".claude")))
        .context("missing test account")?;
    if env::args().skip(1).eq(["auth", "login"]) {
        return sign_in(&account);
    }
    let cwd = env::current_dir()?;
    if cwd.ends_with(Path::new("scratch").join("brief")) && !account.join("brief_fixture").is_file()
    {
        return Ok(ExitCode::SUCCESS);
    }
    let name = fs::read_to_string(account.join("fixture"))?;
    let name = name.trim();
    ensure!(
        name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "invalid fixture name"
    );
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bc-engine-claude/tests/fixtures")
        .join(format!("{name}.ndjson"));
    let recording = BufReader::new(fs::File::open(path)?);
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().ok())
        .collect::<Option<Vec<_>>>()
        .context("invalid argument")?;
    let cwd = env::current_dir()?;
    fs::write(
        account.join("launch.json"),
        serde_json::to_vec(&json!({
            "cwd": cwd.to_str().context("invalid working directory")?, "args": args
        }))?,
    )?;

    let mut told = fs::File::options()
        .create(true)
        .append(true)
        .open(account.join("told.ndjson"))?;
    let mut input = io::stdin().lock().lines();
    let mut output = io::stdout().lock();
    let tasks = fs::read_to_string(account.join("tasks")).ok();
    let mut ids = HashMap::new();
    for line in recording.lines() {
        let line = line?;
        let record: HashMap<&str, &RawValue> = serde_json::from_str(&line)?;
        if let Some(expected) = record.get("in") {
            let Some(line) = input.next() else {
                return Ok(ExitCode::SUCCESS);
            };
            let line = line?;
            writeln!(told, "{line}")?;
            let expected = serde_json::from_str(expected.get())?;
            match_input(&expected, &serde_json::from_str(&line)?, &mut ids)?;
        } else if let Some(raw) = record.get("out") {
            // Re-encoding an entire frame can round the recorded costs.
            let mut frame = raw.get().to_owned();
            for (old, new) in &ids {
                frame = frame.replace(&serde_json::to_string(old)?, &serde_json::to_string(new)?);
            }
            if let Some(tasks) = &tasks {
                frame = frame.replace("/tmp/claude-1000/-home-dev-demo", tasks);
            }
            while frame.contains(r#""subtype":"task_notification""#)
                && account.join("runs").exists()
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            writeln!(output, "{frame}")?;
        } else if let Some(error) = record.get("err") {
            writeln!(
                io::stderr(),
                "{}",
                serde_json::from_str::<String>(error.get())?
            )?;
        } else if let Some(exit) = record.get("exit") {
            let code: i32 = serde_json::from_str(exit.get())?;
            if code == -9 {
                #[cfg(unix)]
                unsafe {
                    libc::raise(libc::SIGKILL)
                };
            }
            return Ok(ExitCode::from(u8::try_from(code)?));
        } else {
            bail!("invalid recording");
        }
    }
    bail!("recording ended without an exit")
}

fn match_input(expected: &Value, actual: &Value, ids: &mut HashMap<String, String>) -> Result<()> {
    ensure!(actual["type"] == expected["type"], "unexpected input kind");
    let key = match expected["type"].as_str() {
        Some("user") => "uuid",
        Some("control_request") => {
            ensure!(
                actual["request"]["subtype"] == expected["request"]["subtype"],
                "unexpected control request"
            );
            if let Some(id) = expected["request"]["message_uuid"].as_str()
                && let Some(mapped) = ids.get(id)
            {
                ensure!(
                    actual["request"]["message_uuid"] == *mapped,
                    "wrong message cancelled"
                );
            }
            "request_id"
        }
        Some("control_response") => {
            ensure!(
                actual["response"]["request_id"] == expected["response"]["request_id"],
                "wrong question answered"
            );
            return Ok(());
        }
        _ => bail!("unknown input"),
    };
    let old = expected[key].as_str().context("missing recorded id")?;
    let new = actual[key].as_str().context("missing input id")?;
    ids.insert(old.into(), new.into());
    Ok(())
}
