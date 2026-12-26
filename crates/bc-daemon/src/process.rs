use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt as _;
use std::process::ExitStatus;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::process::Child;

/// A child of this process.
pub enum Process {
    Started(Child),
    /// The daemon before this one started it.
    Taken(Pid, AsyncFd<OwnedFd>),
}

impl Process {
    pub fn take(pid: i32) -> io::Result<Self> {
        let pid = Pid::from_raw(pid).ok_or(io::ErrorKind::InvalidInput)?;
        let fd = pidfd_open(pid, PidfdFlags::empty())?;
        let fd = AsyncFd::with_interest(fd, Interest::READABLE)?;
        Ok(Self::Taken(pid, fd))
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
            if let Self::Taken(_, fd) = self {
                fd.readable().await?.clear_ready();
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
