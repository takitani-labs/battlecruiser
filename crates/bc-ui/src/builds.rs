//! Whether another build lies where this window came from.

use bc_proto::home;
use rustix::fs::inotify::{CreateFlags, WatchFlags, add_watch, init};
use smol::Async;
use std::future::pending;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

type Build = Option<String>;

pub struct Builds {
    exe: PathBuf,
    /// Of the window and of the daemon, when the window started.
    first: [Build; 2],
    /// `None` when the system does not tell what happens to files.
    news: Option<Async<OwnedFd>>,
}

impl Builds {
    /// `exe` is what this process was started from. Ask for its name at the start: once another file is there, the system
    /// has none for it.
    pub fn new(exe: PathBuf) -> Self {
        let news = init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK);
        Self {
            first: lying(&exe),
            news: news.ok().and_then(|news| Async::new(news).ok()),
            exe,
        }
    }

    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// `daemon` is the build of the one that runs. That one comes and goes by itself when there is nothing to do.
    pub fn is_newer(&self, daemon: &str) -> bool {
        self.watch();
        let [window, program] = lying(&self.exe);
        // In the middle of a build there can be none.
        let other = |now: &Build, first: &Build| now.is_some() && now != first;
        other(&window, &self.first[0])
            || other(&program, &self.first[1]) && program.as_deref() != Some(daemon)
    }
}

impl Builds {
    /// Again each time: whoever starts over puts another folder there.
    fn watch(&self) {
        let flags = WatchFlags::CREATE
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO;
        if let (Some(news), Some(folder)) = (&self.news, self.exe.parent()) {
            let _ = add_watch(news, folder, flags);
        }
    }

    /// Once something happened beside the program since the last look.
    pub async fn changed(&self) {
        let mut what = [0; 4096];
        let read = |news: &OwnedFd| Ok::<_, io::Error>(rustix::io::read(news, &mut what)?);
        let told = match &self.news {
            Some(news) => news.read_with(read).await.is_ok(),
            None => false,
        };
        if !told {
            pending().await
        }
    }
}

pub(crate) fn daemon_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("battlecruiserd")
}

fn lying(exe: &Path) -> [Build; 2] {
    [exe, &daemon_beside(exe)].map(|file| home::build_of(file).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_build_is_newer_when_a_reload_would_change_something() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("battlecruiser");
        let daemon = daemon_beside(&exe);
        fs::write(&exe, "1").unwrap();
        fs::write(&daemon, "1").unwrap();
        let runs = home::build_of(&daemon).unwrap();
        let builds = Builds::new(exe.clone());
        assert!(!builds.is_newer(&runs));
        // One that was not replaced when this window came will not be the next time.
        assert!(!builds.is_newer("older"));

        fs::write(&daemon, "22").unwrap();
        assert!(builds.is_newer(&runs));
        assert!(!builds.is_newer(&home::build_of(&daemon).unwrap()));
        fs::remove_file(&daemon).unwrap();
        assert!(!builds.is_newer(&runs));

        fs::remove_file(&exe).unwrap();
        assert!(!builds.is_newer(&runs));
        fs::write(&exe, "22").unwrap();
        assert!(builds.is_newer(&runs));
    }
}
