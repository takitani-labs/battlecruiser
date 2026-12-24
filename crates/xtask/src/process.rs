//! On Linux a separate process owns the run, so even SIGKILL of the command closes
//! its pipe and lets it reap its children and remove the private home.

use anyhow::{Context as _, Result, ensure};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, io};

pub fn supervise() -> Result<ExitCode> {
    let scratch = tempfile::Builder::new()
        .prefix("bc-perf-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in("/tmp")?;
    let _children = Children::own()?;
    let mut child = Command::new(env::current_exe()?)
        .env("BC_PERF_DIR", scratch.path())
        .arg("measure")
        .args(env::args_os().skip(2))
        .process_group(0)
        .stdin(Stdio::piped())
        .spawn()?;
    let _pipe = child.stdin.take();
    Ok(if child.wait()?.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

pub fn scratch() -> Result<PathBuf> {
    let path = PathBuf::from(env::var_os("BC_PERF_DIR").context("run xtask perf")?);
    ensure!(
        path.parent() == Some(Path::new("/tmp"))
            && path
                .file_name()
                .is_some_and(|s| s.as_encoded_bytes().starts_with(b"bc-perf-")),
        "invalid benchmark folder"
    );
    Ok(path)
}

pub fn pause(time: Duration) -> Result<()> {
    let mut pipe = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut pipe, 1, time.as_millis() as i32) };
    if ready < 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(ready == 0, "benchmark interrupted");
    Ok(())
}

pub struct Children;

impl Children {
    pub fn own() -> Result<Self> {
        // The window starts a daemon that outlives it. Adopt it, including if
        // the window dies between spawning it and opening the socket.
        fs::File::open("/proc/thread-self/children").context("cannot track benchmark children")?;
        if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self)
    }
}

impl Drop for Children {
    fn drop(&mut self) {
        // Only our unreaped, direct children. Killing a child can give us
        // more to reap (for example rustc when interrupted during a build).
        while let Ok(children) = fs::read_to_string("/proc/thread-self/children") {
            if children.trim().is_empty() {
                break;
            }
            for pid in children
                .split_whitespace()
                .filter_map(|s| s.parse::<i32>().ok())
            {
                if pid > 0 {
                    unsafe {
                        libc::kill(pid, libc::SIGKILL);
                        libc::waitpid(pid, std::ptr::null_mut(), 0);
                    }
                }
            }
        }
    }
}

pub struct Process(Child);

impl Process {
    pub fn start(command: &mut Command) -> Result<Self> {
        command
            .stdin(Stdio::null())
            .spawn()
            .map(Self)
            .with_context(|| format!("start {}", command.get_program().to_string_lossy()))
    }

    pub fn pid(&self) -> u32 {
        self.0.id()
    }

    pub fn running(&mut self) -> Result<()> {
        if let Some(status) = self.0.try_wait()? {
            anyhow::bail!("process {} exited early ({status})", self.pid());
        }
        Ok(())
    }

    pub fn wait_while(
        &mut self,
        timeout: Duration,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<ExitStatus> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            check()?;
            ensure!(
                start.elapsed() < timeout,
                "process {} timed out after {timeout:?}",
                self.pid()
            );
            pause(Duration::from_millis(20))?;
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
