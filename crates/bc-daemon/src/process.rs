use rustix::process::Pid;
use std::io;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;
use tokio::process::Child;
use tokio::signal::unix::{Signal, SignalKind, signal};

/// A child of this process.
pub enum Process {
    Started(Child),
    /// The daemon before this one started it. The signal comes when any child is over.
    Taken(Pid, Signal),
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
