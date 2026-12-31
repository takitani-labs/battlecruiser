mod database;
mod files;

pub(crate) use database::workspace;
pub(crate) use files::typed;

use bc_engine::{Listing, Past, rows};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub(crate) enum Store {
    Antigravity,
    Gemini,
    Kimi,
    Grok,
    OpenCode,
    Muse,
}

impl Store {
    pub fn folder(self, home: &Path) -> PathBuf {
        match self {
            Self::Gemini => home.join("tmp"),
            Self::Grok | Self::Kimi => home.join("sessions"),
            Self::Muse => home.join("../../.local/share/muse"),
            _ => home.to_owned(),
        }
    }

    pub fn read(self, homes: &[PathBuf], only: Option<&str>) -> Listing {
        let mut list = Listing::default();
        let mut stores = BTreeMap::<_, Vec<_>>::new();
        for home in homes {
            let path = self.folder(home);
            match bc_engine::system::real(&path) {
                Ok(folder) => stores.entry(folder).or_default().push(home.clone()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => list.failed(&path, e),
            }
        }
        for (folder, homes) in stores {
            let start = list.sessions.len();
            match self {
                Self::Gemini => files::chats(&folder, only, &mut list),
                Self::Kimi | Self::Grok => self.files(&folder, only, &mut list),
                Self::Antigravity | Self::Muse | Self::OpenCode => {
                    self.database(&folder, only, &mut list)
                }
            }
            for past in &mut list.sessions[start..] {
                past.homes.clone_from(&homes);
                past.title = rows::line(&past.title);
            }
        }
        list.sessions.sort_by_key(|s| std::cmp::Reverse(s.last));
        let mut seen = HashSet::new();
        list.sessions.retain(|s| seen.insert(s.id.clone()));
        list
    }

    pub fn find(self, homes: &[PathBuf], id: &str) -> io::Result<Option<Past>> {
        let mut list = self.read(homes, Some(id));
        if list.sessions.is_empty() && !list.errors.is_empty() {
            return Err(io::Error::other(list.errors.join(", ")));
        }
        Ok(list.sessions.pop())
    }
}

fn bytes(path: &Path) -> u64 {
    path.metadata()
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len())
}
