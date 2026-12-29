use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File};
use std::io::{self, BufRead, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use std::time::{Duration, Instant};

static LOG: AtomicI32 = AtomicI32::new(-1);

extern "C" fn ignore(_: i32) {
    unsafe {
        libc::write(LOG.load(Relaxed), b"term\n".as_ptr().cast(), 5);
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let script = args.next().context("No script")?;
    let mut log = File::options().append(true).create(true).open("order")?;
    LOG.store(log.as_raw_fd(), Relaxed);
    if script == "child" {
        unsafe {
            libc::signal(libc::SIGTERM, ignore as *const () as libc::sighandler_t);
        }
        // Whoever sees the file can end this process at once.
        fs::write("child-new", std::process::id().to_string())?;
        fs::rename("child-new", "child")?;
        loop {
            unsafe {
                libc::pause();
            }
        }
    }
    ensure!(
        std::env::vars()
            .filter(|(name, _)| !name.starts_with("BATTLECRUISER"))
            .count()
            == 1
            && std::env::var("ONLY")? == "test-secret",
        "Unexpected environment"
    );
    let resume = args.next().unwrap_or_default();
    let script = Path::new(&script);
    let account = script
        .parent()
        .and_then(|p| p.file_name())
        .context("Missing account")?
        .to_string_lossy();
    writeln!(log, "start {account}")?;
    fs::write(format!("pid-{account}"), std::process::id().to_string())?;
    let stdin = io::stdin();
    let mut input = stdin.lock().lines();
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut child = None;
    for line in fs::read_to_string(script)?.lines() {
        let (action, value) = line.split_once(' ').unwrap_or((line, ""));
        match action {
            "in" => {
                ensure!(
                    input.next().transpose()?.as_deref() == Some(value),
                    "Unexpected input"
                );
                writeln!(log, "input")?;
            }
            "resume" => ensure!(resume == value, "Unexpected session"),
            "out" => writeln!(output, "{}", serde_json::to_string(value)?)?,
            "raw" => writeln!(output, "{value}")?,
            // The next one ends the line.
            "half" => write!(output, "{value}")?,
            "long" => {
                let all = vec![b'x'; value.parse()?];
                output.write_all(&all)?;
                writeln!(output)?;
            }
            "repeat" => {
                let (count, text) = value.split_once(' ').context("No count")?;
                let line = serde_json::to_string(text)?;
                for _ in 0..count.parse::<usize>()? {
                    writeln!(output, "{line}")?;
                }
            }
            "err" => eprintln!("{value}"),
            "touch" => fs::write(value, "")?,
            "gate" => {
                let end = Instant::now() + Duration::from_secs(15);
                while !Path::new(value).exists() {
                    ensure!(Instant::now() < end, "Gate timed out");
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            "partial" => {
                let line = input.next().transpose()?.context("Missing input")?;
                ensure!(
                    line.len() < value.parse::<usize>()?,
                    "Received the whole message"
                );
            }
            "eof" => {
                ensure!(input.next().is_none(), "Expected EOF");
                writeln!(log, "eof")?;
            }
            "ignore" => unsafe {
                libc::signal(libc::SIGTERM, ignore as *const () as libc::sighandler_t);
            },
            "hold" => loop {
                unsafe {
                    libc::pause();
                }
            },
            "child" => {
                let mut command = std::process::Command::new(std::env::current_exe()?);
                if value == "own-group" {
                    command.process_group(0);
                }
                child = Some(command.arg("child").spawn()?)
            }
            "run" => {
                let mut command = std::process::Command::new("sh");
                child = Some(command.args(["-c", value]).process_group(0).spawn()?)
            }
            "exit" => std::process::exit(value.parse()?),
            _ => bail!("Bad script"),
        }
        output.flush()?;
    }
    if let Some(mut child) = child {
        let _ = child.try_wait()?;
    }
    writeln!(log, "end {account}")?;
    Ok(())
}
