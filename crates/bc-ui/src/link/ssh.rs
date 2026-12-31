//! The SSH client belongs to one window. Closing either the link or the application ends it.

use super::{Daemon, REMOTE_TIMEOUT, Remote, system, valid_remote_socket};
use smol::channel::{Receiver, bounded};
use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead as _, BufReader, ErrorKind, Read};
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

// SSH joins the command arguments with spaces. Keep the script quoted for the login shell.
const LOOKUP: &str = r#"sh -c 'printf "BC_SOCKET=%s\n" "${BATTLECRUISER_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/battlecruiser}/socket"'"#;
pub(super) const POLL: Duration = Duration::from_millis(20);

pub struct Tunnel {
    pub(super) host: String,
    program: PathBuf,
    remote: Option<String>,
    guard: Cleanup,
    stderr: Option<Stderr>,
}

struct Stderr {
    bytes: Arc<Mutex<Vec<u8>>>,
    done: Receiver<()>,
}

#[derive(Clone)]
pub struct Cleanup {
    socket: PathBuf,
    shared: Arc<Mutex<State>>,
}

/// A window has one set of signal handlers, even when its tunnels change.
#[derive(Clone, Default)]
pub struct Tunnels(Arc<Mutex<Vec<Cleanup>>>);

/// A machine can go away while other tunnels in the same window stay open.
pub(crate) struct Registration(Tunnels, PathBuf);

impl Drop for Registration {
    fn drop(&mut self) {
        self.0.guards().retain(|guard| guard.socket != self.1);
    }
}

#[derive(Default)]
struct State {
    child: Option<Child>,
    closed: bool,
}

pub fn open(home: &Path, host: String, remote: Option<String>) -> io::Result<(Daemon, Cleanup)> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = local_path(
        runtime.as_deref(),
        home,
        &std::env::temp_dir(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    )?;
    prepare(&path)?;
    let (tunnel, cleanup) = Tunnel::new(path.clone(), host, remote);
    let daemon = Daemon {
        socket: path,
        program: None,
        asks: false,
        remote: Some(Remote::Ssh(tunnel)),
    };
    Ok((daemon, cleanup))
}

fn local_path(
    runtime: Option<&Path>,
    home: &Path,
    temp: &Path,
    slot: usize,
) -> io::Result<PathBuf> {
    let pid = format!("{}-{slot}", std::process::id());
    let name = format!("ssh-{pid}.sock");
    let uid = unsafe { libc::geteuid() };
    let runtime = runtime.filter(|dir| !dir.as_os_str().is_empty());
    runtime
        .map(|dir| dir.join("battlecruiser").join(&name))
        .into_iter()
        .chain([
            home.join("ssh").join(&name),
            temp.join(format!("bc-ssh-{uid}/{pid}.sock")),
        ])
        .find(|path| {
            let bytes = path.as_os_str().as_encoded_bytes();
            path.is_absolute() && bytes.len() <= 100 && super::valid_forward_path(bytes)
        })
        .ok_or_else(|| io::Error::other("No suitable local path for the SSH socket"))
}

fn prepare(path: &Path) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing socket directory"))?;
    system::own_folder(dir)?;
    let info = dir.symlink_metadata()?;
    if !info.is_dir() || info.uid() != unsafe { libc::geteuid() } || info.mode() & 0o777 != 0o700 {
        return Err(io::Error::other(format!(
            "{} must be a private directory owned by this user (0700)",
            dir.display()
        )));
    }
    remove_socket(path)
}

fn remove_socket(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(info) if info.file_type().is_socket() => fs::remove_file(path),
        Ok(_) => Err(io::Error::new(
            ErrorKind::AlreadyExists,
            path.display().to_string(),
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

impl Cleanup {
    fn state(&self) -> MutexGuard<'_, State> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&self) {
        self.stop_child(true);
    }

    fn stop_child(&self, close: bool) {
        let mut state = self.state();
        state.closed |= close;
        if let Some(mut child) = state.child.take() {
            // ProxyCommand can outlive SSH and hold its pipes open.
            let pid = child.id() as libc::pid_t;
            if pid > 1 {
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
            let _ = child.kill();
            let _ = child.wait();
            let _ = remove_socket(&self.socket);
        }
    }
}

impl Tunnels {
    fn guards(&self) -> MutexGuard<'_, Vec<Cleanup>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add(&self, cleanup: Cleanup) {
        self.guards().push(cleanup);
    }

    pub(crate) fn track(&self, cleanup: Cleanup) -> Registration {
        let registration = Registration(self.clone(), cleanup.socket.clone());
        self.add(cleanup);
        registration
    }

    pub fn stop(&self) {
        self.guards().clear();
    }

    /// Install once before the window first starts SSH.
    pub fn on_signals(&self) -> io::Result<()> {
        static PIPE: AtomicI32 = AtomicI32::new(-1);

        extern "C" fn notify(signal: libc::c_int) {
            let byte = signal as u8;
            unsafe {
                libc::write(PIPE.load(Ordering::Relaxed), (&raw const byte).cast(), 1);
            }
        }

        let mut fds = [-1; 2];
        if unsafe { libc::pipe(fds.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        let [mut read, write] = fds.map(|fd| unsafe { fs::File::from_raw_fd(fd) });
        for end in [&read, &write] {
            rustix::io::fcntl_setfd(end, rustix::io::FdFlags::CLOEXEC)?;
        }
        rustix::fs::fcntl_setfl(&write, rustix::fs::OFlags::NONBLOCK)?;
        PIPE.store(write.as_raw_fd(), Ordering::Relaxed);
        let cleanup = self.clone();
        thread::Builder::new().spawn(move || {
            let _write = write;
            let mut byte = [0];
            if read.read_exact(&mut byte).is_ok() {
                cleanup.stop();
                let signal = i32::from(byte[0]);
                unsafe {
                    libc::signal(signal, libc::SIG_DFL);
                    libc::kill(libc::getpid(), signal);
                }
            }
        })?;
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            libc::sigfillset(&mut action.sa_mask);
            action.sa_flags = libc::SA_RESTART;
            action.sa_sigaction = notify as *const () as libc::sighandler_t;
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                if libc::sigaction(signal, &action, std::ptr::null_mut()) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Tunnel {
    fn new(socket: PathBuf, host: String, remote: Option<String>) -> (Self, Cleanup) {
        let guard = Cleanup {
            socket,
            shared: Arc::default(),
        };
        let tunnel = Self {
            host,
            remote,
            program: "ssh".into(),
            guard: guard.clone(),
            stderr: None,
        };
        (tunnel, guard)
    }

    fn command(&self, flags: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command.process_group(0).args(flags).args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ControlPersist=no",
            "-o",
            "ForkAfterAuthentication=no",
        ]);
        command
    }

    fn spawn(&mut self, command: &mut Command) -> io::Result<Option<std::process::ChildStdout>> {
        let mut state = self.guard.state();
        if state.closed {
            return Err(io::Error::other("The window closed"));
        }
        remove_socket(&self.guard.socket)?;
        let mut child = command
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        state.child = Some(child);
        drop(state);
        let stderr = stderr.ok_or_else(|| io::Error::other("No SSH error pipe"))?;
        let bytes = Arc::new(Mutex::new(Vec::with_capacity(4096)));
        let writer = bytes.clone();
        let done = drain(move || tail(stderr, &writer))?;
        self.stderr = Some(Stderr { bytes, done });
        Ok(stdout)
    }

    pub(super) fn status(&self) -> io::Result<Option<ExitStatus>> {
        self.guard
            .state()
            .child
            .as_mut()
            .ok_or_else(|| io::Error::other("SSH is not running"))?
            .try_wait()
    }

    async fn wait(&self, forwarding: bool) -> io::Result<()> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.status()? {
                if !forwarding && status.success() {
                    return Ok(());
                }
                return Err(io::Error::other(format!("SSH exited ({status})")));
            }
            if forwarding
                && self
                    .guard
                    .socket
                    .symlink_metadata()
                    .is_ok_and(|m| m.file_type().is_socket())
            {
                return Ok(());
            }
            if start.elapsed() >= REMOTE_TIMEOUT {
                return Err(io::Error::new(
                    ErrorKind::TimedOut,
                    "SSH did not connect within 10 seconds",
                ));
            }
            smol::Timer::after(POLL).await;
        }
    }

    async fn resolve(&mut self) -> io::Result<String> {
        let mut command = self.command(&["-T"]);
        command
            .args(["--", &self.host, LOOKUP])
            .stdout(Stdio::piped());
        let stdout = self
            .spawn(&mut command)?
            .ok_or_else(|| io::Error::other("No SSH output pipe"))?;
        let output = drain(move || socket_in(stdout))?;
        self.wait(false).await?;
        let socket = drained(&output)
            .await
            .flatten()
            .ok_or_else(|| io::Error::other("SSH did not return a valid remote socket path"))?;
        self.guard.stop_child(false);
        self.stderr = None;
        Ok(socket)
    }

    async fn start(&mut self) -> io::Result<()> {
        let remote = match &self.remote {
            Some(remote) => remote,
            None => {
                let socket = self.resolve().await?;
                self.remote.insert(socket)
            }
        };
        let mut forward = OsString::from(&self.guard.socket);
        forward.push(":");
        forward.push(remote);
        let mut command = self.command(&["-N", "-T", "-C"]);
        command
            .args([
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "StreamLocalBindUnlink=yes",
                "-o",
                "ServerAliveInterval=10",
                "-o",
                "ServerAliveCountMax=3",
                "-L",
            ])
            .arg(forward)
            .args(["--", &self.host])
            .stdout(Stdio::null());
        self.spawn(&mut command)?;
        self.wait(true).await
    }

    pub(super) async fn ensure(&mut self) -> io::Result<()> {
        if self.stderr.is_some() {
            match self.status() {
                Ok(None) => return Ok(()),
                Ok(Some(_)) => {
                    self.guard.stop_child(false);
                    self.stderr = None;
                }
                Err(e) => return Err(self.failed(e).await),
            }
        }
        match self.start().await {
            Ok(()) => Ok(()),
            Err(e) => Err(self.failed(e).await),
        }
    }

    pub(super) async fn failed(&mut self, error: io::Error) -> io::Error {
        self.guard.stop_child(false);
        if let Some(stderr) = &self.stderr {
            drained(&stderr.done).await;
        }
        let error = self.with_stderr(error);
        self.stderr = None;
        error
    }

    pub(super) fn with_stderr(&self, error: io::Error) -> io::Error {
        let Some(stderr) = &self.stderr else {
            return error;
        };
        let bytes = stderr.bytes.lock().unwrap_or_else(|e| e.into_inner());
        let text = String::from_utf8_lossy(&bytes);
        match text.lines().rfind(|line| !line.trim().is_empty()) {
            Some(line) => io::Error::new(error.kind(), line.to_owned()),
            None => error,
        }
    }
}

fn socket_in(pipe: impl Read) -> Option<String> {
    const MAX_LINE: usize = 8 * 1024;
    let mut input = BufReader::with_capacity(4096, pipe.take(1024 * 1024));
    let mut line = Vec::with_capacity(MAX_LINE + 1);
    let mut socket = None;
    loop {
        line.clear();
        let mut part = (&mut input).take((MAX_LINE + 1) as u64);
        match part.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > MAX_LINE {
            input.skip_until(b'\n').ok()?;
            continue;
        } else if input.get_ref().limit() == 0 {
            break;
        }
        if let Some(bytes) = line.strip_prefix(b"BC_SOCKET=")
            && let Ok(path) = std::str::from_utf8(bytes)
            && valid_remote_socket(path)
        {
            socket = Some(path.to_owned());
        }
    }
    socket
}

// A proxy command can inherit a pipe and keep it open after SSH exits.
async fn drained<T>(reader: &Receiver<T>) -> Option<T> {
    let timeout = async {
        smol::Timer::after(Duration::from_millis(200)).await;
        None
    };
    smol::future::or(async { reader.recv().await.ok() }, timeout).await
}

fn drain<T: Send + 'static>(read: impl FnOnce() -> T + Send + 'static) -> io::Result<Receiver<T>> {
    let (send, receive) = bounded(1);
    thread::Builder::new().spawn(move || {
        let _ = send.try_send(read());
    })?;
    Ok(receive)
}

fn tail(mut pipe: impl Read, buffer: &Mutex<Vec<u8>>) {
    let mut chunk = [0; 4096];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let mut bytes = buffer.lock().unwrap_or_else(|e| e.into_inner());
                let excess = (bytes.len() + n).saturating_sub(chunk.len());
                bytes.drain(..excess);
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests;
