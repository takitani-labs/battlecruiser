use crate::{ItemId, Millis, RequestId, ThreadId};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::fmt;
use std::ops::Range;

/// What a person writes to an agent. It is worth sending unless `is_blank`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Prompt {
    /// Where the person put a picture into it, it has the `tag` of that.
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

    pub fn contains(&self, earlier: &Prompt) -> bool {
        if !earlier
            .pictures
            .iter()
            .all(|old| self.pictures.iter().any(|p| p.id == old.id))
        {
            return false;
        }
        let needle = earlier.text.trim();
        if needle.is_empty() {
            return true;
        }
        if needle.len() > self.text.len() {
            return false;
        }
        let needle = needle.as_bytes();
        let advance = |prefix: &[usize], mut matched: usize, byte| {
            while matched > 0 && needle[matched] != byte {
                matched = prefix[matched - 1];
            }
            matched + usize::from(needle[matched] == byte)
        };
        let mut prefix = vec![0; needle.len()];
        for i in 1..needle.len() {
            prefix[i] = advance(&prefix, prefix[i - 1], needle[i]);
        }
        let mut matched = 0;
        for (i, byte) in self.text.bytes().enumerate() {
            matched = advance(&prefix, matched, byte);
            if matched != needle.len() {
                continue;
            }
            let end = i + 1;
            if !self.text[..end - matched].ends_with(char::is_alphanumeric)
                && !self.text[end..].starts_with(char::is_alphanumeric)
            {
                return true;
            }
            matched = prefix[matched - 1];
        }
        false
    }

    /// The person's words and the titles of tabs and links, without picture tags.
    pub fn words(&self) -> String {
        let mut marks: Vec<(Range<usize>, &str)> = tab_marks(&self.text)
            .map(|(range, _, title)| (range, title))
            .chain(link_marks(&self.text).map(|(range, _, title)| (range, title)))
            .collect();
        marks.sort_by_key(|(range, _)| range.start);
        let mut words = String::new();
        let mut at = 0;
        for (range, title) in marks {
            if range.start < at {
                continue;
            }
            words.push_str(&self.text[at..range.start]);
            words.push_str(title);
            at = range.end;
        }
        words.push_str(&self.text[at..]);
        retag(&words, &vec![None; self.pictures.len()])
    }
}

const TAB: &str = "[Tab #";
const LINK: &str = "[Link #";

/// A host without credentials or port. Some of Chrome's addresses have none.
pub fn host(address: &str) -> Option<&str> {
    let authority = address.split_once("://")?.1.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = if host.starts_with('[') {
        &host[..=host.find(']')?]
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then_some(host)
}

/// The heading of the copy on disk.
pub fn tab_title(title: &str, address: &str) -> String {
    let line = |s: &str| {
        s.split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let title = line(title);
    if title.is_empty() {
        line(host(address).unwrap_or(address))
    } else {
        title
    }
}

/// A mark stands for the same copy wherever it is pasted.
pub fn tab_mark(number: u64, title: &str, address: &str, selection: bool) -> String {
    let title = tab_title(title, address)
        .replace('[', "(")
        .replace(']', ")");
    let mut chars = title.chars();
    let mut short: String = chars.by_ref().take(40).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    let part = if selection { " (selection)" } else { "" };
    format!("{TAB}{number} {short}{part}]")
}

/// The byte range, number and displayed title of each mark.
pub fn tab_marks(text: &str) -> impl Iterator<Item = (Range<usize>, u64, &str)> {
    named_marks(text, TAB)
}

/// A mark for a saved link in the inbox.
pub fn link_mark(number: u64, title: &str, address: &str) -> String {
    let title = tab_title(title, address)
        .replace('[', "(")
        .replace(']', ")");
    let mut chars = title.chars();
    let mut short: String = chars.by_ref().take(40).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    format!("{LINK}{number} {short}]")
}

/// The byte range, number and displayed title of each `[Link #N ...]` mark.
pub fn link_marks(text: &str) -> impl Iterator<Item = (Range<usize>, u64, &str)> {
    named_marks(text, LINK)
}

fn named_marks<'a>(
    text: &'a str,
    prefix: &'static str,
) -> impl Iterator<Item = (Range<usize>, u64, &'a str)> {
    text.match_indices(prefix).filter_map(move |(start, _)| {
        let rest = &text[start + prefix.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let number = rest[..digits].parse().ok()?;
        let rest = rest[digits..].strip_prefix(' ')?;
        let end = rest.find(['[', ']', '\n', '\r'])?;
        (end > 0 && rest.as_bytes()[end] == b']').then_some((
            start..text.len() - rest.len() + end + 1,
            number,
            &rest[..end],
        ))
    })
}

const TAG: &str = "[Image #";

/// What a text calls a picture of its message. The agents know it from their own programs.
pub fn tag(picture: usize) -> String {
    format!("{TAG}{}]", picture + 1)
}

/// Every tag in a text with its picture, which the message may not have.
pub fn tags(text: &str) -> impl Iterator<Item = (Range<usize>, usize)> + '_ {
    text.match_indices(TAG).filter_map(|(start, _)| {
        let number = start + TAG.len();
        let digits = text[number..].bytes().take_while(u8::is_ascii_digit);
        let end = number + digits.count();
        let picture = text[number..end].parse::<usize>().ok()?.checked_sub(1)?;
        text[end..]
            .starts_with(']')
            .then_some((start..end + 1, picture))
    })
}

/// The text after its pictures got these places in the message. The tag of a picture without one goes with it.
pub fn retag(text: &str, places: &[Option<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, picture) in tags(text) {
        let Some(place) = places.get(picture) else {
            continue;
        };
        out.push_str(&text[at..range.start]);
        at = range.end;
        if let Some(place) = place {
            out.push_str(&tag(*place));
        } else if text[at..].starts_with(' ')
            && (range.start == 0 || text[..range.start].ends_with(char::is_whitespace))
        {
            at += 1;
        }
    }
    out.push_str(&text[at..]);
    out
}

impl<T: Into<String>> From<T> for Prompt {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            pictures: vec![],
        }
    }
}

/// An item of the conversation or a prompt that left the composer unsent.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PromptEntry {
    pub id: ItemId,
    pub at: Millis,
    pub unsent: bool,
    pub prompt: Prompt,
}

/// Messages still waiting for the agent are in `Live::pending`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Prompts {
    /// The first page dates the messages already in Live::pending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<(RequestId, Millis)>,
    pub entries: Vec<PromptEntry>,
    pub more: Option<ItemId>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Unsent {
    pub thread: ThreadId,
    pub added: Option<PromptEntry>,
    pub removed: Vec<ItemId>,
}

/// Messages of the past.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Sent {
    pub prompts: Vec<Prompt>,
    /// What to pass as `after` in `Call::Sent`, if there are more.
    pub more: Option<(u8, i64)>,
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
