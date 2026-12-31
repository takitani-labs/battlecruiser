use crate::Millis;
use serde::{Deserialize, Serialize};

/// What the chosen accounts have on disk, including partial results.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Sessions {
    pub sessions: Vec<Session>,
    /// The agent's title and why some of its sessions could not be read.
    pub failed: Vec<(String, String)>,
    /// Accounts present but not in use whose engine can list sessions.
    pub unused: usize,
    /// Other orchestrators found on this machine, with the sessions they know about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
}

/// Another orchestrator on this machine whose sessions can be chosen and continued.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Source {
    /// Stable short identifier, such as `herdr` or `t3`.
    pub id: String,
    /// Display name shown on the tab, such as `Herdr` or `T3 Code`.
    pub name: String,
    /// Workspaces or projects in the orchestrator's order, each with its sessions.
    pub groups: Vec<SourceGroup>,
    /// Sessions already imported into Battlecruiser and omitted from `groups`.
    #[serde(default)]
    pub imported: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SourceGroup {
    /// Display name of the workspace or project.
    pub name: String,
    /// Path of the workspace or project, using `/`.
    pub folder: String,
    pub sessions: Vec<SourceSession>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SourceSession {
    /// The session details, ready for `Call::Continue` when `blocked` is `None`.
    pub session: Session,
    /// Secondary context from the orchestrator, such as Herdr's terminal title or T3's branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Live status reported by the orchestrator, such as `working`, `done` or `blocked`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// True when the session id was matched conservatively by folder and title rather than recorded explicitly.
    #[serde(default)]
    pub suggested: bool,
}

/// A conversation that an agent has on disk and no thread has. `Call::Continue` makes a thread of it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Session {
    /// Together with the id, names the session in `Call::Continue`.
    pub engine: String,
    /// The title of the agent.
    pub agent: String,
    /// Whether the thread goes on in a copy.
    pub copies: bool,
    /// The agent's name for it.
    pub id: String,
    /// Empty if nothing in it can be one.
    pub title: String,
    /// Where the agent worked, or where that folder was found when it moved.
    pub folder: String,
    /// Where the session originally ran, when that folder is gone and it was found in `folder`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<String>,
    /// When it was last written to.
    pub last: Millis,
    /// Somebody wrote in it, and not only a program.
    pub person: bool,
    /// An agent is known to have it open now.
    pub running: bool,
    /// Why it cannot be continued.
    pub blocked: Option<Blocked>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    /// Its folder is not there any more.
    NoFolder,
    /// None of the accounts can open it.
    NoAccount,
    /// The orchestrator has no session id for it, or its session is not on disk for chosen accounts.
    NoSession,
}
