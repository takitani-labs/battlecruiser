//! What the daemon and its clients say to each other: one JSON object per line over a Unix socket.
//!
//! Enums keep serde's default tagging. A client speaks first, with `Hello` or `Stop`.

mod call;
pub mod home;
mod model;
mod transcript;

pub use call::*;
pub use model::*;
pub use transcript::*;

use serde::{Deserialize, Serialize};

/// Raise it with any change that an older client or daemon would misread.
pub const PROTO: u32 = 1;

/// The longest line the daemon reads from a client.
pub const MAX_CALL_BYTES: usize = 16 * 1024 * 1024;

/// `Hello` and `Stop` are what two different versions say to each other, so they never change shape. `build` comes from
/// `home::build_of`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ClientMsg {
    /// Answered with `Welcome`, or with `Refused` when `proto` differs.
    Hello { proto: u32, build: String },
    /// Instead of `Hello`. Answered with `Stopping`, or with `Refused` when `if_idle` and something runs.
    Stop { if_idle: bool },
    /// Only after `Welcome`. `id` comes back in the `Reply`.
    Call { id: u64, call: Call },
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

    // After `Call::Watch`, whole rows that replace the one with the same id.
    Account(Account),
    Project(Project),
    ProjectGone(ProjectId),
    Thread(Thread),
    /// Another client changed the draft of this place.
    Draft {
        place: Place,
        text: String,
    },

    // After `Call::Open`, for that thread.
    Change(Change),
    Append(Append),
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
