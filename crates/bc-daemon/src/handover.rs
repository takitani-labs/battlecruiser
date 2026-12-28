//! A daemon of another build takes the place of this one while agents work and programs run in the shells.
//!
//! It is the same process: `execve` keeps the children, and what is open. All else that is not in the database goes along
//! in a file without a name. Every struct in there is read by another build than the one that wrote it.

use crate::{DATABASE, core, db, terminal};
use anyhow::{Context, Result, bail, ensure};
use bc_engine::Engine;
use bc_proto::home;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read as _, Seek as _, Write as _};
use std::os::fd::{AsFd as _, AsRawFd, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// All agents can stand still while the other build has a look.
const PATIENCE: Duration = Duration::from_secs(5);

/// Something open that goes along under its number.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Fd(RawFd);

impl Fd {
    /// It stays open for as long as the process lives.
    pub fn leave(open: impl AsRawFd) -> Self {
        let fd = Self(open.as_raw_fd());
        std::mem::forget(open);
        fd
    }

    /// Only once, and only after `HandOver::receive`.
    pub fn take(self) -> OwnedFd {
        unsafe { OwnedFd::from_raw_fd(self.0) }
    }

    fn inherit(self, on: bool) -> std::io::Result<()> {
        let flags = if on { 0 } else { libc::FD_CLOEXEC };
        match unsafe { libc::fcntl(self.0, libc::F_SETFD, flags) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct HandOver {
    /// What runs, and its build. Another file can be there by the time that somebody looks.
    pub exe: PathBuf,
    pub build: String,
    pub lock: Fd,
    pub listener: Fd,
    pub core: core::Kept,
    pub shells: Vec<terminal::Left>,
}

impl HandOver {
    fn fds(&self) -> impl Iterator<Item = Fd> {
        let shells = self.shells.iter().flat_map(terminal::Left::fds);
        let agents = self.core.agents().flat_map(|agent| agent.fds());
        let files = self.core.files.iter().map(|left| left.file);
        [self.lock, self.listener]
            .into_iter()
            .chain(agents)
            .chain(files)
            .chain(shells)
    }

    /// Goes on as `program`, or as what runs now if that one can't. Returns only when both fail.
    pub fn send(mut self, program: &Path) -> anyhow::Error {
        let own = (self.exe, self.build);
        (self.exe, self.build) = (program.into(), String::new());
        let refused = match self.rehearse() {
            Ok(file) => self.exec(program, file),
            Err(error) => error,
        };
        log!("{} can't take over: {refused:#}", program.display());
        (self.exe, self.build) = own;
        // The file can be gone, but not what the kernel runs.
        match self.write() {
            Ok(file) => self.exec("/proc/self/exe".as_ref(), file),
            Err(error) => error,
        }
    }

    fn write(&self) -> Result<File> {
        let file = unsafe { libc::memfd_create(c"handover".as_ptr(), libc::MFD_CLOEXEC) };
        ensure!(file >= 0, std::io::Error::last_os_error());
        let mut file = unsafe { File::from_raw_fd(file) };
        file.write_all(&serde_json::to_vec(self)?)?;
        file.rewind()?;
        Ok(file)
    }

    /// The program reads all of it and changes nothing.
    fn rehearse(&mut self) -> Result<File> {
        self.build = home::build_of(&self.exe)?;
        let file = self.write()?;
        let mut child = Command::new(&self.exe)
            .arg("rehearse")
            .stdin(file.try_clone()?)
            .stdout(Stdio::null())
            .spawn()?;
        agrees(&mut child)?;
        Ok(file)
    }

    fn exec(&self, program: &Path, mut file: File) -> anyhow::Error {
        let fd = Fd(file.as_raw_fd());
        let ready = file
            .rewind()
            .and_then(|()| self.fds().chain([fd]).try_for_each(|fd| fd.inherit(true)));
        match ready {
            Ok(()) => Command::new(program)
                .args(["take-over", &fd.0.to_string()])
                .exec()
                .into(),
            Err(error) => error.into(),
        }
    }

    pub fn receive(fd: &str) -> Result<Self> {
        let fd = Fd(fd.parse().context("Not the number of a file")?);
        let this = Self::read(File::from(fd.take()))?;
        for fd in this.fds() {
            fd.inherit(false)?;
        }
        Ok(this)
    }

    fn read(mut file: File) -> Result<Self> {
        let mut text = vec![];
        file.read_to_end(&mut text)?;
        Ok(serde_json::from_slice(&text)?)
    }
}

fn agrees(child: &mut Child) -> Result<()> {
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > PATIENCE {
            child.kill()?;
            child.wait()?;
            bail!("it does not answer");
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    ensure!(status.success(), "{status}");
    Ok(())
}

/// Whether this program works with the data as it is. If it would upgrade it, a window asks the person first.
pub fn keeps_the_data(program: &Path) -> Result<bool> {
    let mut child = Command::new(program)
        .arg("upgrades")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    agrees(&mut child)?;
    let mut backup = vec![];
    if let Some(mut said) = child.stdout {
        said.read_to_end(&mut backup)?;
    }
    Ok(backup.is_empty())
}

/// Whether this build can go on with what an older one wrote to `stdin`.
pub fn rehearse(dir: &Path, engines: &[Box<dyn Engine>]) -> Result<()> {
    let stdin = std::io::stdin().as_fd().try_clone_to_owned()?;
    let this = HandOver::read(stdin.into())?;
    let database = dir.join(DATABASE);
    db::upgrades(&database).map_err(|error| crate::cannot_open(&database, &error))?;
    for agent in this.core.agents() {
        agent.protocol(engines)?;
    }
    Ok(())
}

/// Bytes in JSON.
pub mod base64 {
    use ::base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(from)?)
            .map_err(D::Error::custom)
    }
}
