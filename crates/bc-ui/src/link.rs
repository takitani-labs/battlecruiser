//! Reconnect for as long as the window lives. Only local windows can start or replace a daemon.

use crate::builds::daemon_beside;
use crate::system::{self, Stream, quiet};
use bc_proto::{ClientMsg, PROTO, Reply, ServerMsg, encode, home};
use smol::channel::{Receiver, Sender, bounded, unbounded};
use smol::future;
use smol::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, ErrorKind, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(unix)]
pub mod ssh;

/// A page of a long thread is the longest thing the daemon sends, far below this.
const MAX_LINE: u64 = 256 * 1024 * 1024;
/// How long a daemon that was started may take before the person is told.
const PATIENCE: Duration = Duration::from_secs(5);
const REMOTE_TIMEOUT: Duration = Duration::from_secs(10);
const SLOWEST_RETRY: Duration = Duration::from_secs(2);
const REMOTE_RETRY: Duration = Duration::from_secs(60);
/// Whether it can be there to start the daemon.
const SYSTEMD: bool = cfg!(target_os = "linux");
/// Of a daemon without systemd, in its directory.
const LOG: &str = "daemon.log";

pub struct Daemon {
    pub socket: PathBuf,
    /// What to start, and the build that a running one should have. `None` only connects.
    pub program: Option<(PathBuf, String)>,
    /// Whether a person says yes before it upgrades the data of an older build.
    pub asks: bool,
    pub remote: Option<Remote>,
}

pub enum Remote {
    Forwarded,
    #[cfg(unix)]
    Ssh(ssh::Tunnel),
}

pub fn valid_remote_socket(path: &str) -> bool {
    path.starts_with('/') && valid_forward_path(path.as_bytes())
}

fn valid_forward_path(path: &[u8]) -> bool {
    !path
        .iter()
        .any(|b| matches!(b, b'\0' | b'\r' | b'\n' | b':' | b'%' | b'$' | b'\\'))
}

impl Daemon {
    /// The one that lies next to this executable.
    pub fn beside(own_exe: &Path, home_dir: &Path) -> Self {
        let exe = daemon_beside(own_exe);
        let build = home::build_of(&exe);
        Self {
            socket: home::socket(home_dir),
            program: build.ok().map(|build| (exe, build)),
            asks: !is_apart(),
            remote: None,
        }
    }

    pub fn forwarded(socket: PathBuf) -> Self {
        Self {
            socket,
            program: None,
            asks: false,
            remote: Some(Remote::Forwarded),
        }
    }

    pub fn remote_label(&self) -> Option<String> {
        match self.remote.as_ref()? {
            Remote::Forwarded => Some(self.socket.display().to_string()),
            #[cfg(unix)]
            Remote::Ssh(tunnel) => Some(tunnel.host.clone()),
        }
    }

    async fn greet(&mut self, hello: &ClientMsg) -> io::Result<(ServerMsg, BufReader<Stream>)> {
        if self.remote.is_none() {
            return say(&self.socket, hello, PATIENCE).await;
        }
        #[cfg(unix)]
        if let Some(Remote::Ssh(tunnel)) = &mut self.remote {
            tunnel.ensure().await?;
            let start = Instant::now();
            loop {
                let error = match say(&self.socket, hello, REMOTE_TIMEOUT).await {
                    Ok(answer) => return Ok(answer),
                    Err(error) => error,
                };
                if error.kind() == ErrorKind::TimedOut || !matches!(tunnel.status(), Ok(None)) {
                    return Err(tunnel.failed(error).await);
                }
                // OpenSSH creates the socket just before it starts listening.
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::NotFound
                ) && start.elapsed() < Duration::from_millis(500)
                {
                    smol::Timer::after(ssh::POLL).await;
                    continue;
                }
                return Err(tunnel.with_stderr(error));
            }
        }
        say(&self.socket, hello, REMOTE_TIMEOUT).await
    }

    /// Check a proposed SSH target without subscribing to its projects or starting a reconnect loop.
    #[cfg(unix)]
    pub(crate) async fn probe(mut self) -> io::Result<bc_proto::machines::Load> {
        let hello = ClientMsg::Hello {
            proto: PROTO,
            build: String::new(),
        };
        let (greeting, mut stream) = self.greet(&hello).await?;
        match greeting {
            ServerMsg::Welcome { proto: PROTO, .. } => {}
            ServerMsg::Refused { proto, .. } | ServerMsg::Welcome { proto, .. } => {
                return Err(io::Error::other(format!(
                    "Remote protocol {proto} is incompatible with {PROTO}. Update Battlecruiser on the older machine."
                )));
            }
            _ => return Err(io::Error::other("Expected a Battlecruiser daemon.")),
        }
        let call = ClientMsg::Call {
            id: 1,
            call: bc_proto::Call::MachineLoad,
        };
        stream.get_mut().write_all(&encode(&call)).await?;
        match next(&mut stream, &mut Vec::new()).await? {
            ServerMsg::Reply {
                id: 1,
                result: Ok(Reply::MachineLoad(load)),
            } => Ok(load),
            ServerMsg::Reply {
                id: 1,
                result: Err(error),
            } => Err(io::Error::other(error.message)),
            _ => Err(io::Error::other("Expected a CPU and memory reading.")),
        }
    }

    /// It takes the place of the one that runs, with all that this one has. Returns when that is over, however it went.
    async fn take_over(&self) {
        if let Some((exe, _)) = &self.program
            && let Some(program) = exe.to_str()
        {
            let program = program.to_owned();
            if let Ok((ServerMsg::Stopping, mut stream)) =
                say(&self.socket, &ClientMsg::HandOver { program }, PATIENCE).await
            {
                let _ = stream.read_to_end(&mut Vec::new()).await;
            }
        }
    }

    /// Whether the one that runs knows how to make way for another.
    async fn can_take_over(&self) -> bool {
        let nobody = ClientMsg::HandOver {
            program: String::new(),
        };
        let absolute = |(exe, _): &(PathBuf, _)| exe.is_absolute() && exe.to_str().is_some();
        !cfg!(windows)
            && self.program.as_ref().is_some_and(absolute)
            && matches!(
                say(&self.socket, &nobody, PATIENCE).await,
                Ok((ServerMsg::Refused { .. }, _))
            )
    }

    /// Where a daemon writes that ran before this window.
    fn log(&self) -> Log {
        match is_apart() || !SYSTEMD {
            true => Log::File(self.socket.with_file_name(LOG)),
            false => Log::Journal,
        }
    }

    /// The copy that it would leave of the data of an older build, if somebody has to say yes to that before. An error if
    /// it can't work with the data or with this window, which then must not let it take over.
    async fn upgrades(&self, agreed: bool) -> io::Result<Option<PathBuf>> {
        let Some((exe, _)) = &self.program else {
            return Ok(None);
        };
        let mut look = look(exe);
        look.env(home::HOME_VAR, self.socket.with_file_name(""));
        let said = smol::unblock(move || look.output()).await?;
        if !said.status.success() {
            let why = error_in(&said.stderr);
            return Err(io::Error::other(why.unwrap_or(said.status.to_string())));
        }
        let path = said.stdout.trim_ascii_end();
        let asks = self.asks && !agreed && !path.is_empty();
        Ok(asks.then(|| system::path(path)))
    }
}

/// Asks a program that is no running daemon whether it works with this window and with the data. It changes nothing.
pub(crate) fn look(daemon: &Path) -> Command {
    let mut look = Command::new(daemon);
    quiet(&mut look)
        .args(["upgrades", &PROTO.to_string()])
        .stdin(Stdio::null());
    look
}

/// A daemon with a directory of its own is for tests and development, which end it themselves.
pub(crate) fn is_apart() -> bool {
    std::env::var_os(home::HOME_VAR).is_some_and(|dir| !dir.is_empty())
}

pub(crate) enum Event {
    /// Connected. What goes into `send` is lost when the connection is, and never sent on the next one.
    Up {
        send: Sender<Vec<u8>>,
    },
    /// Before `Up`: which daemon it is. If ours could not take over from it, `log` says where it wrote why.
    Met {
        build: String,
        log: Option<String>,
    },
    Message(Box<ServerMsg>),
    Down(Down),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Down {
    /// It was there a moment ago. Trying again.
    Lost(String),
    /// Nothing answers, although there was time to start. Still trying. `log` says where a daemon that we started writes.
    Unreachable { why: String, log: Option<String> },
    /// An older daemon is in the way. A `restart` replaces it, which stops what runs in this many threads. It also goes
    /// by itself once nothing runs, unless its data would be upgraded: this is the copy of it that stays.
    OtherVersion {
        running: u32,
        backup: Option<PathBuf>,
    },
    /// The daemon is newer than this window. It belongs to newer windows, so this one leaves it alone and stops trying.
    OldWindow,
    /// Only the person at the other computer can replace its daemon.
    RemoteVersion { daemon: u32 },
}

/// Ends when nobody receives `events` any more. What a terminal shows goes to `terminal`, where nothing holds it up.
pub(crate) async fn run(
    mut daemon: Daemon,
    events: Sender<Event>,
    terminal: Sender<Event>,
    restart: Receiver<()>,
) {
    let remote = daemon.remote.is_some();
    if remote {
        daemon.program = None;
    }
    // Two windows of different builds would replace each other's daemon forever, so each does it once at most.
    let mut may_replace = !remote;
    // Ours takes over from an older one, and what runs goes on. If it can't, it can't the next time either.
    let mut tried = false;
    // Somebody said yes to what the next daemon does with the data.
    let mut agreed = false;
    let mut wait = Wait::new();
    let hello = ClientMsg::Hello {
        proto: PROTO,
        build: daemon
            .program
            .as_ref()
            .map_or_else(String::new, |(_, build)| build.clone()),
    };
    while !events.is_closed() {
        let down = match daemon.greet(&hello).await {
            Ok((
                ref msg @ (ServerMsg::Refused { proto, .. } | ServerMsg::Welcome { proto, .. }),
                _,
            )) if remote && (proto != PROTO || matches!(msg, ServerMsg::Refused { .. })) => {
                drop(daemon);
                let _ = events
                    .send(Event::Down(Down::RemoteVersion { daemon: proto }))
                    .await;
                events.closed().await;
                return;
            }
            Ok((ServerMsg::Welcome { build: theirs, .. }, stream)) => {
                let other = daemon
                    .program
                    .as_ref()
                    .is_some_and(|(_, build)| &theirs != build);
                if std::mem::take(&mut may_replace) && other {
                    let goes_on = !tried && daemon.can_take_over().await;
                    // It works with this window too, so what speaks against another one only puts that off.
                    let replaced = match daemon.upgrades(agreed).await {
                        Ok(Some(backup)) if goes_on || is_idle(&daemon.socket).await => {
                            may_replace = true;
                            match ask(&events, &restart, 0, Some(backup)).await {
                                Some(yes) => agreed = yes,
                                None => return,
                            }
                            continue;
                        }
                        Ok(None) if goes_on => {
                            tried = true;
                            daemon.take_over().await;
                            true
                        }
                        Ok(None) => {
                            matches!(stop(&daemon.socket, true).await, Ok(Stopped::Yes))
                        }
                        _ => false,
                    };
                    if replaced {
                        continue;
                    }
                }
                agreed = false;
                let (send, outgoing) = unbounded();
                while restart.try_recv().is_ok() {}
                tried &= other;
                let met = Event::Met {
                    build: theirs,
                    log: tried.then(|| daemon.log().to_string()),
                };
                if events.send(met).await.is_err() || events.send(Event::Up { send }).await.is_err()
                {
                    return;
                }
                let up = Instant::now();
                let writing = write(stream.get_ref().clone(), outgoing);
                let ended = future::or(read(stream, &events, &terminal), writing).await;
                // What ends it at once would do so again, for example a full disk.
                if up.elapsed() > PATIENCE {
                    wait = Wait::new();
                }
                Down::Lost(ended.err().map_or_else(String::new, |e| e.to_string()))
            }
            Ok((ServerMsg::Refused { proto, .. }, _)) if proto > PROTO => {
                let _ = events.send(Event::Down(Down::OldWindow)).await;
                events.closed().await;
                return;
            }
            Ok((ServerMsg::Refused { running, .. }, _)) => {
                let goes_on = !tried && daemon.can_take_over().await;
                let running = if goes_on { 0 } else { running };
                let in_the_way = match daemon.upgrades(agreed).await {
                    Ok(Some(backup)) => Ok((running, Some(backup))),
                    Ok(None) if goes_on => {
                        tried = true;
                        daemon.take_over().await;
                        continue;
                    }
                    Ok(None) => match stop(&daemon.socket, true).await {
                        Ok(Stopped::Yes) => continue,
                        Ok(Stopped::Busy { running }) => Ok((running, None)),
                        Err(error) => Err(error),
                    },
                    Err(error) => Err(error),
                };
                match in_the_way {
                    Ok((running, backup)) => {
                        match ask(&events, &restart, running, backup).await {
                            // If it fails the daemon is still there, and the next round asks again.
                            Some(true) => {
                                agreed = true;
                                if !goes_on {
                                    let _ = stop(&daemon.socket, running == 0).await;
                                }
                                while restart.try_recv().is_ok() {}
                            }
                            Some(false) => {}
                            None => return,
                        }
                        // The daemon that comes next has its time too.
                        wait = Wait::new();
                        continue;
                    }
                    Err(error) => wait.unreachable(error.to_string()),
                }
            }
            Ok(_) => wait.unreachable("It answered with something else than a greeting.".into()),
            Err(error) => {
                let nobody = matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                );
                if nobody
                    && let Some((exe, _)) = &daemon.program
                    && wait.may_start()
                {
                    match daemon.upgrades(agreed).await {
                        Ok(None) => wait.start(exe, &daemon.socket).await,
                        Ok(Some(backup)) => {
                            match ask(&events, &restart, 0, Some(backup)).await {
                                Some(yes) => agreed = yes,
                                None => return,
                            }
                            wait = Wait::new();
                            continue;
                        }
                        Err(error) => wait.failure = Some(error.to_string()),
                    }
                }
                wait.unreachable(error.to_string())
            }
        };
        let tell = remote || matches!(down, Down::Lost(_)) || wait.is_long();
        if tell && events.send(Event::Down(down)).await.is_err() {
            return;
        }
        if remote {
            let requested = async { restart.recv().await.is_ok() };
            let later = async {
                wait.a_bit(true).await;
                true
            };
            if !future::or(requested, later).await {
                return;
            }
        } else {
            wait.a_bit(false).await;
        }
    }
}

/// Tells the person what is in the way, and waits a bit for a yes. `None` when the window is gone.
async fn ask(
    events: &Sender<Event>,
    restart: &Receiver<()>,
    running: u32,
    backup: Option<PathBuf>,
) -> Option<bool> {
    let down = Down::OtherVersion { running, backup };
    events.send(Event::Down(down)).await.ok()?;
    let later = async {
        smol::Timer::after(SLOWEST_RETRY).await;
        Some(false)
    };
    let told = async { restart.recv().await.ok().map(|()| true) };
    future::or(told, later).await
}

/// Between two attempts.
struct Wait {
    since: Instant,
    next: Duration,
    started: Option<Instant>,
    log: Option<Log>,
    failure: Option<String>,
}

impl Wait {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            next: Duration::from_millis(20),
            started: None,
            log: None,
            failure: None,
        }
    }

    fn unreachable(&self, error: String) -> Down {
        Down::Unreachable {
            why: self.failure.clone().unwrap_or(error),
            log: self.log.as_ref().map(Log::to_string),
        }
    }

    fn is_long(&self) -> bool {
        self.since.elapsed() > PATIENCE
    }

    fn retry_delay(&mut self, remote: bool) -> Duration {
        let delay = if remote {
            self.next.max(Duration::from_secs(1))
        } else {
            self.next
        };
        self.next = (delay * 2).min(if remote { REMOTE_RETRY } else { SLOWEST_RETRY });
        delay
    }

    async fn a_bit(&mut self, remote: bool) {
        smol::Timer::after(self.retry_delay(remote)).await;
    }

    fn may_start(&mut self) -> bool {
        let early = self.started.is_some_and(|at| at.elapsed() < PATIENCE);
        if !early {
            self.started = Some(Instant::now());
        }
        !early
    }

    async fn start(&mut self, exe: &Path, socket: &Path) {
        self.next = Duration::from_millis(20);
        let (exe, home) = (exe.to_owned(), socket.with_file_name(""));
        let last = self.log.take();
        (self.log, self.failure) = smol::unblock(move || {
            // The one before had its time and is not there.
            let said = last.and_then(|log| log.error());
            match start(&exe, &home) {
                Ok(log) => (Some(log), said),
                Err(error) => (None, Some(error.to_string())),
            }
        })
        .await;
    }
}

/// Where a daemon that we started writes.
enum Log {
    Journal,
    File(PathBuf),
}

impl Log {
    /// What the daemon said if it ended with an error.
    fn error(&self) -> Option<String> {
        let text = match self {
            Self::Journal => {
                // What systemd says about the unit comes after the daemon's own words.
                let own = ["--user", "-t", "battlecruiserd", "-n", "1", "-o", "cat"];
                let journal = Command::new("journalctl").args(own).output();
                journal.ok()?.stdout
            }
            Self::File(path) => {
                let mut file = File::open(path).ok()?;
                let length = file.metadata().ok()?.len();
                file.seek(SeekFrom::Start(length.saturating_sub(4096)))
                    .ok()?;
                let mut end = Vec::new();
                file.read_to_end(&mut end).ok()?;
                end
            }
        };
        error_in(&text)
    }
}

/// In the last line that is not empty.
fn error_in(said: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(said);
    let line = text.lines().rfind(|line| !line.trim().is_empty())?;
    line.strip_prefix("Error: ").map(str::to_owned)
}

impl fmt::Display for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Journal => f.write_str("journalctl --user -u battlecruiserd"),
            Self::File(path) => path.display().fmt(f),
        }
    }
}

fn systemd_command(exe: &Path, home_dir: &Path, chrome: Option<OsString>) -> Command {
    let set = |name: &str, value: &OsStr| {
        let mut arg = OsString::from(format!("--setenv={name}="));
        arg.push(value);
        arg
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = Command::new("systemd-run");
    command
        .args(["--user", "--quiet", "--collect", "--unit=battlecruiserd"])
        .args([
            "-p",
            "Delegate=yes",
            "-p",
            "KillMode=mixed",
            "-p",
            "TimeoutStopSec=15",
        ])
        .arg(format!("--setenv=PATH={path}"))
        // systemd's own environment may name another data directory than ours does.
        .arg(set(home::HOME_VAR, home_dir.as_os_str()));
    if let Some(dir) = chrome.filter(|dir| !dir.is_empty()) {
        command.arg(set(home::CHROME_VAR, &dir));
    }
    command.arg(exe).arg("serve").stdin(Stdio::null());
    command
}

/// Starts a daemon that outlives the window. One too many ends by itself.
fn start(exe: &Path, home_dir: &Path) -> io::Result<Log> {
    if SYSTEMD && !is_apart() {
        let unit = systemd_command(exe, home_dir, std::env::var_os(home::CHROME_VAR)).output();
        match unit {
            Ok(unit) if unit.status.success() => return Ok(Log::Journal),
            Ok(unit) => {
                let said = String::from_utf8_lossy(&unit.stderr).trim().to_owned();
                return Err(io::Error::other(said));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    system::own_folder(home_dir)?;
    let path = home_dir.join(LOG);
    let log = File::options().create(true).append(true).open(&path)?;
    let mut daemon = Command::new(system::may_be_replaced(exe, home_dir)?);
    // Or Ctrl+C in the terminal that the window was started from ends it, and closing that terminal too.
    let mut daemon = system::apart(&mut daemon)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()?;
    // Reaps it if it ends before the window does.
    std::thread::spawn(move || daemon.wait());
    Ok(Log::File(path))
}

enum Stopped {
    Yes,
    Busy { running: u32 },
}

/// Only a refusal says what runs, and no daemon speaks this protocol.
async fn is_idle(socket: &Path) -> bool {
    let hello = ClientMsg::Hello {
        proto: 0,
        build: String::new(),
    };
    let answer = say(socket, &hello, PATIENCE).await;
    matches!(answer, Ok((ServerMsg::Refused { running: 0, .. }, _)))
}

/// Returns once the daemon is gone.
async fn stop(socket: &Path, if_idle: bool) -> io::Result<Stopped> {
    match say(socket, &ClientMsg::Stop { if_idle }, PATIENCE).await? {
        (ServerMsg::Stopping, mut stream) => {
            // Its end is what we wait for, however the connection breaks.
            let _ = stream.read_to_end(&mut Vec::new()).await;
            Ok(Stopped::Yes)
        }
        (ServerMsg::Refused { running, .. }, _) => Ok(Stopped::Busy { running }),
        _ => Err(io::Error::other(
            "It did not understand the request to stop.",
        )),
    }
}

/// Connects, says one thing and reads the answer.
async fn say(
    socket: &Path,
    msg: &ClientMsg,
    timeout: Duration,
) -> io::Result<(ServerMsg, BufReader<Stream>)> {
    let greeting = async {
        let mut stream = BufReader::new(system::connect(socket).await?);
        stream.get_mut().write_all(&encode(msg)).await?;
        let answer = next(&mut stream, &mut Vec::new()).await?;
        Ok((answer, stream))
    };
    let silent = async {
        smol::Timer::after(timeout).await;
        let why = "The daemon runs, but it does not answer.";
        Err(io::Error::new(ErrorKind::TimedOut, why))
    };
    future::or(greeting, silent).await
}

async fn next(stream: &mut BufReader<Stream>, line: &mut Vec<u8>) -> io::Result<ServerMsg> {
    line.clear();
    // One long page should not keep its memory for the life of the window.
    line.shrink_to(64 * 1024);
    stream.take(MAX_LINE).read_until(b'\n', line).await?;
    if line.last() != Some(&b'\n') {
        let kind = ErrorKind::UnexpectedEof;
        return Err(io::Error::new(kind, "The daemon closed the connection."));
    }
    Ok(serde_json::from_slice(line)?)
}

async fn read(
    mut stream: BufReader<Stream>,
    events: &Sender<Event>,
    terminal: &Sender<Event>,
) -> io::Result<()> {
    let mut line = Vec::new();
    loop {
        let msg = Box::new(next(&mut stream, &mut line).await?);
        let to = match &*msg {
            ServerMsg::Reply {
                result: Ok(Reply::Terminal(_) | Reply::Lines(_)),
                ..
            } => terminal,
            _ => events,
        };
        if to.send(Event::Message(msg)).await.is_err() {
            return Ok(());
        }
    }
}

async fn write(mut stream: Stream, outgoing: Receiver<Vec<u8>>) -> io::Result<()> {
    while let Ok(line) = outgoing.recv().await {
        stream.write_all(&line).await?;
    }
    Ok(())
}

/// A slow window stops reading instead of filling its memory.
pub(crate) fn events() -> (Sender<Event>, Receiver<Event>) {
    bounded(1024)
}

#[cfg(test)]
#[cfg(unix)]
mod tests;
