//! The daemon owns the database, the conversations and every agent process.
macro_rules! log {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod agent;
mod agents;
mod brief;
mod browser;
mod commands;
mod core;
mod db;
mod dictation;
mod files;
mod folders;
mod handover;
mod https;
mod hub;
mod links;
#[cfg(unix)]
mod machines;
mod orchestrators;
mod output;
#[cfg_attr(windows, path = "phone/windows.rs")]
pub mod phone;
mod pictures;
mod recent;
pub mod releases;
mod relocate;
mod sessions;
mod sign_in;
mod skills;
mod socket;
mod system;
mod terminal;
mod translation;
mod worktree;

use anyhow::{Context, Result, anyhow, bail, ensure};
use bc_engine::Engine;
use bc_engine::system::OsStrExt as _;
use bc_proto::{ClientMsg, PROTO, encode, home};
use handover::{Fd, HandOver};
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use system::{DirBuilderExt as _, OpenOptionsExt as _};

/// For files that nobody needs once the daemon is gone.
const SCRATCH: &str = "scratch";
const DATABASE: &str = "state.db";
const USAGE: &str = "Usage: battlecruiserd serve | stop [--if-idle] | upgrades | agents | links | run (--host NAME | --auto [--docker] | --host auto [--docker]) -- COMMAND [ARG...]";
const HELP: &str = "Run battlecruiserd agents to learn how to open threads and send messages.
Run battlecruiserd links to add, list or sync links in the inbox.
Run battlecruiserd run --host NAME -- COMMAND [ARG...] to check this working copy over SSH.
Use --host auto to choose a mapped remote with the command available and spare CPU and memory.
Use run --auto -- COMMAND at the Git root to include this computer when Auto builds and tests is on.
Add --docker after --auto or --host auto for scripts that need Docker. Auto detects docker and docker-compose directly.

  serve           Start the daemon
  stop            Stop the daemon
  stop --if-idle  Stop the daemon only if it is idle
  upgrades        Show where a database upgrade would save a backup";

pub fn main(engines: Vec<Box<dyn Engine>>) -> Result<()> {
    main_with(
        engines,
        phone::Place::default(),
        Some(releases::Place::default()),
    )
}

pub fn main_with(
    engines: Vec<Box<dyn Engine>>,
    phones: phone::Place,
    releases: Option<releases::Place>,
) -> Result<()> {
    system::hear_signals()?;
    home::name_the_person();
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [cmd] if cmd == "--help" || cmd == "-h" => {
            writeln!(io::stdout(), "{USAGE}\n\n{HELP}")?;
            return Ok(());
        }
        #[cfg(unix)]
        [cmd, args @ ..] if cmd == "run" => std::process::exit(machines::checks::send(args)?),
        #[cfg(unix)]
        [cmd] if cmd == "receive-check" => std::process::exit(machines::checks::receive(false)?),
        #[cfg(unix)]
        [cmd, flag] if cmd == "receive-check" && flag == "--probe" => {
            std::process::exit(machines::checks::receive(true)?)
        }
        #[cfg(unix)]
        [cmd, args @ ..] if cmd == "teleport" => return machines::teleport::launch(args),
        #[cfg(unix)]
        [cmd] if cmd == "teleport-worker" => return machines::teleport::receive(),
        [cmd, args @ ..] if cmd == "agents" => return agents::main(args),
        [cmd, args @ ..] if cmd == "links" => return links::cli::main(args),
        _ => {}
    }
    let (dir, path) = paths()?;
    match args.as_slice() {
        [cmd] if cmd == "serve" => serve(&dir, &path, engines, phones, releases, None),
        [cmd] if cmd == "stop" => stop(&path, false),
        [cmd, option] if cmd == "stop" && option == "--if-idle" => stop(&path, true),
        [cmd] if cmd == "upgrades" => upgrades(&dir.join(DATABASE)),
        // A build writes the daemon and the window one after the other. In between they do not fit.
        [cmd, theirs] if cmd == "upgrades" => {
            let theirs = theirs.to_string_lossy();
            ensure!(
                theirs == PROTO.to_string(),
                "The daemon that lies there speaks protocol {PROTO} and the window {theirs}. The build may not be done yet"
            );
            upgrades(&dir.join(DATABASE))
        }
        // These two are for a daemon that makes way for this one.
        [cmd] if cmd == "rehearse" => handover::rehearse(&dir, &engines),
        [cmd, file] if cmd == "take-over" => {
            let taken = HandOver::receive(&file.to_string_lossy())?;
            serve(&dir, &path, engines, phones, releases, Some(taken))
        }
        _ => bail!(USAGE),
    }
}

fn paths() -> Result<(PathBuf, PathBuf)> {
    let dir = home::home().context("There is no home directory")?;
    let path = home::socket(&dir);
    ensure!(
        path.as_os_str().len() <= system::SOCKET_PATH,
        "The socket path is longer than {} bytes",
        system::SOCKET_PATH
    );
    Ok((dir, path))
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
    system::set_mode(dir, 0o700)?;
    let file = File::options()
        // Windows locks only what can be read.
        .read(true)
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
    releases: Option<releases::Place>,
    taken: Option<HandOver>,
) -> Result<()> {
    let (guard, exe, build) = match &taken {
        Some(taken) => (
            taken.lock.take().into(),
            taken.exe.clone(),
            taken.build.clone(),
        ),
        None => {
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
            let exe = std::env::current_exe()?;
            let build = home::build_of(&exe)?;
            (guard, exe, build)
        }
    };
    let runs = system::own_program(dir);
    let scratch = dir.join(SCRATCH);
    // A daemon that was killed left it.
    let _ = fs::remove_dir_all(&scratch);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&scratch)?;
    log!(
        "{} battlecruiserd {} in {} with schema {}",
        if taken.is_some() {
            "Going on as"
        } else {
            "Starting"
        },
        env!("CARGO_PKG_VERSION"),
        dir.display(),
        db::VERSION
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let serving = hub::serve(
        dir,
        path,
        Arc::new(engines),
        exe.clone(),
        build.clone(),
        (phones, releases),
        taken,
    );
    let result = runtime.block_on(serving);
    runtime.shutdown_timeout(Duration::from_millis(100));
    let _ = fs::remove_dir_all(&scratch);
    let result = match result {
        // From the main thread, or the agents would get the signal that the one who started them is gone.
        Ok(Some(next)) => {
            let this = HandOver {
                exe,
                build,
                lock: Fd::leave(guard),
                listener: next.listener,
                core: next.core,
                shells: next.shells,
            };
            return Err(this.send(&next.program, &runs));
        }
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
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
        match home::connect(path) {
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
            // Its end is what we wait for, however the connection breaks.
            let _ = io::copy(&mut input, &mut io::sink());
            Ok(())
        }
        Some(Answer::Refused { running }) => {
            let threads = if running == 1 { "thread" } else { "threads" };
            bail!("Something runs in {running} {threads}")
        }
        _ => bail!("The daemon did not answer the stop request"),
    }
}
