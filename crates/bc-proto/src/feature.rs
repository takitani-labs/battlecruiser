use serde::{Deserialize, Serialize};

/// A built-in part of the app that the person can turn off. A new one raises `PROTO`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    /// The list of all pictures of a thread. Without it they still show in the conversation and open large.
    Pictures,
    /// The threads on a phone.
    Phone,
}

impl Feature {
    /// In the order of the settings.
    pub const ALL: &[Self] = &[Self::Pictures, Self::Phone];
}
