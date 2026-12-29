use crate::Changed;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The git worktree that a thread got when it started.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Worktree {
    /// The one that is checked out there, as of the last turn. `None` for a commit without one. What is checked out is
    /// also what the next message brings back.
    pub branch: Option<String>,
    /// The branch it began at, if one was checked out then.
    pub base: Option<String>,
    /// Where the thread works. Deeper than the worktree itself when the project is a folder inside its repository.
    pub folder: String,
    /// By `Call::RemoveWorktree`. The next message brings it back.
    pub removed: bool,
}

/// A folder that has a commit of a repository checked out: one of its worktrees, or the repository itself.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    pub folder: String,
    /// `None` for a commit without one.
    pub branch: Option<String>,
    /// Git still has it on its list, but somebody deleted the folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

/// Every file that changed, sorted by path.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Changes {
    pub files: Vec<ChangedFile>,
    /// Whether all of it is in commits.
    pub committed: bool,
    /// Of all files together, as far as their lines were counted.
    pub lines: Changed,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ChangedFile {
    /// From the root of the repository.
    pub path: FilePath,
    /// Where it was, if it moved.
    pub from: Option<FilePath>,
    pub kind: ChangeKind,
    /// `None` for a binary file, for a repository, and for new files when there is too much in them to count it all.
    pub lines: Option<Changed>,
    /// Not text, or so large that nobody looks into it. Its diff is empty.
    pub binary: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Changed,
    Deleted,
    /// Also when it changed on the way.
    Moved,
    /// Only whether it can be executed.
    Mode,
    /// Another repository inside this one.
    Submodule,
    /// Two sides changed it and nobody has decided yet.
    Conflict,
}

/// A path can be any bytes. It is a string when it is UTF-8, else the bytes themselves.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(untagged)]
pub enum FilePath {
    Text(String),
    Bytes(Vec<u8>),
}

impl FilePath {
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Text(path) => path.as_bytes(),
            Self::Bytes(path) => path,
        }
    }
}

impl From<&[u8]> for FilePath {
    fn from(path: &[u8]) -> Self {
        match str::from_utf8(path) {
            Ok(text) => Self::Text(text.into()),
            Err(_) => Self::Bytes(path.into()),
        }
    }
}

impl fmt::Display for FilePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(self.as_bytes()))
    }
}

#[test]
fn a_path_survives_the_wire_whatever_its_bytes_are() {
    for (path, wire) in [
        (&b"src/a \"b\"\n.rs"[..], r#""src/a \"b\"\n.rs""#),
        ("maçã".as_bytes(), r#""maçã""#),
        (b"", r#""""#),
        (b"caf\xe9", "[99,97,102,233]"),
    ] {
        let path = FilePath::from(path);
        assert_eq!(serde_json::to_string(&path).unwrap(), wire);
        assert_eq!(serde_json::from_str::<FilePath>(wire).unwrap(), path);
    }
    assert_eq!(FilePath::from(&b"caf\xe9"[..]).to_string(), "caf\u{fffd}");
}

/// A daemon that took it for no would let the agent loose in the project itself.
#[test]
fn a_start_has_to_say_whether_it_wants_a_worktree() {
    let start = r#"{"start":{"request":"00000000-0000-0000-0000-000000000001","project":1,
        "config":{"account":1,"model":null,"effort":null},"was":{"text":"","pictures":[]},
        "prompt":{"text":"x","pictures":[]}}}"#;
    let error = serde_json::from_str::<crate::Call>(start).unwrap_err();
    assert!(
        error.to_string().contains("missing field `worktree`"),
        "{error}"
    );
}
