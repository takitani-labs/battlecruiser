//! What the daemon and its clients say to each other: one JSON object per line over a Unix socket.
//!
//! Enums keep serde's default tagging. A client speaks first, with `Hello` or `Stop`.

mod album;
mod call;
mod dictation;
mod feature;
pub mod home;
mod link;
pub mod machines;
mod model;
mod output;
mod phone;
mod prompt;
mod release;
mod session;
mod skill;
mod subagent;
pub mod terminal;
mod transcript;
mod translation;
mod worktree;

pub use album::*;
pub use call::*;
pub use dictation::*;
pub use feature::*;
pub use link::*;
pub use model::*;
pub use output::*;
pub use phone::*;
pub use prompt::*;
pub use release::*;
pub use session::*;
pub use skill::*;
pub use subagent::*;
pub use transcript::*;
pub use translation::*;
pub use worktree::*;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Raise it with any change that an older client or daemon would misread.
pub const PROTO: u32 = 55;

/// The longest line the daemon reads from a client. It holds the largest picture with room to spare.
pub const MAX_CALL_BYTES: usize = 32 * 1024 * 1024;

/// A window that does not read this much stands still, and the daemon ends the connection with the next message. One
/// picture must not fill it, and whoever wants several asks for no more at once than fit.
pub const MAX_QUEUED: usize = 2 * MAX_CALL_BYTES;

/// The largest picture that the daemon keeps.
pub const MAX_PICTURE_BYTES: usize = 20 * 1000 * 1000;

/// What one message may hold. `MAX_PICTURES` is also what the daemon keeps of the result of one call.
pub const MAX_PICTURES: usize = 20;
pub const MAX_PICTURES_BYTES: u64 = 100 * 1000 * 1000;

/// `Hello`, `Stop` and `HandOver` are what two different versions say to each other, so they never change shape. `build` comes from
/// `home::build_of`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ClientMsg {
    /// Answered with `Welcome`, or with `Refused` when `proto` differs.
    Hello { proto: u32, build: String },
    /// Instead of `Hello`. Answered with `Stopping`, or with `Refused` when `if_idle` and something runs.
    Stop { if_idle: bool },
    /// Instead of `Hello`. Answered with `Stopping`. The daemon makes way for `program`, a newer one, which goes on with
    /// the agents and the shells. If it can't, the old one is there again. `Refused` when `program` is no absolute path,
    /// which is how somebody finds out whether this daemon knows the message: an older one hangs up.
    HandOver { program: String },
    /// Only after `Welcome`. `id` comes back in the `Reply`.
    Call { id: u64, call: Call },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteCheck {
    Running(BTreeSet<String>),
    /// The last reporting socket closed. The command's exit status is unknown.
    Last(String),
}

/// `Welcome`, `Refused` and `Stopping` never change shape either.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ServerMsg {
    Welcome {
        proto: u32,
        build: String,
    },
    /// `running` counts the threads that a stop would interrupt.
    Refused {
        proto: u32,
        build: String,
        running: u32,
    },
    /// The connection closes when the daemon is gone.
    Stopping,

    Reply {
        id: u64,
        result: Result<Reply, CallError>,
    },
    /// Microphone loudness for the window's Listen call. Zero means silence.
    SoundLevel {
        listen: u64,
        level: u8,
    },

    // After `Call::Watch`, whole rows that replace the one with the same id.
    Account(Account),
    Search(bool),
    /// `Shell::in_worktrees`
    InWorktrees(bool),
    /// `Shell::skills`. Windows only.
    Skills(Vec<SkillSetup>),
    QuickRepliesChanged,
    /// The whole set of disabled features relevant to the client.
    Off(BTreeSet<Feature>),
    /// Whether dictation and send auto-translate. Windows only.
    TranslationFlags(TranslationFlags),
    /// Published versions, newest first. Windows only.
    Releases(Vec<Release>),
    /// `Shell::interrupted`. Windows only.
    Interrupted(BTreeSet<ThreadId>),
    Project(Project),
    ProjectGone(ProjectId),
    Thread(Thread),
    /// Another client changed the draft of this place.
    Draft {
        place: Place,
        prompt: Draft,
    },
    /// Whether a program is in front in the shell of this thread. A new client hears of each where one is.
    Program {
        thread: ThreadId,
        runs: bool,
    },
    /// All known destinations on Watch, then just the threads that changed. Windows only.
    RemoteChecks(BTreeMap<ThreadId, RemoteCheck>),

    // After `Call::Open`, for that thread.
    Change(Change),
    Append(Append),
    Subagents(Subagents),

    /// After `Call::Follow`.
    Printed(Printed),

    Albums(Albums),
    Unsent(Unsent),

    /// Saved inbox link added or updated.
    Link(SavedLink),
    /// Saved inbox link permanently removed.
    LinkGone(LinkId),
    /// Updated count of unarchived links in the inbox.
    LinksInbox(u64),
    /// Updated status of bookmark synchronization. Windows only.
    LinkSync(LinkSyncStatus),
}

/// One line of the socket, newline included.
pub fn encode(msg: &impl Serialize) -> Vec<u8> {
    let mut line = match serde_json::to_vec(msg) {
        Ok(line) => line,
        Err(error) => unreachable!("messages are plain data: {error}"),
    };
    line.push(b'\n');
    line
}

#[cfg(test)]
mod tests;
