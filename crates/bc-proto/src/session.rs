use crate::Millis;
use serde::{Deserialize, Serialize};

/// A conversation that an agent has on disk and no thread has. `Call::Continue` makes a thread of it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Session {
    /// The agent's name for it.
    pub id: String,
    /// Empty if nothing in it can be one.
    pub title: String,
    /// Where the agent worked.
    pub folder: String,
    /// When it was last written to.
    pub last: Millis,
    /// Somebody wrote in it, and not only a program.
    pub person: bool,
    /// An agent has it open now. A thread goes on from a copy all the same.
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
