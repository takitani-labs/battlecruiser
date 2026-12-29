//! Whether another build lies where this window came from.

#[cfg(target_os = "linux")]
#[path = "builds/linux.rs"]
mod news;
#[cfg(target_os = "macos")]
#[path = "builds/macos.rs"]
mod news;
#[cfg(windows)]
#[path = "builds/windows.rs"]
mod news;

use bc_proto::home;
use news::News;
use std::future::pending;
use std::path::{Path, PathBuf};

type Build = Option<String>;

pub struct Builds {
    exe: PathBuf,
    /// Of the window and of the daemon, when the window started.
    first: [Build; 2],
    /// `None` when the system does not tell what happens to files.
    news: Option<News>,
}

impl Builds {
    /// `exe` is what this process was started from. Ask for its name at the start: once another file is there, the system
    /// has none for it.
    pub fn new(exe: PathBuf) -> Self {
        Self {
            first: lying(&exe),
            news: News::new().ok(),
            exe,
        }
    }

    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// `daemon` is the build of the one that runs. Another window can have replaced it.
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
        if let (Some(news), Some(folder)) = (&self.news, self.exe.parent()) {
            news.watch(folder);
        }
    }

    /// Once something happened beside the program since the last look.
    pub async fn changed(&self) {
        let told = match &self.news {
            Some(news) => news.next().await.is_ok(),
            None => false,
        };
        if !told {
            pending().await
        }
    }
}

pub(crate) fn daemon_beside(exe: &Path) -> PathBuf {
    exe.with_file_name(format!("battlecruiserd{}", std::env::consts::EXE_SUFFIX))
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
