use super::Worktree;
use super::git::{Arg, Git};
use super::make;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// What git keeps in its folder while something is half done.
const HALF_DONE: [(&str, &str); 7] = [
    ("MERGE_HEAD", "merge"),
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("sequencer", "cherry-pick or revert"),
    ("BISECT_LOG", "bisect"),
];

/// Where a commit is safe.
const NAMED: [&str; 3] = ["--branches", "--tags", "--remotes"];
const NO_BRANCH: &str = "The last commit there is on no branch.";

/// The branch that the folder comes back from, once it is gone, and what the person gets to know.
pub fn remove(git: &Git, worktree: &Worktree) -> (Option<String>, Result<(), String>) {
    let aside = check(git, worktree).and_then(|branch| Ok((branch, put_aside(git, worktree)?)));
    let (branch, aside) = match aside {
        Ok(done) => done,
        Err(why) => return (None, Err(why)),
    };
    let deleted = match fs::remove_dir_all(&aside) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(format!(
            "The worktree is removed, but some of it is left in {}: {error}.",
            aside.display()
        )),
        _ => Ok(()),
    };
    (Some(branch), deleted)
}

/// In one step: what can't be deleted must not leave half a worktree in its place.
fn put_aside(git: &Git, worktree: &Worktree) -> Result<PathBuf, String> {
    let path = Path::new(&worktree.path);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut free = (1u64..).map(|n| path.with_file_name(format!("{name}.removed-{n}")));
    let free = free.find(|aside| aside.symlink_metadata().is_err());
    let aside = free.unwrap_or_default();
    let failed = |why| format!("The worktree could not be removed. {why}");
    match fs::rename(path, &aside) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            return Err(failed(format!("{}: {error}.", path.display())));
        }
        _ => {}
    }
    if let Err(why) = make::forget(git, Path::new(&worktree.repository), path) {
        let _ = fs::rename(&aside, path);
        return Err(failed(why));
    }
    Ok(aside)
}

/// The branch that is checked out. The error is a sentence that says what is in the way.
fn check(git: &Git, worktree: &Worktree) -> Result<String, String> {
    let (repository, path) = (Path::new(&worktree.repository), Path::new(&worktree.path));
    let own = || worktree.branch.clone();
    if path.symlink_metadata().is_err() {
        let last = make::last(git, worktree)?;
        if last.branch.is_none() && loose(git, repository, &[&last.commit], &NAMED)? {
            return Err(NO_BRANCH.into());
        }
        return Ok(last.branch.unwrap_or_else(own));
    }
    let known = make::known(git, repository)?;
    // Without its own link to git, the folder can look like a part of a repository around it.
    let own_root = git.root(path)?.is_some_and(|root| root == path);
    let Some(entry) = known.iter().find(|k| own_root && k.path == path) else {
        return Err(format!("{} is there and is no worktree.", path.display()));
    };
    if entry.locked {
        return Err("Somebody locked this worktree.".into());
    }
    let inside = |k: &&make::Known| k.path != path && k.path.starts_with(path) && k.path.exists();
    if let Some(other) = known.iter().find(inside) {
        return Err(format!(
            "Another worktree is inside it: {}.",
            other.path.display()
        ));
    }
    let dir = PathBuf::from(git.line(path, &[&"rev-parse", &"--absolute-git-dir"])?);
    if let Some((_, what)) = HALF_DONE.iter().find(|(name, _)| dir.join(name).exists()) {
        return Err(format!("A {what} is not finished there."));
    }
    let mut branch = None;
    if make::head(git, path)?.is_some() {
        branch = make::branch(git, path)?;
        if loose(git, path, &["HEAD"], &NAMED)? {
            return Err(NO_BRANCH.into());
        }
    }
    let status: [Arg; 6] = [
        &"status",
        &"--porcelain",
        &"-z",
        &"--no-renames",
        &"--untracked-files=normal",
        &"--ignore-submodules=none",
    ];
    let status = git.get(path, &status)?;
    let changed = parts(&status).filter_map(|entry| entry.get(3..));
    in_the_way("not committed", changed)?;

    let entries = git.get(path, &[&"ls-files", &"-v", &"-s", &"-z"])?;
    // `S` and small letters are for files that git was told not to look at.
    let ignored = parts(&entries).filter(|e| e.first().is_some_and(|tag| *tag != b'H'));
    let ignored = ignored.filter_map(file);
    let ignored = ignored.filter(|file| {
        path.join(OsStr::from_bytes(file))
            .symlink_metadata()
            .is_ok()
    });
    in_the_way("hidden from git, so nobody knows if it changed", ignored)?;

    submodules(git, path, &entries)?;
    Ok(branch.unwrap_or_else(own))
}

fn parts(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
}

/// The path in a line of `ls-files -s`.
fn file(entry: &[u8]) -> Option<&[u8]> {
    entry.splitn(2, |byte| *byte == b'\t').nth(1)
}

fn in_the_way<'a>(what: &str, files: impl Iterator<Item = &'a [u8]>) -> Result<(), String> {
    let mut files = files.map(|file| String::from_utf8_lossy(file).replace(char::is_control, " "));
    let first: Vec<_> = files.by_ref().take(3).collect();
    if first.is_empty() {
        return Ok(());
    }
    let more = match files.count() {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Err(format!("Some of it is {what}: {}{more}.", first.join(", ")))
}

/// Whether one of `from` has a commit that none of `kept` has.
fn loose(git: &Git, dir: &Path, from: &[&str], kept: &[&str]) -> Result<bool, String> {
    let mut args: Vec<Arg> = vec![&"rev-list", &"--max-count=1"];
    args.extend(from.iter().map(|name| name as Arg));
    args.push(&"--not");
    args.extend(kept.iter().map(|name| name as Arg));
    Ok(!git.get(dir, &args)?.is_empty())
}

/// The repository of a submodule goes with the worktree, so each commit has to be on its remote.
fn submodules(git: &Git, dir: &Path, entries: &[u8]) -> Result<(), String> {
    for name in links(entries) {
        let path = dir.join(OsStr::from_bytes(name));
        if is_unknown(&path) {
            in_the_way("not committed", [name].into_iter())?;
        }
        if !path.join(".git").exists() {
            continue;
        }
        if loose(
            git,
            &path,
            &["HEAD", "--exclude=refs/tags/*", "--all"],
            &["--remotes"],
        )? {
            return Err(format!(
                "The submodule {} has commits that are nowhere else.",
                String::from_utf8_lossy(name)
            ));
        }
        let inner = git.get(&path, &[&"ls-files", &"-v", &"-s", &"-z"])?;
        submodules(git, &path, &inner)?;
    }
    Ok(())
}

/// The submodules in what `ls-files -v -s` prints: a tag, and then their mode.
pub fn links(entries: &[u8]) -> impl Iterator<Item = &[u8]> {
    let links = parts(entries).filter(|e| e.get(2..8) == Some(b"160000"));
    links.filter_map(file)
}

/// Whether there is something in the folder of a submodule that nobody asked git for. Git never looks there.
pub fn is_unknown(submodule: &Path) -> bool {
    !submodule.join(".git").exists()
        && fs::read_dir(submodule).is_ok_and(|mut inside| inside.next().is_some())
}
