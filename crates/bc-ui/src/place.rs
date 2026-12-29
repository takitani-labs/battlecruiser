//! Where a thread works: in the folder of its project, in the worktree that it started in, or in another one that its
//! agent went to.

use crate::format::short_path;
use bc_proto::{Project, Thread};
use std::path::Path;

/// A worktree that is not the folder of the project.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Apart<'a> {
    pub folder: &'a str,
    pub branch: Option<&'a str>,
    /// The agent went there by itself, and the thread did not start in it.
    pub moved: bool,
}

impl<'a> Apart<'a> {
    /// `None` also for a worktree that was removed.
    pub fn of(thread: &'a Thread) -> Option<Self> {
        if let Some(tree) = &thread.elsewhere {
            return Some(Self {
                folder: &tree.folder,
                branch: tree.branch.as_deref(),
                moved: true,
            });
        }
        let own = thread.worktree.as_ref().filter(|own| !own.removed)?;
        Some(Self {
            folder: &own.folder,
            branch: own.branch.as_deref(),
            moved: false,
        })
    }

    /// The folder of a thread can be deeper than its own worktree, whose name is that of the first branch.
    pub fn name(&self) -> &'a str {
        match self.branch {
            Some(branch) if !self.moved => branch,
            _ => name(self.folder),
        }
    }

    pub fn whole(&self) -> String {
        let folder = short_path(self.folder);
        match self.branch {
            Some(branch) => format!("{folder}, on the branch {branch}"),
            None => format!("{folder}, on no branch"),
        }
    }
}

pub fn name(folder: &str) -> &str {
    let name = Path::new(folder).file_name().and_then(|name| name.to_str());
    name.unwrap_or(folder)
}

/// `None` when that is a worktree that was removed.
pub fn folder<'a>(thread: &'a Thread, project: Option<&'a Project>) -> Option<&'a str> {
    match (Apart::of(thread), &thread.worktree) {
        (Some(apart), _) => Some(apart.folder),
        (None, Some(_)) => None,
        (None, None) => project.map(|project| &*project.path),
    }
}
