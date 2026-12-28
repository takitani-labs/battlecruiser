use super::{Other, end_of, end_with_parent};
use bc_engine::system::children;
use rustix::fs::OFlags;
use rustix::process::Pid;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, Permissions};
use std::io::{self, Read as _};
use std::os::fd::{AsFd as _, AsRawFd, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt as _;
pub use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::path::Path;
use std::process::{Child as Plain, Command as Program, ExitStatus};
use std::time::{Duration, Instant};
use tokio::net::UnixListener;
pub use tokio::net::UnixStream as Stream;
pub use tokio::net::unix::OwnedWriteHalf;
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::signal::unix::{Signal, SignalKind, signal};

/// What asks a process to end.
pub const TERM: i32 = libc::SIGTERM;

/// Something open that goes from one daemon to the next.
pub type Open = OwnedFd;

/// Its number, which goes along.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Fd(RawFd);

impl Fd {
    /// It stays open for as long as the process lives.
    pub fn leave(open: impl AsRawFd) -> Self {
        let fd = Self(open.as_raw_fd());
        std::mem::forget(open);
        fd
    }

    /// Only once, and only after `keep`.
    pub fn take(self) -> Open {
        unsafe { OwnedFd::from_raw_fd(self.0) }
    }

    /// Of `exec`.
    pub fn file(number: i32) -> io::Result<File> {
        Ok(Self(number).take().into())
    }

    fn inherit(self, on: bool) -> io::Result<()> {
        let flags = if on { 0 } else { libc::FD_CLOEXEC };
        match unsafe { libc::fcntl(self.0, libc::F_SETFD, flags) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// What came along is for this process, and not for those that it starts.
    pub fn keep(all: impl Iterator<Item = Self>) -> io::Result<()> {
        all.into_iter().try_for_each(|fd| fd.inherit(false))
    }

    /// Goes on as another program, which gets these and the file. Returns only when it can't.
    pub fn exec(program: &Path, file: File, all: impl Iterator<Item = Self>) -> io::Error {
        let file = Self(file.as_raw_fd());
        if let Err(error) = all.chain([file]).try_for_each(|fd| fd.inherit(true)) {
            return error;
        }
        Program::new(program)
            .args(["take-over", &file.0.to_string()])
            .exec()
    }
}

pub fn stdin() -> io::Result<File> {
    Ok(io::stdin().as_fd().try_clone_to_owned()?.into())
}

/// Whether the next daemon can go on with the agents and the shells of this one.
pub const HANDS_OVER: bool = true;

pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(mode))
}

/// What names a file is on disk after this.
pub fn sync_folder(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Does not wait when it is no file after all. A link is an error unless this `follows`.
pub fn open_plain(path: &Path, follows: bool) -> io::Result<File> {
    let mut flags = OFlags::NONBLOCK | OFlags::NOCTTY;
    flags.set(OFlags::NOFOLLOW, !follows);
    let flags = flags.bits().cast_signed();
    File::options().read(true).custom_flags(flags).open(path)
}

/// How many bytes fit beside this file.
pub fn free(file: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(file).ok()?;
    Some(disk.f_bavail.saturating_mul(disk.f_frsize))
}

/// What starts the daemon can have blocked them: a window on a Mac does it from a thread of the system, which blocks
/// nearly all. Without them the daemon can't be asked to end, and does not hear that an agent did. To be called before
/// any thread starts.
pub fn hear_signals() -> io::Result<()> {
    let done = unsafe {
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut())
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Over when the system or a person asks the daemon to end.
pub fn asked_to_end() -> io::Result<impl Future<Output = ()>> {
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => {},
            _ = int.recv() => {},
        }
    })
}

/// The socket of the daemon.
pub struct Listener(UnixListener);

impl Listener {
    pub fn bind(path: &Path) -> io::Result<Self> {
        let listener = UnixListener::bind(path)?;
        set_mode(path, 0o600)?;
        Ok(Self(listener))
    }

    /// Who came in the meantime waits in there.
    pub fn take(open: Open) -> io::Result<Self> {
        UnixListener::from_std(open.into()).map(Self)
    }

    pub fn copy(&self) -> io::Result<Open> {
        self.0.as_fd().try_clone_to_owned()
    }

    /// Only from the person whose daemon this is.
    pub async fn accept(&mut self) -> io::Result<Stream> {
        let (stream, _) = self.0.accept().await?;
        match stream.peer_cred()?.uid() == bc_engine::system::uid() {
            true => Ok(stream),
            false => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }
}

/// A child of this process.
pub enum Process {
    Started(Child),
    /// The daemon before this one started it. The signal comes when any child is over.
    Taken(Pid, Signal),
}

impl Process {
    pub fn take(pid: i32) -> io::Result<Self> {
        let pid = Pid::from_raw(pid).ok_or(io::ErrorKind::InvalidInput)?;
        Ok(Self::Taken(pid, signal(SignalKind::child())?))
    }

    /// For the daemon that takes over. If it was dropped, something else would wait for its end.
    pub fn leave(self) {
        std::mem::forget(self);
    }

    /// 0 after its end.
    pub fn id(&self) -> i32 {
        match self {
            Self::Started(child) => child.id().map_or(0, |pid| pid as i32),
            Self::Taken(pid, _) => pid.as_raw_nonzero().get(),
        }
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        if let Self::Started(child) = self {
            return child.wait().await;
        }
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok(status);
            }
            if let Self::Taken(_, ended) = self {
                ended.recv().await;
            }
        }
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let pid = match self {
            Self::Started(child) => return child.try_wait(),
            Self::Taken(pid, _) => pid.as_raw_nonzero().get(),
        };
        let mut status = 0;
        match unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) } {
            0 => Ok(None),
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(Some(ExitStatus::from_raw(status))),
        }
    }
}

/// The signal that ended it.
pub fn signal_of(status: ExitStatus) -> Option<i32> {
    status.signal()
}

/// The pipes of an agent, for the daemon that takes over.
pub fn pipes(stdin: ChildStdin, stdout: ChildStdout, stderr: ChildStderr) -> io::Result<[Open; 3]> {
    Ok([
        stdin.into_owned_fd()?,
        stdout.into_owned_fd()?,
        stderr.into_owned_fd()?,
    ])
}

/// What it starts belongs to it and not to the daemon.
pub fn apart(command: &mut Command) -> &mut Command {
    command.process_group(0)
}

/// Starts an agent, which ends with the daemon.
pub fn spawn(command: &mut Command) -> io::Result<(Child, Tree)> {
    let parent = std::process::id() as i32;
    apart(command);
    // The death signal follows the thread that forks. The runtime thread and the blocking reader of a past session
    // both live until the child is over.
    unsafe {
        command.pre_exec(move || {
            let mut empty = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            for sig in 1..=64 {
                libc::signal(sig, libc::SIG_DFL);
            }
            if libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut()) != 0
                || end_with_parent().is_err()
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    let tree = Tree::take(child.id().map_or(0, |pid| pid as i32));
    Ok((child, tree))
}

/// An agent and its commands. What is left of them when this drops is killed.
pub struct Tree {
    pid: i32,
    commands: Vec<(i32, Other)>,
}

impl Tree {
    /// Of an agent that another daemon started.
    pub fn take(pid: i32) -> Self {
        Self {
            pid,
            commands: vec![],
        }
    }

    fn signal(&self, all: bool, signal: i32) {
        // 0 and -1 have special process-wide meanings.
        if self.pid > 1 {
            let to = if all { -self.pid } else { self.pid };
            unsafe {
                libc::kill(to, signal);
            }
        }
    }

    /// Asks the agent to end.
    pub fn end(&self) {
        self.signal(false, TERM);
    }

    /// Asks the agent and what is in its group.
    pub fn end_all(&self) {
        self.signal(true, TERM);
    }

    /// Commands run in groups of their own, and only a living parent leads to them: the agent, or a command that is
    /// known already.
    pub fn find_commands(&mut self) {
        self.commands.retain(|(_, command)| command.signal(0));
        let mut tree = vec![self.pid];
        tree.extend(self.commands.iter().map(|(pid, _)| pid));
        let known = tree.len();
        let mut at = 0;
        while let Some(&parent) = tree.get(at) {
            at += 1;
            for child in children(parent) {
                if !tree.contains(&child) {
                    tree.push(child);
                }
            }
        }
        let found = tree.drain(known..);
        self.commands
            .extend(found.filter_map(|pid| Some((pid, Other::find(pid)?))));
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.find_commands();
        self.signal(true, libc::SIGKILL);
        for (_, command) in &self.commands {
            command.signal(libc::SIGKILL);
        }
    }
}

/// The end of the daemon is a signal for its child alone, and what git started would go on and write files.
/// It can come once for each thread of the daemon, so the shell has to survive the next one until it has told the others.
const ALL_OF_IT: [&str; 3] = [
    "-c",
    // Without `exec`, a function with the name of git that somebody exported runs instead of it.
    "trap 'trap \"\" TERM; kill 0; exit 143' TERM; exec \"$@\" & wait $!",
    "git",
];

/// A program whose helpers write files, and end with the daemon as well.
pub fn whole(program: &Path) -> Program {
    let mut shell = Program::new("/bin/sh");
    shell.args(ALL_OF_IT).arg(program);
    shell
}

/// A program for `follow`.
pub fn start(command: &mut Program) -> io::Result<Plain> {
    let daemon = std::process::id();
    command.process_group(0);
    unsafe {
        command.pre_exec(move || {
            let _ = end_with_parent();
            match std::os::unix::process::parent_id() == daemon {
                true => Ok(()),
                false => Err(io::Error::from_raw_os_error(libc::ESRCH)),
            }
        });
    }
    command.spawn()
}

/// Whether it went well, and the end of its errors. `read` gets all else that it prints. `None` when it took too long.
/// Neither it nor its helpers outlive this. After `patience` it has `grace` to clean up.
pub fn follow(
    mut child: Plain,
    patience: Duration,
    grace: Duration,
    read: &mut dyn FnMut(&[u8]),
) -> io::Result<Option<(bool, Vec<u8>)>> {
    let pid = child.id() as i32;
    let kill = |signal| unsafe { libc::kill(-pid, signal) };
    let exit = match end_of(pid) {
        Ok(exit) => exit,
        Err(error) => {
            kill(libc::SIGKILL);
            child.wait()?;
            return Err(error);
        }
    };
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let fd = |fd: Option<i32>| libc::pollfd {
        fd: fd.unwrap_or(-1),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut open = [
        fd(out.as_ref().map(|out| out.as_raw_fd())),
        fd(err.as_ref().map(|err| err.as_raw_fd())),
        fd(Some(exit.as_raw_fd())),
    ];
    let mut buf = vec![0; 64 * 1024];
    let mut said = vec![];
    let mut deadline = Instant::now() + patience;
    let mut signals = [libc::SIGTERM, libc::SIGKILL].into_iter();
    let mut late = false;
    while open.iter().any(|f| f.fd >= 0) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            late |= open[2].fd >= 0;
            let Some(signal) = signals.next() else { break };
            kill(signal);
            deadline = Instant::now() + grace;
            continue;
        }
        let millis = left.as_millis().clamp(1, 60_000) as i32;
        if unsafe { libc::poll(open.as_mut_ptr(), 3, millis) } <= 0 {
            continue;
        }
        let ready = open.map(|f| f.fd >= 0 && f.revents != 0);
        if ready[0] {
            match out.as_mut().map_or(Ok(0), |out| out.read(&mut buf)) {
                Ok(n) if n > 0 => read(&buf[..n]),
                _ => open[0].fd = -1,
            }
        }
        if ready[1] {
            match err.as_mut().map_or(Ok(0), |err| err.read(&mut buf)) {
                Ok(n) if n > 0 => super::keep_end(&mut said, &buf[..n]),
                _ => open[1].fd = -1,
            }
        }
        if ready[2] {
            open[2].fd = -1;
            // A helper that it left behind can hold the pipes for ever.
            deadline = deadline.min(Instant::now() + grace);
        }
    }
    let status = if open[2].fd < 0 {
        Some(child.wait()?)
    } else {
        child.try_wait()?
    };
    let ok = status.is_some_and(|status| status.success());
    Ok((!late).then_some((ok, said)))
}
