use super::held::Held;
use super::{PART, Tail, last_line, open, tail};
use crate::core::{Client, Input};
use crate::hub::Sender;
use crate::system::Watch;
use bc_proto::{Follow, ItemId, Printed};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;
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
    pub(super) hub: Sender,
    pub(super) rt: Handle,
    /// Dropping one ends it.
    followed: HashMap<(Client, Follow), oneshot::Sender<()>>,
    looking: HashMap<ItemId, Weak<Mutex<()>>>,
    pub(super) held: HashMap<ItemId, Arc<Held>>,
    pub(super) keeping: Arc<Semaphore>,
}

impl Outputs {
    pub fn new(hub: Sender, rt: Handle) -> Self {
        Self {
            hub,
            rt,
            followed: HashMap::new(),
            looking: HashMap::new(),
            held: HashMap::new(),
            keeping: Arc::new(Semaphore::new(16)),
        }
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

pub(super) struct Followed {
    of: Follow,
    path: PathBuf,
    pub(super) watch: Option<Watch>,
    /// What was sent last.
    last: Option<Tail>,
    gone: bool,
}

impl Followed {
    pub(super) fn new(of: Follow, path: PathBuf) -> Self {
        Self {
            of,
            path,
            watch: Watch::new().ok(),
            last: None,
            gone: false,
        }
    }

    /// What is new since the last time.
    pub(super) fn look(&mut self) -> Option<Printed> {
        // First, so that nothing is missed that is written after the look.
        if let Some(watch) = &mut self.watch {
            watch.set(&self.path);
        }
        let from = self.last.as_ref().map(|last| last.before);
        let file = open(&self.path);
        let now = file.and_then(|file| match self.of.whole {
            true => tail(&file, PART / 4 * 3, from),
            false => tail(&file, LINE, None).map(|tail| Tail {
                text: last_line(&tail.text),
                ..Tail::default()
            }),
        });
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
    pub(super) async fn changed(&self) {
        let blind = tokio::time::sleep(BLIND);
        match &self.watch {
            Some(watch) if watch.is_on() && watch.sees_all => watch.news().await,
            Some(watch) if watch.is_on() => tokio::select! {
                () = watch.news() => {}
                () = blind => {}
            },
            _ => blind.await,
        }
    }
}
