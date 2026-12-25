use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::fmt;

/// What a person writes to an agent. It is worth sending unless `is_blank`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Prompt {
    pub text: String,
    /// In the order in which the agent gets them, all before the text. None is there twice.
    pub pictures: Vec<Picture>,
}

impl Prompt {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.pictures.is_empty()
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty() && self.pictures.is_empty()
    }
}

impl<T: Into<String>> From<T> for Prompt {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            pictures: vec![],
        }
    }
}

/// What was not sent yet.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Draft {
    #[serde(flatten)]
    pub prompt: Prompt,
    /// For a thread that is not started: whether it gets a worktree, once the person has seen that. It goes with the
    /// prompt, so an empty one has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<bool>,
}

impl<T: Into<Prompt>> From<T> for Draft {
    fn from(prompt: T) -> Self {
        Self {
            prompt: prompt.into(),
            worktree: None,
        }
    }
}

/// A picture that the daemon keeps.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Picture {
    pub id: PictureId,
    /// In pixels, as it is looked at.
    pub width: u32,
    pub height: u32,
    /// The size of its file.
    pub bytes: u64,
}

/// The SHA-256 of its file, written as 64 lowercase hexadecimal digits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PictureId(pub [u8; 32]);

impl fmt::Display for PictureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl fmt::Debug for PictureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PictureId({self})")
    }
}

impl Serialize for PictureId {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PictureId {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        let mut id = [0; 32];
        let digits =
            text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if digits {
            for (byte, at) in id.iter_mut().zip((0..64).step_by(2)) {
                *byte = u8::from_str_radix(&text[at..at + 2], 16).map_err(D::Error::custom)?;
            }
            return Ok(Self(id));
        }
        Err(D::Error::custom("not the id of a picture"))
    }
}
