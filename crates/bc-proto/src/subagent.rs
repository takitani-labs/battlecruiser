use crate::*;
use serde::{Deserialize, Serialize};

/// One subagent of a thread, however deep, or something else that an agent of the thread left running. The list of a
/// thread is always whole.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Subagent {
    /// The item of the call that started it. When a later process of the agent continues it, that is a second entry,
    /// whose call is the message: the agent's own id of a subagent is not stored.
    pub id: ItemId,
    /// `None`: it is a subagent.
    pub work: Option<Work>,
    /// The subagent that started it. `None`: the thread's own agent did.
    pub parent: Option<ItemId>,
    /// The one that its thread had when it started, which can have another agent now. One that a command started has its
    /// own, if that is an account here.
    #[serde(default)]
    pub account: Option<AccountId>,
    /// Only of one that a command started: the agent that it is, as `Account::engine`.
    #[serde(default)]
    pub engine: Option<String>,
    /// When this subagent is another Battlecruiser thread (`Thread::opened_by`), its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<ThreadId>,
    /// Such as "check the links".
    pub title: String,
    /// Such as "Explore · Haiku 5.5", or `Sort::name`.
    pub sort: String,
    pub status: Status,
    pub at: Millis,
    pub ended: Option<Millis>,
    /// How many it has made so far, without those of the subagents it started.
    pub calls: u32,
    /// What it does now, or did last: a call, or the first words of a text. Of other work the last line that it printed,
    /// once it is over. Before that `Call::Follow` has it.
    pub line: String,
}

/// What runs on while its agent does something else, and is no agent.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Work {
    pub sort: Sort,
    /// Its first line, as typed.
    pub command: String,
    /// What came of it, such as "exit 1".
    pub note: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Command,
    /// A command that wakes the agent when it prints something.
    Monitor,
    /// In the agent's own word.
    Other(String),
}

impl Sort {
    pub fn name(&self) -> &str {
        match self {
            Self::Command => "Command",
            Self::Monitor => "Monitor",
            Self::Other(name) => name,
        }
    }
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
    ///
    /// The transcript of a `Work` is only its call, without a turn.
    pub fn thread(&self) -> ThreadId {
        self.opened.unwrap_or(ThreadId(self.id.0))
    }

    /// `all` is the list of a thread.
    pub fn find(all: &[Subagent], id: ItemId) -> Option<&Subagent> {
        let at = all.binary_search_by_key(&id, |s| s.id).ok()?;
        all.get(at)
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
