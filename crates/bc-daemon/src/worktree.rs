//! Threads in git worktrees of their own, and what changed in the folder of a thread. All of it waits for git, so
//! none of it runs on the hub's thread.

mod changes;
mod git;
mod make;
mod name;
mod remove;
#[cfg(test)]
mod tests;
mod trees;

use crate::core::{Input, Token};
use crate::files;
use crate::hub::person;
use bc_proto::{CallError, ErrorCode, FilePath, Reply, RequestId, ThreadId};
pub use git::Git;
pub(crate) use make::known;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// What a worktree has checked out.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Head {
    Branch(String),
    /// Without a branch.
    Commit(String),
}

/// What the daemon remembers about the worktree of a thread.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Worktree {
    /// The folder of the repository itself, which is never a worktree.
    pub repository: String,
    pub path: String,
    /// As it was seen last. Without its folder, this is what comes back.
    #[serde(flatten)]
    pub head: Head,
    /// The commit that it began at, and the branch that was checked out there.
    pub base: String,
    pub base_branch: Option<String>,
    pub removed: bool,
}

impl Worktree {
    pub fn shown(self, folder: String) -> bc_proto::Worktree {
        bc_proto::Worktree {
            branch: match self.head {
                Head::Branch(branch) => Some(branch),
                Head::Commit(_) => None,
            },
            base: self.base_branch,
            folder,
            removed: self.removed,
        }
    }

    fn is_there(&self) -> bool {
        Path::new(&self.path).join(".git").exists() && !self.is_half_made()
    }

    /// Something killed git while it wrote the files. Git holds a lock with this reason until they are all there.
    fn is_half_made(&self) -> bool {
        let path = Path::new(&self.path);
        let link = fs::read_to_string(path.join(".git")).unwrap_or_default();
        let known = link
            .strip_prefix("gitdir: ")
            .map(|dir| path.join(dir.trim_end()));
        let why = known.and_then(|known| fs::read_to_string(known.join("locked")).ok());
        why.is_some_and(|why| why.trim_end() == "initializing")
    }
}

#[derive(Debug, PartialEq)]
pub enum Job {
    Make {
        request: RequestId,
        project: String,
        title: String,
        /// Folders that come back with the next message of their thread.
        taken: Vec<String>,
    },
    Remove {
        thread: ThreadId,
        worktree: Worktree,
        /// The threads that can have a shell there.
        inside: Vec<ThreadId>,
    },
    Head {
        thread: ThreadId,
        /// Goes up with every look.
        look: u64,
        worktree: Worktree,
    },
    Find {
        token: Token,
        folder: String,
    },
    /// The folder of the thread, and where its agent edited a file last.
    Place {
        thread: ThreadId,
        /// Goes up with every look.
        look: u64,
        folder: String,
        edited: Edited,
    },
    List {
        token: Token,
        folder: String,
    },
    Look {
        token: Token,
        folder: String,
        worktree: Option<Worktree>,
        /// Not at all that changed, but at this file, and where it was before.
        file: Option<(FilePath, Option<FilePath>)>,
    },
}

#[derive(Debug, PartialEq)]
pub enum Edited {
    /// Just now, in a folder as `bc_engine::rows::Paths` writes it.
    Now(String),
    /// In this worktree, which can be gone or have something else checked out by now.
    Before(String),
}

impl Job {
    /// `None` when there is nothing to tell. Files of its own are in `scratch`, and `clear` ends the shells of threads
    /// unless one runs something.
    pub fn run(self, scratch: PathBuf, clear: impl Fn(&[ThreadId]) -> bool) -> Option<Input> {
        let git = Git {
            scratch,
            ..Git::new()
        };
        Some(match self {
            Self::Make {
                request,
                project,
                title,
                taken,
            } => {
                let made = make::make(&git, Path::new(&project), &title, &taken);
                Input::Made(request, made.map_err(failed))
            }
            Self::Remove {
                thread,
                worktree,
                inside,
            } => {
                let (head, removed) = remove::remove(&git, &worktree, || clear(&inside));
                let result = removed.map(|()| Reply::Done).map_err(|message| CallError {
                    code: ErrorCode::Busy,
                    message,
                });
                Input::Removed(thread, head, result)
            }
            Self::Head {
                thread,
                look,
                worktree,
            } => {
                let there = worktree.is_there();
                let head = match there {
                    true => make::head(&git, Path::new(&worktree.path)),
                    false if worktree.removed => make::last(&git, &worktree).map(|(head, _)| head),
                    false => return None,
                };
                Input::Looked(thread, look, head.ok()?, there)
            }
            Self::Find { token, folder } => {
                let root = git.root(Path::new(&folder));
                let reply = root.map(|root| Reply::InRepository(root.is_some()));
                Input::Answer(token, reply.map_err(failed))
            }
            Self::Place {
                thread,
                look,
                folder,
                edited,
            } => {
                let own = Path::new(&folder);
                let (at, before) = match edited {
                    Edited::Now(at) => (files::folder(person().as_deref(), own, &at)?, false),
                    Edited::Before(at) => (at.into(), true),
                };
                let tree = trees::around(&git, own, &at);
                // A note in the home of the agent does not say that it left the worktree.
                let known = tree.is_some() || before;
                known.then(|| Input::Placed(thread, look, tree.flatten()))?
            }
            Self::List { token, folder } => {
                let list = trees::list(&git, Path::new(&folder));
                Input::Answer(token, list.map(Reply::Worktrees).map_err(failed))
            }
            Self::Look {
                token,
                folder,
                worktree,
                file,
            } => {
                let (folder, worktree) = (Path::new(&folder), worktree.as_ref());
                let reply = match &file {
                    None => changes::list(&git, folder, worktree).map(Reply::Changes),
                    Some((path, from)) => {
                        let diff = changes::diff(&git, folder, worktree, path, from.as_ref());
                        diff.map(|(part, text)| Reply::Diff { part, text })
                    }
                };
                Input::Answer(token, reply.map_err(failed))
            }
        })
    }
}

fn failed(message: String) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message,
    }
}

/// Before an agent starts in it: what is checked out, if it is back. The error is a sentence.
pub fn bring_back(worktree: &Worktree) -> Result<Option<Head>, String> {
    let git = Git::new();
    if worktree.is_there() {
        // Somebody else can have put it there.
        if worktree.removed && make::has_held(&git, worktree) {
            make::let_go(&git, worktree);
        }
        return Ok(worktree.removed.then(|| worktree.head.clone()));
    }
    make::bring_back(&git, worktree).map(Some)
}
