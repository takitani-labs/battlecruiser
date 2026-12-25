//! The daemon owns the database, the conversations and every agent process.
macro_rules! log {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod agent;
mod core;
mod db;
mod folders;
mod hub;
pub mod phone;
mod pictures;
mod recent;
mod socket;
mod terminal;
mod worktree;

use anyhow::{Context, Result, anyhow, bail, ensure};
use bc_engine::Engine;
use bc_proto::{ClientMsg, encode, home};
use serde::Deserialize;
use std::fs::{self, File, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// For files that nobody needs once the daemon is gone.
const SCRATCH: &str = "scratch";
const DATABASE: &str = "state.db";

pub fn main(engines: Vec<Box<dyn Engine>>) -> Result<()> {
    main_with(engines, phone::Place::Tailnet)
}

pub fn main_with(engines: Vec<Box<dyn Engine>>, phones: phone::Place) -> Result<()> {
    let dir = home::home().context("There is no home directory")?;
    let path = home::socket(&dir);
    ensure!(
        path.as_os_str().len() <= 107,
        "The socket path is longer than 107 bytes"
    );
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [cmd] if cmd == "serve" => serve(&dir, &path, engines, phones),
        [cmd] if cmd == "stop" => stop(&path, false),
        [cmd, option] if cmd == "stop" && option == "--if-idle" => stop(&path, true),
        [cmd] if cmd == "upgrades" => upgrades(&dir.join(DATABASE)),
        _ => bail!("Usage: battlecruiserd serve | stop [--if-idle] | upgrades"),
    }
}

/// Says where `serve` would leave a copy of the data, if an older build wrote it. The window asks before it starts one.
fn upgrades(database: &Path) -> Result<()> {
    if let Some(backup) = db::upgrades(database).map_err(|error| cannot_open(database, &error))? {
        let mut out = io::stdout().lock();
        out.write_all(backup.as_os_str().as_bytes())?;
        out.write_all(b"\n")?;
    }
    Ok(())
}

fn cannot_open(database: &Path, why: &anyhow::Error) -> anyhow::Error {
    anyhow!("Can't open {}: {why}", database.display())
}

fn lock(dir: &Path) -> Result<Option<File>> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    let file = File::options()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(dir.join("lock"))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(200) => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(fs::TryLockError::WouldBlock) => return Ok(None),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

fn serve(
    dir: &Path,
    path: &Path,
    engines: Vec<Box<dyn Engine>>,
    phones: phone::Place,
) -> Result<()> {
    let guard = lock(dir).with_context(|| format!("Can't use {}", dir.display()))?;
    let Some(guard) = guard else {
        log!("A daemon is already running");
        return Ok(());
    };
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e.into());
    }
    let scratch = dir.join(SCRATCH);
    // A daemon that was killed left it.
    let _ = fs::remove_dir_all(&scratch);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&scratch)?;
    let exe = std::env::current_exe()?;
    let build = home::build_of(&exe)?;
    log!(
        "Starting battlecruiserd {} in {} with schema {}",
        env!("CARGO_PKG_VERSION"),
        dir.display(),
        db::VERSION
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(hub::serve(dir, path, Arc::new(engines), exe, build, phones));
    runtime.shutdown_timeout(Duration::from_millis(100));
    let _ = fs::remove_dir_all(&scratch);
    let _ = fs::remove_file(path);
    drop(guard);
    log!("Stopped battlecruiserd");
    result
}

/// What `stop` needs of `ServerMsg`. The code that reads all of it would be a twentieth of the daemon.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Refused { running: u32 },
    Stopping,
}

fn stop(path: &Path, if_idle: bool) -> Result<()> {
    let start = Instant::now();
    let mut stream = loop {
        match UnixStream::connect(path) {
            Ok(s) => break s,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(e) => return Err(e.into()),
        }
        let lock = match File::open(path.with_file_name("lock")) {
            Ok(lock) => lock,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
            Err(fs::TryLockError::WouldBlock) => {}
        }
        ensure!(
            start.elapsed() < Duration::from_secs(15),
            "Timed out waiting for the daemon socket"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    stream.write_all(&encode(&ClientMsg::Stop { if_idle }))?;
    let mut input = BufReader::new(stream);
    let mut line = String::new();
    input.by_ref().take(4096).read_line(&mut line)?;
    match serde_json::from_str(&line).ok() {
        Some(Answer::Stopping) => {
            io::copy(&mut input, &mut io::sink())?;
            Ok(())
        }
        Some(Answer::Refused { running }) => {
            let threads = if running == 1 { "thread" } else { "threads" };
            bail!("Something runs in {running} {threads}")
        }
        _ => bail!("The daemon did not answer the stop request"),
    }
}
