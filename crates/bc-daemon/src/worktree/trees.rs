use super::Head;
use super::git::Git;
use super::make::{branch, known, repository};
use bc_engine::system::text;
use bc_proto::Tree;
use std::path::Path;

/// The worktree that `at` is in. `Some(None)` when that is the one that `own` is in too, and `None` when `at` is not in the
/// same repository, or gone.
pub fn around(git: &Git, own: &Path, at: &Path) -> Option<Option<Tree>> {
    let root = git.root(at).ok()??;
    let home = git.root(own).ok()??;
    if root == home {
        return Some(None);
    }
    if repository(git, &root).ok()? != repository(git, &home).ok()? {
        return None;
    }
    Some(Some(Tree {
        branch: branch(git, &root).ok()?,
        folder: text(&root),
        gone: false,
    }))
}

/// The repository itself comes first. `None` without one.
pub fn list(git: &Git, folder: &Path) -> Result<Option<Vec<Tree>>, String> {
    if git.root(folder)?.is_none() {
        return Ok(None);
    }
    // Nothing is checked out in a bare repository, so nobody works there.
    let known = known(git, folder)?.into_iter().filter_map(|known| {
        Some(Tree {
            branch: match known.head? {
                Head::Branch(branch) => Some(branch),
                Head::Commit(_) => None,
            },
            gone: !known.path.is_dir(),
            folder: text(&known.path),
        })
    });
    let mut trees: Vec<_> = known.collect();
    if let Some((_, others)) = trees.split_first_mut() {
        others.sort_by(|a, b| a.folder.cmp(&b.folder));
    }
    Ok(Some(trees))
}
