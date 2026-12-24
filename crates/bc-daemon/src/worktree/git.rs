//! Runs `git`, for as long as it may take and not longer. What goes wrong is a sentence for the person.

use bc_engine::rows::line;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub type Arg<'a> = &'a dyn AsRef<OsStr>;

/// Nothing that a repository configures runs, except for its filters: without them git takes a file for changed that is
/// not.
const SETTINGS: [&str; 11] = [
    "--no-pager",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "hook.post-checkout.enabled=false",
    "-c",
    "hook.post-index-change.enabled=false",
    "-c",
    "hook.reference-transaction.enabled=false",
];

const ENV: [(&str, &str); 6] = [
    ("LC_ALL", "C"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", ""),
    ("SSH_ASKPASS_REQUIRE", "never"),
];

/// Between asking it to end, so that it can clean up, and killing it.
const GRACE: Duration = Duration::from_secs(2);

pub struct Git {
    pub program: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// How long it may look for something.
    pub look: Duration,
    /// How long it may write or delete the files of a worktree.
    pub work: Duration,
}

pub struct Said {
    pub ok: bool,
    pub out: Vec<u8>,
    /// Why, when it is not `ok`.
    pub why: String,
}

impl Git {
    pub fn new() -> Self {
        let own = |name: &OsStr| name.as_encoded_bytes().starts_with(b"GIT_");
        Self {
            program: "git".into(),
            env: std::env::vars_os().filter(|(name, _)| !own(name)).collect(),
            look: Duration::from_secs(60),
            work: Duration::from_secs(300),
        }
    }

    /// The answer to a question that git can also say no to.
    pub fn ask(&self, dir: &Path, args: &[Arg]) -> Result<Said, String> {
        self.said(dir, args, self.look)
    }

    fn said(&self, dir: &Path, args: &[Arg], patience: Duration) -> Result<Said, String> {
        let mut tries = 0;
        loop {
            let mut out = vec![];
            let mut read = |data: &[u8]| out.extend_from_slice(data);
            let (ok, why) = self.run(dir, args, patience, &mut read)?;
            tries += 1;
            // Another git that adds a worktree writes this file, and is not done with it.
            if ok || tries == 100 || !why.contains("/commondir: ") {
                return Ok(Said { ok, out, why });
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn get(&self, dir: &Path, args: &[Arg]) -> Result<Vec<u8>, String> {
        let said = self.ask(dir, args)?;
        if said.ok { Ok(said.out) } else { Err(said.why) }
    }

    /// The one line that it prints.
    pub fn line(&self, dir: &Path, args: &[Arg]) -> Result<OsString, String> {
        self.get(dir, args).map(one)
    }

    /// `None` when it says no.
    pub fn find(&self, dir: &Path, args: &[Arg]) -> Result<Option<String>, String> {
        let said = self.ask(dir, args)?;
        Ok(said
            .ok
            .then(|| one(said.out).to_string_lossy().into_owned()))
    }

    pub fn work(&self, dir: &Path, args: &[Arg]) -> Result<(), String> {
        let said = self.said(dir, args, self.work)?;
        if said.ok { Ok(()) } else { Err(said.why) }
    }

    /// The folder that holds the whole repository around `dir`. `None` when there is none.
    pub fn root(&self, dir: &Path) -> Result<Option<PathBuf>, String> {
        // The dot asks for the right to enter it too.
        if let Err(error) = dir.join(".").metadata() {
            return Err(match error.kind() {
                io::ErrorKind::PermissionDenied => format!("{}: {error}.", dir.display()),
                _ => format!("The folder {} is gone.", dir.display()),
            });
        }
        let said = self.ask(dir, &[&"rev-parse", &"--show-toplevel"])?;
        let none = ["not a git repository", "must be run in a work tree"];
        if said.ok {
            Ok(Some(one(said.out).into()))
        } else if none.iter().any(|none| said.why.contains(none)) {
            Ok(None)
        } else {
            Err(said.why)
        }
    }

    /// Whether it went well, and else why not. `read` gets all that it prints.
    pub fn run(
        &self,
        dir: &Path,
        args: &[Arg],
        patience: Duration,
        read: &mut dyn FnMut(&[u8]),
    ) -> Result<(bool, String), String> {
        let mut command = Command::new(&self.program);
        command
            .args(SETTINGS)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .envs(ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let daemon = std::process::id();
        unsafe {
            command.pre_exec(move || {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                match std::os::unix::process::parent_id() == daemon {
                    true => Ok(()),
                    false => Err(io::Error::from_raw_os_error(libc::ESRCH)),
                }
            });
        }
        let child = command.spawn().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound if dir.is_dir() => "Git is not installed.".into(),
            _ => format!("Git could not be started: {error}."),
        })?;
        match follow(child, patience, read) {
            Ok(Some(ended)) => Ok(ended),
            Ok(None) => Err(format!(
                "Git did not finish within {} seconds.",
                patience.as_secs()
            )),
            Err(error) => Err(format!("Git could not be read: {error}.")),
        }
    }
}

fn one(mut line: Vec<u8>) -> OsString {
    line.pop_if(|end| *end == b'\n');
    OsString::from_vec(line)
}

/// `None` when it took too long. Neither it nor its helpers outlive this.
fn follow(
    mut child: Child,
    patience: Duration,
    read: &mut dyn FnMut(&[u8]),
) -> io::Result<Option<(bool, String)>> {
    let pid = child.id() as i32;
    let kill = |signal| unsafe { libc::kill(-pid, signal) };
    let exit = match unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } {
        fd if fd >= 0 => unsafe { OwnedFd::from_raw_fd(fd as i32) },
        _ => {
            let error = io::Error::last_os_error();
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
        fd(out.as_ref().map(AsRawFd::as_raw_fd)),
        fd(err.as_ref().map(AsRawFd::as_raw_fd)),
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
            deadline = Instant::now() + GRACE;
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
                Ok(n) if n > 0 => {
                    said.extend_from_slice(&buf[..n]);
                    said.drain(..said.len().saturating_sub(8192));
                }
                _ => open[1].fd = -1,
            }
        }
        if ready[2] {
            open[2].fd = -1;
            // A helper that it left behind can hold the pipes for ever.
            deadline = deadline.min(Instant::now() + GRACE);
        }
    }
    let status = if open[2].fd < 0 {
        Some(child.wait()?)
    } else {
        child.try_wait()?
    };
    let ok = status.is_some_and(|status| status.success());
    Ok((!late).then(|| (ok, why(&said))))
}

/// What git says last is why it stops. Before that it can warn about every file.
fn why(said: &[u8]) -> String {
    let said = String::from_utf8_lossy(said);
    let after = |start| said.lines().rev().find_map(|line| line.strip_prefix(start));
    let last = || said.lines().rev().find(|line| !line.trim().is_empty());
    let reason = after("fatal: ").or_else(|| after("error: ")).or_else(last);
    match line(reason.unwrap_or_default()).trim_end_matches(['.', ';']) {
        "" => "Git failed and did not say why.".into(),
        reason => format!("Git says: {reason}."),
    }
}
