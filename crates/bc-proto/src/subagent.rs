use crate::*;
use serde::{Deserialize, Serialize};

/// One subagent of a thread, however deep. The list of a thread is always whole.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Subagent {
    /// The item of the call that started it. When a later process of the agent continues it, that is a second entry,
    /// whose call is the message: the agent's own id of a subagent is not stored.
    pub id: ItemId,
    /// The subagent that started it. `None`: the thread's own agent did.
    pub parent: Option<ItemId>,
    /// Such as "check the links".
    pub title: String,
    /// Such as "Explore".
    pub sort: String,
    pub status: Status,
    pub at: Millis,
    pub ended: Option<Millis>,
    /// How many it has made so far, without those of the subagents it started.
    pub calls: u32,
    /// What it does now, or did last: a call, or the first words of a text.
    pub line: String,
}

/// The entries of a thread's list that became different, whole.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Subagents {
    pub thread: ThreadId,
    pub changed: Vec<Subagent>,
    pub removed: Vec<ItemId>,
}

impl Subagent {
    /// `Call::Open`, `Older` and `Close` take it, and `Change` and `Append` name it. It can only be read.
    ///
    /// Its transcript is one turn with the id of the call: what it was asked as a `User` item, everything it did, and
    /// its report as the last `Text`. Its newest page has the turn, and its oldest one has what it was asked.
    pub fn thread(&self) -> ThreadId {
        ThreadId(self.id.0)
    }
}

impl Subagents {
    /// `all` is the list of the thread.
    pub fn apply(self, all: &mut Vec<Subagent>) {
        if !self.removed.is_empty() {
            all.retain(|s| !self.removed.contains(&s.id));
        }
        for entry in self.changed {
            put(all, entry, |s| s.id);
        }
    }
}

impl Transcript {
    pub fn apply_subagents(&mut self, news: Subagents) {
        news.apply(&mut self.subagents);
    }
}

impl Subagent {
    /// `all` is the list of a thread.
    pub fn find(all: &[Subagent], id: ItemId) -> Option<&Subagent> {
        let at = all.binary_search_by_key(&id, |s| s.id).ok()?;
        all.get(at)
    }
}
