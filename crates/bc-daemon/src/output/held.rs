//! The files that running calls write, open and not read. An agent can delete one as soon as the program is over, and what
//! is in there is still found by who has it open.

use super::{Outputs, PART, open, tail};
use crate::core::Input;
use crate::handover::Fd;
use bc_proto::ItemId;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{OnceCell, Semaphore};
use tokio::task::spawn_blocking;

/// More than any agent waits for at once. The daemon can have only so many files open.
pub(super) const MOST: usize = 64;

pub(super) struct Held {
    path: String,
    file: OnceCell<Option<File>>,
}

/// One of them, for the next daemon.
#[derive(Serialize, Deserialize)]
pub struct Left {
    pub item: ItemId,
    pub path: String,
    pub file: Fd,
}

impl Held {
    async fn file(&self, few: &Arc<Semaphore>) -> Option<&File> {
        let open = async {
            let one = few.clone().acquire_owned().await;
            let path = self.path.clone();
            let file = spawn_blocking(move || {
                let _one = one;
                open(Path::new(&path))
            });
            file.await.unwrap_or_default()
        };
        self.file.get_or_init(|| open).await.as_ref()
    }
}

impl Outputs {
    pub fn hold(&mut self, item: ItemId, path: String) {
        if self.held.get(&item).is_some_and(|held| held.path == path) {
            return;
        }
        self.held.remove(&item);
        if self.held.len() >= MOST {
            return;
        }
        let file = OnceCell::new();
        let held = Arc::new(Held { path, file });
        self.held.insert(item, held.clone());
        let few = self.keeping.clone();
        self.rt
            .spawn(async move { held.file(&few).await.is_some() });
    }

    pub fn let_go(&mut self, item: ItemId) {
        self.held.remove(&item);
    }

    /// What the program of a call left, now that it is over.
    pub fn keep(&self, item: ItemId, path: String) {
        let (hub, few) = (self.hub.clone(), self.keeping.clone());
        let held = self.held.get(&item).filter(|held| held.path == path);
        let held = held.cloned();
        self.rt.spawn(async move {
            let held = match &held {
                Some(held) => held.file(&few).await.map(File::try_clone),
                None => None,
            };
            let one = few.acquire_owned().await;
            let found = spawn_blocking(move || {
                let _one = one;
                if let Some(file) = open(Path::new(&path)) {
                    return tail(&file, PART, None);
                }
                let mut tail = tail(&held?.ok()?, PART, None)?;
                tail.gone = true;
                Some(tail)
            });
            let found = found.await.unwrap_or_default();
            let _ = hub.send(Input::Read(item, found).into()).await;
        });
    }

    pub fn left(&mut self) -> Vec<Left> {
        let all = self.held.drain().filter_map(|(item, held)| {
            let file = held.file.get()?.as_ref()?.try_clone().ok()?;
            let (path, file) = (held.path.clone(), Fd::leave(file));
            Some(Left { item, path, file })
        });
        all.collect()
    }

    pub fn take(&mut self, left: Left) {
        let file = OnceCell::from(Some(File::from(left.file.take())));
        let path = left.path;
        self.held.insert(left.item, Arc::new(Held { path, file }));
    }
}
