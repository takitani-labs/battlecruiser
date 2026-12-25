use bc_engine::Env;
use bc_proto::terminal::Size;
use bc_proto::{CallError, ErrorCode};
use rustix::io::ioctl_fionbio;
use rustix::process::test_kill_process_group;
use rustix::process::{Signal, ioctl_tiocsctty, kill_process_group, setsid};
use rustix::pty::{OpenptFlags, ioctl_tiocgptpeer, openpt, ptsname, unlockpt};
use rustix::termios::{
    InputModes, OptionalActions, Winsize, tcgetattr, tcgetpgrp, tcgetsid, tcsetattr, tcsetwinsize,
};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout};

/// What a program gets to end by itself.
pub const GRACE: Duration = Duration::from_secs(2);

/// Our side of a pseudo terminal. It hangs up when the last `Arc` goes.
pub type Pty = Arc<File>;

pub struct Shell {
    pub child: Child,
    /// While this is open, `pty` waits for more to read also when no program has the terminal open.
    inside: OwnedFd,
}

/// Both sides of a new one. No other child of the daemon inherits them.
pub fn open(size: Size) -> io::Result<(Pty, OwnedFd)> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let pty = openpt(flags)?;
    unlockpt(&pty)?;
    ioctl_fionbio(&pty, true)?;
    let mut modes = tcgetattr(&pty)?;
    modes.input_modes |= InputModes::IUTF8;
    tcsetattr(&pty, OptionalActions::Now, &modes)?;
    let inside = ioctl_tiocgptpeer(&pty, flags)?;
    let pty = File::from(pty);
    resize(&pty, size)?;
    Ok((Arc::new(pty), inside))
}

pub fn resize(pty: &File, size: Size) -> io::Result<()> {
    let size = Winsize {
        ws_row: size.rows,
        ws_col: size.columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    Ok(tcsetwinsize(pty, size)?)
}

/// Whether something besides the shell runs in the terminal, in front or in the background. The helpers that a shell
/// starts for itself are not connected to it.
pub fn is_busy(pty: &File) -> bool {
    let (Ok(shell), Ok(name)) = (tcgetsid(pty), ptsname(pty, vec![])) else {
        return false;
    };
    if tcgetpgrp(pty).is_ok_and(|front| front != shell) {
        return true;
    }
    let shell = shell.as_raw_nonzero();
    let children = fs::read_to_string(format!("/proc/{shell}/task/{shell}/children"));
    let terminal = Path::new(OsStr::from_bytes(name.as_bytes()));
    children
        .unwrap_or_default()
        .split_whitespace()
        .any(|child| {
            let file = |fd| fs::read_link(format!("/proc/{child}/fd/{fd}"));
            (0..3).any(|fd| file(fd).is_ok_and(|file| file == terminal))
        })
}

impl Shell {
    pub fn start(env: &Env, cwd: &Path, inside: OwnedFd) -> Result<Self, CallError> {
        // The dot asks for the right to enter it too.
        if let Err(error) = cwd.join(".").metadata() {
            let (code, why) = match error.kind() {
                io::ErrorKind::PermissionDenied => (ErrorCode::Denied, "can't be opened"),
                _ => (ErrorCode::NotFound, "is gone"),
            };
            let message = format!("The folder {} {why}.", cwd.display());
            return Err(CallError { code, message });
        }
        let program = bc_engine::var(env, "SHELL").unwrap_or(OsStr::new("/bin/sh"));
        let start = || -> io::Result<Child> {
            let mut command = Command::new(program);
            command
                .current_dir(cwd)
                .env_clear()
                .envs(env.iter().map(|(name, value)| (name, value)))
                .env("TERM", "xterm-256color")
                .env("COLORTERM", "truecolor")
                .stdin(inside.try_clone()?)
                .stdout(inside.try_clone()?)
                .stderr(inside.try_clone()?);
            unsafe {
                command.pre_exec(|| {
                    // What the daemon ignores, the shell would ignore too.
                    for signal in 1..=64 {
                        libc::signal(signal, libc::SIG_DFL);
                    }
                    setsid()?;
                    Ok(ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?)
                });
            }
            command.spawn()
        };
        match start() {
            Ok(child) => Ok(Self { child, inside }),
            Err(error) => Err(CallError {
                code: ErrorCode::Internal,
                message: format!("Could not start {}: {error}.", program.display()),
            }),
        }
    }

    /// Hangs up, as closing the window of a terminal does. What the shell had in front and is still there after a
    /// moment is killed.
    pub async fn end(self, pty: Pty) {
        let Self { mut child, inside } = self;
        let front = tcgetpgrp(&pty).ok();
        drop((pty, inside));
        let until = Instant::now() + GRACE;
        loop {
            let ended = !matches!(child.try_wait(), Ok(None));
            if ended && front.is_none_or(|front| test_kill_process_group(front).is_err()) {
                return;
            }
            if Instant::now() > until {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
        if let Some(front) = front {
            let _ = kill_process_group(front, Signal::KILL);
        }
        let _ = child.start_kill();
        let _ = timeout(GRACE, child.wait()).await;
    }
}
