use super::{PART, Tail, last_line, tail};
use crate::core::{Client, Input};
use crate::hub::Sender;
use bc_proto::{Follow, ItemId, Printed};
use rustix::fd::OwnedFd;
use rustix::fs::{self, inotify};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::runtime::Handle;
use tokio::sync::{Mutex, Semaphore, oneshot};
use tokio::task::spawn_blocking;

/// Between two looks, however fast a program prints.
pub(super) const GAP: Duration = Duration::from_millis(200);
/// Between two looks when the file system does not tell of a change.
pub(super) const BLIND: Duration = Duration::from_secs(1);
/// Enough for the last line.
const LINE: usize = 8 * 1024;

/// Reads the files off the hub. One that hangs keeps a thread of the runtime, so there are never many of those.
pub struct Outputs {
    hub: Sender,
    rt: Handle,
    /// Dropping one ends it.
    followed: HashMap<(Client, Follow), oneshot::Sender<()>>,
    looking: HashMap<ItemId, Weak<Mutex<()>>>,
    keeping: Arc<Semaphore>,
}

impl Outputs {
    pub fn new(hub: Sender, rt: Handle) -> Self {
        Self {
            hub,
            rt,
            followed: HashMap::new(),
            looking: HashMap::new(),
            keeping: Arc::new(Semaphore::new(16)),
        }
    }

    /// What the program of a call left, now that it is over.
    pub fn keep(&self, item: ItemId, path: String) {
        let (hub, keeping) = (self.hub.clone(), self.keeping.clone());
        self.rt.spawn(async move {
            let one = keeping.acquire_owned().await;
            let found = spawn_blocking(move || {
                let _one = one;
                tail(Path::new(&path), PART, None)
            });
            let found = found.await.unwrap_or_default();
            let _ = hub.send(Input::Kept(item, found).into()).await;
        });
    }

    /// `queued`: how much waits for this client to read it.
    pub fn follow(&mut self, client: Client, of: Follow, path: String, queued: Arc<AtomicUsize>) {
        let look = self.look_at(of.item);
        let (end, ended) = oneshot::channel();
        let hub = self.hub.clone();
        self.rt.spawn(async move {
            tokio::select! {
                _ = ended => {}
                () = follow(client, of, path.into(), &look, &queued, &hub) => {}
            }
        });
        self.followed.insert((client, of), end);
    }

    /// Everybody who looks at the same file does that one after the other, also when the first one never comes back.
    pub(super) fn look_at(&mut self, item: ItemId) -> Arc<Mutex<()>> {
        self.looking.retain(|_, one| one.strong_count() > 0);
        let one = self.looking.get(&item).and_then(Weak::upgrade);
        let one = one.unwrap_or_default();
        self.looking.insert(item, Arc::downgrade(&one));
        one
    }

    pub fn unfollow(&mut self, client: Client, of: Follow) {
        self.followed.remove(&(client, of));
    }

    pub fn gone(&mut self, client: Client) {
        self.followed.retain(|(other, _), _| *other != client);
    }
}

async fn follow(
    client: Client,
    of: Follow,
    path: PathBuf,
    look: &Arc<Mutex<()>>,
    queued: &AtomicUsize,
    hub: &Sender,
) {
    let mut file = Followed::new(of, path);
    loop {
        let one = look.clone().lock_owned().await;
        let looked = spawn_blocking(move || {
            let _one = one;
            let news = file.look();
            (file, news)
        });
        let Ok((back, news)) = looked.await else {
            return;
        };
        file = back;
        if let Some(news) = news
            && hub.send(Input::Printed(client, news).into()).await.is_err()
        {
            return;
        }
        // Also as long as this client has not read what it already has.
        loop {
            tokio::time::sleep(GAP).await;
            if queued.load(Relaxed) < PART {
                break;
            }
        }
        file.changed().await;
    }
}

struct Followed {
    of: Follow,
    path: PathBuf,
    watch: Option<Watch>,
    /// What was sent last.
    last: Option<Tail>,
    gone: bool,
}

impl Followed {
    fn new(of: Follow, path: PathBuf) -> Self {
        Self {
            of,
            path,
            watch: Watch::new().ok(),
            last: None,
            gone: false,
        }
    }

    /// What is new since the last time.
    fn look(&mut self) -> Option<Printed> {
        // First, so that nothing is missed that is written after the look.
        if let Some(watch) = &mut self.watch {
            watch.set(&self.path);
        }
        let from = self.last.as_ref().map(|last| last.before);
        let now = if self.of.whole {
            tail(&self.path, PART / 4 * 3, from)
        } else {
            tail(&self.path, LINE, None).map(|tail| Tail {
                before: 0,
                text: last_line(&tail.text),
            })
        };
        let was_gone = std::mem::replace(&mut self.gone, now.is_none());
        let now = now.or_else(|| self.last.clone()).unwrap_or_default();
        if self.last.as_ref() == Some(&now) && self.gone == was_gone {
            return None;
        }
        let same = |last: &Tail| {
            let both = last.text.bytes().zip(now.text.bytes());
            let same = both.take_while(|(old, new)| old == new).count();
            now.text.floor_char_boundary(same)
        };
        let last = self.last.as_ref().filter(|last| last.before == now.before);
        let keep = last.map_or(0, same);
        let news = Printed {
            of: self.of,
            before: now.before,
            keep: keep as u64,
            text: now.text[keep..].into(),
            gone: self.gone,
        };
        self.last = Some(now);
        Some(news)
    }

    /// Waits until it is worth another look.
    async fn changed(&self) {
        let blind = tokio::time::sleep(BLIND);
        match &self.watch {
            Some(watch) if watch.on.is_some() && watch.sees_all => watch.news().await,
            Some(watch) if watch.on.is_some() => tokio::select! {
                () = watch.news() => {}
                () = blind => {}
            },
            _ => blind.await,
        }
    }
}

struct Watch {
    events: AsyncFd<OwnedFd>,
    /// The file, or its folder as long as there is no file.
    on: Option<i32>,
    /// Whether everybody who changes the file does that on this machine.
    sees_all: bool,
}

impl Watch {
    fn new() -> io::Result<Self> {
        use inotify::CreateFlags;
        let events = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        Ok(Self {
            events: AsyncFd::new(events)?,
            on: None,
            sees_all: false,
        })
    }

    /// Another file can have taken its place.
    fn set(&mut self, path: &Path) {
        use inotify::WatchFlags as On;
        let events = self.events.get_ref();
        let file = On::MODIFY | On::ATTRIB | On::MOVE_SELF | On::DELETE_SELF | On::DONT_FOLLOW;
        let file = || inotify::add_watch(events, path, file).ok();
        let folder = || {
            let folder = path.parent()?;
            inotify::add_watch(events, folder, On::CREATE | On::MOVED_TO | On::ONLYDIR).ok()
        };
        // It can come between the two.
        let on = file().or_else(|| {
            let folder = folder();
            file().or(folder)
        });
        if let Some(old) = self.on.filter(|old| Some(*old) != on) {
            let _ = inotify::remove_watch(events, old);
        }
        self.on = on;
        let place = [Some(path), path.parent()].into_iter().flatten();
        let place = place.filter_map(|path| fs::statfs(path).ok()).next();
        self.sees_all = place.is_some_and(|found| sees_all(found.f_type as u32));
    }

    async fn news(&self) {
        let Ok(mut ready) = self.events.readable().await else {
            return std::future::pending().await;
        };
        let mut events = [0; 4096];
        while rustix::io::read(self.events.get_ref(), &mut events).is_ok_and(|n| n > 0) {}
        ready.clear_ready();
    }
}

/// Of these file systems another machine can hold the files, and says nothing: NFS, SMB, CIFS, SMB 2, FUSE, 9P, Ceph, AFS.
pub(super) fn sees_all(kind: u32) -> bool {
    !matches!(
        kind,
        0x6969
            | 0x517B
            | 0xFF53_4D42
            | 0xFE53_4D42
            | 0x6573_5546
            | 0x0102_1997
            | 0x00C3_6400
            | 0x5346_414F
    )
}
