use super::{GRACE, enter, not_started};
use crate::system::{self, Open, Process};
use bc_engine::Env;
use bc_engine::system::{all, terminal};
use bc_proto::CallError;
use bc_proto::terminal::Size;
use rustix::io::ioctl_fionbio;
use rustix::process::test_kill_process_group;
use rustix::process::{Pid, Signal, ioctl_tiocsctty, kill_process, kill_process_group, setsid};
use rustix::pty::ptsname;
use rustix::termios::{InputModes, OptionalActions, Winsize, tcgetattr, tcsetattr, tcsetwinsize};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncReadExt, Interest};
use tokio::process::{Child, Command};
use tokio::time::error::Elapsed;
use tokio::time::{Instant, sleep, timeout};

/// Systemd ends all that is in the unit of the daemon together with it, also what closing a terminal leaves alone, like
/// `tmux`. So a shell gets a unit of its own.
const SCOPE: [&str; 7] = [
    "--user",
    "--scope",
    "--quiet",
    "--collect",
    // A program that runs out of memory would take all the others in there with it.
    "--property=OOMPolicy=continue",
    // When the computer goes off, the daemon goes first and keeps what is on the screen.
    "--property=Before=battlecruiserd.service",
    "--",
];
/// How long systemd is not asked again when it did not answer. Each time costs `GRACE`.
pub const SILENCE: Duration = Duration::from_secs(3600);
/// The empty line tells us that it is in there. Before that, errors do not go to the terminal.
const INSIDE: [&str; 3] = ["/bin/sh", "-c", r#"echo >&2; exec "$0" 2>&1"#];

/// Our side of a pseudo terminal. It hangs up when the last `Arc` goes.
pub type Pty = Arc<File>;

/// The other side, for the programs in it.
pub type Inside = OwnedFd;

/// What is typed into a terminal and what it shows.
pub struct Wire(AsyncFd<Pty>);

impl Wire {
    pub fn new(pty: &Pty, _: &mut Shell) -> io::Result<Self> {
        // SAFETY: the `Arc` keeps the file open, and it is always the same one.
        Ok(Self(unsafe { AsyncFd::register(pty.clone()) }?))
    }

    pub async fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        let write = |pty: &Pty| (&**pty).write(bytes);
        self.0.async_io(Interest::WRITABLE, write).await
    }

    pub async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let read = |pty: &Pty| read(pty, buf);
        self.0.async_io(Interest::READABLE, read).await
    }

    /// What there is to read already.
    pub async fn rest(&self, buf: &mut [u8]) -> io::Result<usize> {
        read(self.0.get_ref(), buf)
    }
}

/// As much as there is and fits.
fn read(mut pty: &File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match pty.read(&mut buf[n..]) {
            Ok(0) if n == 0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(0) => break,
            Ok(more) => n += more,
            Err(_) if n > 0 => break,
            Err(error) => return Err(error),
        }
    }
    Ok(n)
}

/// The file system and the number of a file. Terminals in containers have the same names and numbers as ours.
type Place = (u64, u64);

pub struct Shell {
    pub process: Process,
    /// While this is open, `pty` waits for more to read also when no program has the terminal open.
    pub inside: Inside,
}

/// Both sides of a new one. No other child of the daemon inherits them.
pub fn open(size: Size) -> io::Result<(Pty, OwnedFd)> {
    let (pty, inside) = system::terminal()?;
    ioctl_fionbio(&pty, true)?;
    let mut modes = tcgetattr(&pty)?;
    modes.input_modes |= InputModes::IUTF8;
    tcsetattr(&pty, OptionalActions::Now, &modes)?;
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

fn place(file: impl AsRef<Path>) -> Option<Place> {
    let file = fs::metadata(file).ok()?;
    Some((file.dev(), file.ino()))
}

/// The processes that read from a terminal or write to it. For all shells together, because it looks at each process.
/// One that only its errors can reach the terminal, such as `wl-copy`, stays for as long as it likes and is not meant.
pub fn connected() -> Vec<(Pid, Place)> {
    #[cfg(test)]
    super::PASSES.set(super::PASSES.get() + 1);
    let files = all().into_iter().flat_map(|pid| [(pid, 0), (pid, 1)]);
    let connected = files.filter_map(|(pid, fd)| {
        let terminal = terminal(pid, fd)?;
        Some((Pid::from_raw(pid)?, place(terminal)?))
    });
    connected.collect()
}

/// Whether something besides the shell runs in the terminal, whoever started it. The helpers that a shell starts for
/// itself are not connected to it.
pub fn is_busy(pty: &File, connected: &[(Pid, Place)]) -> bool {
    let (Some(shell), Ok(name)) = (system::shell_of(pty), ptsname(pty, vec![])) else {
        return false;
    };
    let here = place(OsStr::from_bytes(name.as_bytes()));
    has_program(pty) || (connected.iter()).any(|(pid, place)| *pid != shell && Some(*place) == here)
}

/// Whether something is in front of the shell. That costs next to nothing to know.
pub fn has_program(pty: &File) -> bool {
    let (shell, front) = (system::shell_of(pty), system::front_of(pty));
    shell.is_some() && front.is_some() && shell != front
}

/// Whether systemd started this daemon itself, and not something that started it.
fn is_unit(env: &Env) -> bool {
    let daemon = std::process::id().to_string();
    bc_engine::var(env, "SYSTEMD_EXEC_PID").is_some_and(|pid| pid == OsStr::new(&daemon))
}

pub fn pty(open: Open) -> io::Result<Pty> {
    Ok(Arc::new(open.into()))
}

impl Shell {
    /// Of the daemon before this one.
    pub fn take(pid: i32, inside: Open) -> io::Result<Self> {
        let process = Process::take(pid)?;
        Ok(Self { process, inside })
    }

    /// `silent` is since when systemd does not answer.
    pub async fn start(
        env: &Env,
        cwd: &Path,
        _: &Pty,
        inside: OwnedFd,
        silent: &Mutex<Option<Instant>>,
        launch: Option<&bc_engine::Launch>,
    ) -> Result<Self, CallError> {
        enter(cwd)?;
        let command = |program: &OsStr| -> io::Result<Command> {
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
                    // What the daemon ignores or blocks, the shell would too.
                    for signal in 1..=64 {
                        libc::signal(signal, libc::SIG_DFL);
                    }
                    let mut none = std::mem::zeroed();
                    libc::sigemptyset(&mut none);
                    libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
                    setsid()?;
                    Ok(ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?)
                });
            }
            Ok(command)
        };
        if let Some(launch) = launch {
            let child = command(launch.program.as_os_str())
                .and_then(|mut command| command.args(&launch.args).spawn())
                .map_err(|error| not_started(&launch.program, &error))?;
            return Ok(Self {
                process: Process::Started(child),
                inside,
            });
        }
        let program = bc_engine::var(env, "SHELL").unwrap_or(OsStr::new("/bin/sh"));
        let silent = || silent.lock().unwrap_or_else(PoisonError::into_inner);
        let answers = silent().is_none_or(|since| since.elapsed() > SILENCE);
        if is_unit(env)
            && answers
            && let Ok(mut scope) = command(OsStr::new("systemd-run"))
        {
            match in_scope(scope.args(SCOPE).args(INSIDE).arg(program)).await {
                Ok(Some(child)) => {
                    return Ok(Self {
                        process: Process::Started(child),
                        inside,
                    });
                }
                Ok(None) => {}
                Err(_) => *silent() = Some(Instant::now()),
            }
        }
        match command(program).and_then(|mut command| command.spawn()) {
            Ok(child) => Ok(Self {
                process: Process::Started(child),
                inside,
            }),
            Err(error) => Err(not_started(Path::new(program), &error)),
        }
    }

    /// Hangs up, as closing the window of a terminal does. What the shell had in front and is still there after a
    /// moment is killed.
    pub async fn end(self, pty: Pty) {
        let Self {
            mut process,
            inside,
        } = self;
        let mut front = system::front_of(&pty);
        drop((pty, inside));
        let until = Instant::now() + GRACE;
        loop {
            let ended = !matches!(process.try_wait(), Ok(None));
            // Another program can get the number of one that is gone.
            front = front.filter(|front| test_kill_process_group(*front).is_ok());
            if ended && front.is_none() {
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
        if let Some(shell) = Pid::from_raw(process.id()) {
            let _ = kill_process(shell, Signal::KILL);
        }
        let _ = timeout(GRACE, process.wait()).await;
    }
}

/// `None` when there is no systemd or it refuses. It is an error when it does not answer in time.
async fn in_scope(command: &mut Command) -> Result<Option<Child>, Elapsed> {
    let Ok(mut child) = command.stderr(Stdio::piped()).spawn() else {
        return Ok(None);
    };
    let Some(mut said) = child.stderr.take() else {
        return Ok(None);
    };
    let answer = timeout(GRACE, said.read_u8()).await;
    if let Ok(Ok(b'\n')) = answer {
        return Ok(Some(child));
    }
    let _ = child.kill().await;
    answer.map(|_| None)
}
