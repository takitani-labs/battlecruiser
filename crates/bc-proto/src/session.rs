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
}
