use crate::*;
use serde::{Deserialize, Serialize};

/// What a client follows of a call that runs: the end of all that its program prints, as much as a part can hold, or
/// only the last line of that.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Follow {
    pub item: ItemId,
    pub whole: bool,
}

/// What it printed by now. The first one after a `Call::Follow` has all of it. While a program prints without a pause
/// there are a few in a second, and each has what was printed since the one before.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Printed {
    pub of: Follow,
    /// How many bytes it printed before this text begins.
    pub before: u64,
    /// The text begins with so many bytes of what this client has of it, and goes on with `text`.
    pub keep: u64,
    pub text: String,
}

impl Item {
    /// The part that its program still writes, for `Call::Follow`. The daemon keeps nothing of it before the end.
    pub fn prints(&self) -> Option<(u32, &Part)> {
        let running = self.status == Status::Running;
        self.in_file().filter(|_| running)
    }

    /// The output that is in a file, whether something of it is kept or not.
    pub fn in_file(&self) -> Option<(u32, &Part)> {
        let mut parts = (0..).zip(&self.parts);
        parts.find(|(_, part)| part.format == Format::Output && part.file.is_some())
    }
}
