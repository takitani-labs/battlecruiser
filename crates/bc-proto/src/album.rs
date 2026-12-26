use crate::*;
use serde::{Deserialize, Serialize};

/// A picture as it stands in a thread. What the daemon keeps of the same picture is there once, however often it is
/// looked at.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Look {
    /// `Call::Picture` reads it. Its size comes from the start of the file and can be wrong, or 0 when that does not say
    /// it. Or else why the daemon keeps nothing, in a sentence.
    pub kept: Result<Picture, String>,
    /// The file that the agent looked at, if it named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// How large that file was, when the agent says that it made the picture smaller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Original>,
}

/// As the agent says it. 0 is what it does not say.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Original {
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

impl From<Picture> for Look {
    fn from(picture: Picture) -> Self {
        Self {
            kept: Ok(picture),
            file: None,
            original: None,
        }
    }
}

/// The pictures of one item: a message, or a call of the thread's agent or of a subagent, however deep. The list of a
/// thread is always whole.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Album {
    pub item: ItemId,
    /// The subagent that made the call.
    pub subagent: Option<ItemId>,
    pub at: Millis,
    /// `Tool::label` of the call. `None`: the person sent them.
    pub call: Option<String>,
    /// `Tool::name` of the call, for whoever looks for one: a label can say only what the call is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The newest turn when they came.
    pub turn: Option<Heading>,
    /// Never empty, and in the order of `Prompt::pictures` or of the parts that have one.
    pub looks: Vec<Look>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Heading {
    pub id: TurnId,
    pub at: Millis,
    /// The first line of the message that began the turn, which can have no words. `None`: the agent began it by itself.
    pub title: Option<String>,
}

/// The entries of a thread's list that became different, whole.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Albums {
    pub thread: ThreadId,
    pub changed: Vec<Album>,
    pub removed: Vec<ItemId>,
}

impl Albums {
    /// `all` is the list of the thread.
    pub fn apply(self, all: &mut Vec<Album>) {
        if !self.removed.is_empty() {
            all.retain(|album| !self.removed.contains(&album.item));
        }
        for album in self.changed {
            transcript::put(all, album, |album| album.item);
        }
    }
}
