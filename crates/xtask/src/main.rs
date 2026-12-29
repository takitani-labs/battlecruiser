mod process;
mod report;
mod sway;

use anyhow::{Context as _, Result, bail, ensure};
use bc_proto::{Call, ClientMsg, Feature, PROTO, Reply, ServerMsg, encode, home};
use process::{Children, Process, pause};
use report::{Draws, Launch, Report};
use std::io::{BufRead as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};
use std::{env, fs, io};
use sway::{Sway, isolated};

#[derive(Clone, Copy, PartialEq)]
enum Daemon {
    Fake,
    Real,
}

struct Options {
    daemon: Daemon,
    quick: bool,
    runs: Option<usize>,
    bin_dir: Option<PathBuf>,
    out: Option<PathBuf>,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = Self {
            daemon: Daemon::Real,
            quick: false,
            runs: None,
            bin_dir: None,
            out: None,
        };
        while let Some(flag) = args.next() {
            if flag == "--quick" {
                options.quick = true;
                continue;
            }
            let mut value = || args.next().with_context(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--daemon" => {
                    options.daemon = match value()?.as_str() {
                        "fake" => Daemon::Fake,
                        "real" => Daemon::Real,
                        _ => bail!("--daemon must be fake or real"),
                    }
                }
                "--runs" => options.runs = Some(value()?.parse()?),
                "--bin-dir" => options.bin_dir = Some(value()?.into()),
                "--out" => options.out = Some(value()?.into()),
                _ => bail!("unknown option {flag}"),
            }
        }
        ensure!(options.runs != Some(0), "--runs must be at least 1");
        Ok(options)
    }

    fn runs(&self) -> usize {
        self.runs.unwrap_or(if self.quick { 3 } else { 20 })
    }

    fn idle_seconds(&self) -> usize {
        if self.quick { 3 } else { 10 }
    }

    /// The sidebar has 1,000 rows at 72 px each. Thread 10 starts at its newest turn, and so does the tab with the 700
    /// pictures of thread 21.
    fn script(&self) -> String {
        let idle = self.idle_seconds() * 1000;
        let (sidebar, thread) = if self.quick { (20, 30) } else { (300, 300) };
        format!(
            "open:9,wait:300,key:shift-f6:1,wait:1000,idle:{idle},\
             scroll:120:300:{sidebar}:-240,scroll:120:300:{sidebar}:240,\
             open:10,load:10,wait:500,scroll:600:300:{thread}:160,\
             open:8,wait:500,send:8,paste:8,\
             open:21,wait:500,key:ctrl-shift-g:1,wait:2000,scroll:1300:300:{thread}:160"
        )
    }
}

fn main() -> Result<ExitCode> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("perf") => process::supervise(),
        Some("measure") => {
            let options = Options::parse(args)?;
            let dir = process::scratch()?;
            let children = Children::own()?;
            let report = measure(&options, &dir);
            drop(children);
            fs::remove_dir_all(dir)?;
            report?.print(options.out.as_deref())?;
            Ok(ExitCode::SUCCESS)
        }
        _ => bail!(
            "usage: cargo xtask perf [--daemon real|fake] [--quick] [--runs N] [--out FILE] [--bin-dir DIR]"
        ),
    }
}

fn build(dir: &Path) -> Result<PathBuf> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    // Building the example separately keeps test-support out of the window.
    for targets in [
        ["-p", "bc-daemon", "-p", "bc-ui"],
        ["-p", "bc-ui", "--example", "fake-daemon"],
    ] {
        let mut build = Process::start(
            Command::new(&cargo)
                .env("TMPDIR", dir)
                .args(["build", "--release", "--locked"])
                .args(targets),
        )?;
        ensure!(
            build
                .wait_while(Duration::from_secs(3600), || Ok(()))?
                .success(),
            "release build failed"
        );
    }
    let exe = env::current_exe()?;
    let target = exe
        .parent()
        .and_then(Path::parent)
        .context("missing cargo target directory")?;
    Ok(target.join("release"))
}

fn measure(options: &Options, dir: &Path) -> Result<Report> {
    let bin = match &options.bin_dir {
        Some(path) => path.clone(),
        None => build(dir)?,
    };
    let mut sway = Sway::start(dir)?;
    let home = &dir.join("home");
    let mut fake = match options.daemon {
        Daemon::Fake => Some(start_fake(options, &bin, dir, home)?),
        Daemon::Real => None,
    };
    let started = Instant::now();
    let stalled = cpu_stall();
    let mut launch = || -> Result<Launch> {
        let path = dir.join("launch.json");
        let mut command = isolated(&bin.join("battlecruiser"), dir);
        command
            .env("WAYLAND_DISPLAY", &sway.display)
            .env(home::HOME_VAR, home)
            .env("BC_BENCH", "launch")
            .stdout(fs::File::create(&path)?);
        let start = Instant::now();
        let mut window = Process::start(&mut command)?;
        let first_frame_ms = sway.first_frame(&mut window, start)?;
        pause(Duration::from_secs(1))?;
        let window_mb = rss(window.pid())?;
        let daemon = daemon_pid(home).context("the daemon did not open its socket")?;
        if let Some(fake) = &fake {
            ensure!(fake.pid() == daemon, "the window lost the fake daemon");
        }
        let daemon_mb = rss(daemon)?;
        let gpu = serde_json::from_slice(&fs::read(&path)?)
            .context("no benchmark response from the window after one second")?;
        Ok(Launch {
            first_frame_ms,
            window_mb,
            daemon_mb,
            gpu,
        })
    };
    let cold = launch()?;
    if options.daemon == Daemon::Real {
        // The daemon lives long enough to ask GitHub during the measurements.
        disable_release_checks(home)?;
    }
    launch()?;
    let mut samples = Vec::new();
    for _ in 0..options.runs() {
        samples.push(launch()?);
    }
    let mut draws = None;
    if let Some(fake) = &mut fake {
        fake.running()?;
        let _clipboard = copy_picture(&bin, dir, &sway.display)?;
        let output = dir.join("draws.jsonl");
        let mut window = Process::start(
            isolated(&bin.join("battlecruiser"), dir)
                .env("WAYLAND_DISPLAY", &sway.display)
                .env(home::HOME_VAR, home)
                .env("BC_BENCH", options.script())
                .env("BC_BENCH_FAKE", "1")
                .stdout(fs::File::create(&output)?),
        )?;
        let status = window.wait_while(Duration::from_secs(180), || {
            fake.running().context("lost the fake daemon")
        })?;
        ensure!(status.success(), "the draw benchmark failed ({status})");
        fake.running()?;
        draws = Some(Draws::parse(
            &fs::read_to_string(output)?,
            options.idle_seconds(),
        )?);
    }
    let pressure = stalled.zip(cpu_stall()).map(|(before, now)| {
        now.saturating_sub(before) as f64 / started.elapsed().as_micros() as f64 * 100.
    });
    Report::new(options.daemon, cold, &samples, draws, pressure)
}

fn disable_release_checks(home: &Path) -> Result<()> {
    let socket = UnixStream::connect(home::socket(home))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut socket = io::BufReader::new(socket);
    let mut ask = |msg: ClientMsg| -> Result<ServerMsg> {
        socket.get_mut().write_all(&encode(&msg))?;
        let mut line = String::new();
        socket.read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    let hello = ClientMsg::Hello {
        proto: PROTO,
        build: String::new(),
    };
    ensure!(
        matches!(ask(hello)?, ServerMsg::Welcome { proto: PROTO, .. }),
        "the daemon did not accept the connection"
    );
    let call = Call::Switch {
        feature: Feature::Releases,
        on: false,
        stop: false,
    };
    match ask(ClientMsg::Call { id: 1, call })? {
        ServerMsg::Reply {
            id: 1,
            result: Ok(Reply::Done),
        } => Ok(()),
        other => bail!("could not turn off release checks: {other:?}"),
    }
}

fn start_fake(options: &Options, bin: &Path, dir: &Path, home: &Path) -> Result<Process> {
    let mut command = isolated(&bin.join("examples/fake-daemon"), dir);
    command
        .env(home::HOME_VAR, home)
        .args(["--threads", "1000", "--rows", "10000"]);
    if options.quick {
        command.arg("--hurry");
    }
    let mut daemon = Process::start(&mut command)?;
    let start = Instant::now();
    while UnixStream::connect(home::socket(home)).is_err() {
        daemon.running()?;
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "the fake daemon did not open its socket"
        );
        pause(Duration::from_millis(5))?;
    }
    Ok(daemon)
}

/// Another program has a screenshot on the clipboard for as long as this lives.
fn copy_picture(bin: &Path, dir: &Path, display: &str) -> Result<Process> {
    let picture = dir.join("picture.png");
    let made = isolated(&bin.join("examples/fake-daemon"), dir)
        .arg("--picture")
        .arg(&picture)
        .status()?;
    ensure!(made.success(), "the fake daemon made no picture");
    Process::start(
        isolated(Path::new("sh"), dir)
            .env("WAYLAND_DISPLAY", display)
            .args(["-c", "exec wl-copy --foreground --type image/png <\"$0\""])
            .arg(picture),
    )
}

fn daemon_pid(dir: &Path) -> Result<u32> {
    let socket = UnixStream::connect(home::socket(dir))?;
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = size_of_val(&peer) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &mut len,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(peer.pid.try_into()?)
}

fn rss(pid: u32) -> Result<f64> {
    let path = format!("/proc/{pid}/smaps_rollup");
    let text = fs::read_to_string(&path).with_context(|| format!("read {path}"))?;
    rss_mb(&text).context("missing or invalid Rss in smaps_rollup")
}

fn rss_mb(smaps: &str) -> Option<f64> {
    let mut fields = smaps
        .lines()
        .find_map(|line| line.strip_prefix("Rss:"))?
        .split_whitespace();
    let kb: u64 = fields.next()?.parse().ok()?;
    (fields.next()? == "kB" && kb > 0).then_some(kb as f64 / 1024.)
}

fn cpu_stall() -> Option<u64> {
    let text = fs::read_to_string("/proc/pressure/cpu").ok()?;
    let some = text.lines().find(|line| line.starts_with("some "))?;
    some.rsplit_once("total=")?.1.parse().ok()
}

#[cfg(test)]
mod tests;
