use serde::{Deserialize, Serialize};
use std::fmt;

/// 16-bit little-endian samples of one channel, this many a second. Every program that writes down speech takes that.
pub const SAMPLE_RATE: u32 = 16_000;

/// A program of the person that writes down what they say.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Scribe {
    Voxtype,
    Superwhisper,
    /// `Dictation::command`
    Command,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
pub struct Dictation {
    /// `None` until the person chose. The first one that is installed writes then.
    pub scribe: Option<Scribe>,
    /// For `sh`. `$AUDIO` is the path of a WAV file, and what it prints is the text. It stays here while another one
    /// writes. It can hold a key, so `Debug` leaves it out and a phone never gets it.
    pub command: String,
}

impl fmt::Debug for Dictation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dictation")
            .field("scribe", &self.scribe)
            .finish_non_exhaustive()
    }
}
