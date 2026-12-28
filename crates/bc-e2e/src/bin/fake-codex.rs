//! Replays the recording that the account's file "fixture" names. Keeps an empty file for each conversation where
//! Codex keeps it, and opens none without its file. Writes how it was started to "launch.json" and every line it was
//! told to "told.ndjson". What was in "/home/me" when it was recorded is in HOME.
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

fn main() -> Result<ExitCode> {
    let account = PathBuf::from(env::var_os("CODEX_HOME").context("missing test account")?);
    let cwd = env::current_dir()?;
    if cwd.ends_with(Path::new("scratch").join("brief")) && !account.join("brief_fixture").is_file()
    {
        return Ok(ExitCode::SUCCESS);
    }
    let name = fs::read_to_string(account.join("fixture"))?;
    let name = name.trim();
    ensure!(
        name.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_/.".contains(&b)),
        "invalid fixture name"
    );
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bc-engine-codex/tests/fixtures")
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

    let home = env::var("HOME")?;
    let mut told = fs::File::options()
        .create(true)
        .append(true)
        .open(account.join("told.ndjson"))?;
    let mut input = io::stdin().lock().lines();
    let mut output = io::stdout().lock();
    let mut ids = HashMap::new();
    let mut opened = Value::Null;
    for line in recording.lines() {
        let line = line?;
        let record: Value = serde_json::from_str(&line)?;
        if let Some(expected) = record.get("in") {
            let Some(line) = input.next() else {
                return Ok(ExitCode::SUCCESS);
            };
            let line = line?;
            writeln!(told, "{line}")?;
            let actual = serde_json::from_str(&line)?;
            match_input(expected, &actual, &mut ids)?;
            if actual["params"]["cwd"].is_string() {
                opened = actual;
            }
        } else if let Some(frame) = record.get("out") {
            if let Some(path) = frame["result"]["thread"]["path"].as_str() {
                keep(&account, path, &opened)?;
            }
            let mut frame = frame.to_string();
            for (old, new) in &ids {
                frame = frame.replace(old, new);
            }
            frame = frame.replace("/home/me/", &format!("{home}/"));
            writeln!(output, "{frame}")?;
        } else if let Some(error) = record["err"].as_str() {
            writeln!(io::stderr(), "{error}")?;
        } else if let Some(code) = record["exit"].as_i64() {
            if code == -9 {
                unsafe { libc::raise(libc::SIGKILL) };
            }
            return Ok(ExitCode::from(u8::try_from(code)?));
        } else {
            bail!("invalid recording");
        }
    }
    bail!("recording ended without an exit")
}

fn keep(account: &Path, recorded: &str, opened: &Value) -> Result<()> {
    let (_, inside) = recorded.split_once("/sessions/").context("unknown path")?;
    let file = account.join("sessions").join(inside);
    if opened["method"] != "thread/resume" {
        fs::create_dir_all(file.parent().context("unknown path")?)?;
        fs::write(file, "")?;
        return Ok(());
    }
    let given = opened["params"]["path"].as_str().map(PathBuf::from);
    let file = given.unwrap_or(file);
    ensure!(file.is_file(), "no rollout found at {}", file.display());
    Ok(())
}

fn match_input(expected: &Value, actual: &Value, ids: &mut HashMap<String, String>) -> Result<()> {
    ensure!(actual["method"] == expected["method"], "unexpected method");
    ensure!(actual["id"] == expected["id"], "unexpected number");
    for key in ["threadId", "clientUserMessageId"] {
        let (old, new) = (&expected["params"][key], &actual["params"][key]);
        ensure!(old.is_string() == new.is_string(), "unexpected {key}");
        if let (Some(old), Some(new)) = (old.as_str(), new.as_str()) {
            let known = ids.entry(old.into()).or_insert_with(|| new.into());
            ensure!(known == new, "wrong {key}");
        }
    }
    Ok(())
}
