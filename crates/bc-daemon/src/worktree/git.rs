//! Runs `git`, for as long as it may take and not longer. What goes wrong is a sentence for the person.

use crate::system;
use bc_engine::rows::line;
use bc_engine::system::OsStringExt as _;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

pub type Arg<'a> = &'a dyn AsRef<OsStr>;

/// Nothing that a repository configures runs, except for its filters: without them git takes a file for changed that is
/// not.
pub const SETTINGS: [&str; 13] = [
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
    // All branches are in one file then, and the usual tenth of a second is short when many start at once.
    "-c",
    "reftable.lockTimeout=10000",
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
    /// How long it may write the files of a worktree.
    pub work: Duration,
    /// A folder for files of its own.
    pub scratch: PathBuf,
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
            scratch: std::env::temp_dir(),
        }
    }

    pub fn with(&self, name: &str, value: impl Into<OsString>) -> Self {
        let mut env = self.env.clone();
        env.push((name.into(), value.into()));
        Self {
            program: self.program.clone(),
            env,
            scratch: self.scratch.clone(),
            ..*self
        }
    }

    /// The answer to a question that git can also say no to.
    pub fn ask(&self, dir: &Path, args: &[Arg]) -> Result<Said, String> {
        self.said(dir, args, false)
    }

    fn said(&self, dir: &Path, args: &[Arg], writes: bool) -> Result<Said, String> {
        let mut tries = 0;
        loop {
            let mut out = vec![];
            let mut read = |data: &[u8]| out.extend_from_slice(data);
            let (ok, why) = self.run(dir, args, writes, &mut read)?;
            tries += 1;
            // Another git that adds a worktree is not done with the first file yet, or just removed the second.
            let meets = ["/commondir: ", "/locked': "]
                .iter()
                .any(|file| why.contains(file));
            if ok || tries == 100 || !meets {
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
        let said = self.said(dir, args, true)?;
        if said.ok { Ok(()) } else { Err(said.why) }
    }

    /// What is not committed, each path after two letters and a space. Of a new folder with `normal` only its name, and
    /// with `all` each file.
    pub fn status(&self, dir: &Path, untracked: &str) -> Result<Vec<u8>, String> {
        let untracked = format!("--untracked-files={untracked}");
        let status: [Arg; 6] = [
            &"status",
            &"--porcelain",
            &"-z",
            &"--no-renames",
            &"--ignore-submodules=none",
            &untracked,
        ];
        self.get(dir, &status)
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

    /// Whether it went well, and else why not. `read` gets all that it prints. One that `writes` has more time.
    pub fn run(
        &self,
        dir: &Path,
        args: &[Arg],
        writes: bool,
        read: &mut dyn FnMut(&[u8]),
    ) -> Result<(bool, String), String> {
        let (mut command, patience) = if writes {
            (system::whole(&self.program), self.work)
        } else {
            (Command::new(&self.program), self.look)
        };
        command
            .args(SETTINGS)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .envs(ENV)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let started = system::start(&mut command).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound if dir.is_dir() => "Git is not installed.".into(),
            _ => format!("Git could not be started: {error}."),
        })?;
        match system::follow(started, patience, GRACE, read) {
            Ok(Some((ok, said))) => Ok((ok, why(&said))),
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

/// What git says last is why it stops, and the last error before that is why it had to. It can also warn about every file.
fn why(said: &[u8]) -> String {
    let said = String::from_utf8_lossy(said);
    let after = |start| said.lines().rev().find_map(|line| line.strip_prefix(start));
    let last = || said.lines().rev().find(|line| !line.trim().is_empty());
    let (error, fatal) = (after("error: "), after("fatal: "));
    let none = error.is_none() && fatal.is_none();
    let reasons = [error, fatal, none.then(last).flatten()].into_iter();
    let reasons = reasons.flatten().map(line).filter_map(|reason| {
        let reason = reason.trim_end_matches(['.', ';']);
        (!reason.is_empty()).then(|| format!(" {reason}."))
    });
    match reasons.collect::<String>().as_str() {
        "" => "Git failed and did not say why.".into(),
        reasons => format!("Git says:{reasons}"),
    }
}
