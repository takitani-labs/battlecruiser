//! Threads in git worktrees of their own, and what changed in the folder of a thread. All of it waits for git, so
//! none of it runs on the hub's thread.

mod changes;
mod git;
mod make;
mod name;
mod remove;
#[cfg(test)]
mod tests;

use crate::core::{Input, Token};
use bc_proto::{CallError, ErrorCode, FilePath, Reply, RequestId, ThreadId};
use git::Git;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// What the daemon remembers about the worktree of a thread.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Worktree {
    /// The folder of the repository itself, which is never a worktree.
    pub repository: String,
    pub path: String,
    pub branch: String,
    /// The commit that it began at, and the branch that was checked out there.
    pub base: String,
    pub base_branch: Option<String>,
    pub removed: bool,
}

impl Worktree {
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
    },
    Changes {
        token: Token,
        folder: String,
        worktree: Option<Worktree>,
    },
    Diff {
        token: Token,
        folder: String,
        worktree: Option<Worktree>,
        path: FilePath,
        from: Option<FilePath>,
    },
}

impl Job {
    pub fn run(self) -> Input {
        let git = Git::new();
        match self {
            Self::Make {
                request,
                project,
                title,
                taken,
            } => {
                let made = make::make(&git, Path::new(&project), &title, &taken);
                Input::Made(request, made.map_err(failed))
            }
            Self::Remove { thread, worktree } => {
                let (branch, removed) = remove::remove(&git, &worktree);
                let result = removed.map(|()| Reply::Done).map_err(|message| CallError {
                    code: ErrorCode::Busy,
                    message,
                });
                Input::Removed(thread, branch, result)
            }
            Self::Changes {
                token,
                folder,
                worktree,
            } => {
                let changes = changes::list(&git, Path::new(&folder), worktree.as_ref());
                Input::Answer(token, changes.map(Reply::Changes).map_err(failed))
            }
            Self::Diff {
                token,
                folder,
                worktree,
                path,
                from,
            } => {
                let folder = Path::new(&folder);
                let diff = changes::diff(&git, folder, worktree.as_ref(), &path, from.as_ref());
                let reply = diff.map(|(part, text)| Reply::Diff { part, text });
                Input::Answer(token, reply.map_err(failed))
            }
        }
    }
}

fn failed(message: String) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message,
    }
}

/// Before an agent starts in it. The error is a sentence.
pub fn bring_back(worktree: &Worktree) -> Result<(), String> {
    if worktree.is_there() {
        return Ok(());
    }
    make::bring_back(&Git::new(), worktree)
}
