use super::Worktree;
use super::git::{Arg, Git};
use super::make;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// What git keeps in its folder while something is half done, as a file or as a reference.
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
    let branch = check(git, worktree).and_then(|branch| {
        put_aside(git, worktree)?;
        Ok(branch)
    });
    let branch = match branch {
        Ok(branch) => branch,
        Err(why) => return (None, Err(why)),
    };
    let mut deleted = Ok(());
    for aside in asides(Path::new(&worktree.path)) {
        if let Err(error) = fs::remove_dir_all(&aside)
            && error.kind() != ErrorKind::NotFound
        {
            deleted = Err(format!(
                "The worktree is removed, but some of it is left in {}: {error}.",
                aside.display()
            ));
        }
    }
    (Some(branch), deleted)
}

const ASIDE: &str = ".removed-";

/// Also from a daemon that ended before it was done.
fn asides(path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let ours = |entry: &fs::DirEntry| {
        let other = entry.file_name().to_string_lossy().into_owned();
        let number = other
            .strip_prefix(&*name)
            .and_then(|end| end.strip_prefix(ASIDE));
        number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let beside = path.parent().and_then(|place| fs::read_dir(place).ok());
    let beside = beside.into_iter().flatten().flatten();
    beside.filter(ours).map(|entry| entry.path()).collect()
}

/// In one step: what can't be deleted must not leave half a worktree in its place.
fn put_aside(git: &Git, worktree: &Worktree) -> Result<(), String> {
    let path = Path::new(&worktree.path);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut free = (1u64..).map(|n| path.with_file_name(format!("{name}{ASIDE}{n}")));
    let free = free.find(|aside| aside.symlink_metadata().is_err());
    let aside = free.unwrap_or_default();
    let failed = |why| format!("The worktree could not be removed. {why}");
    match fs::rename(path, &aside) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            return Err(failed(format!("{}: {error}.", path.display())));
        }
        _ => {}
    }
    make::forget(git, Path::new(&worktree.repository), path).map_err(|why| {
        let _ = fs::rename(&aside, path);
        failed(why)
    })
}

/// The branch that is checked out. The error is a sentence that says what is in the way.
fn check(git: &Git, worktree: &Worktree) -> Result<String, String> {
    let (repository, path) = (Path::new(&worktree.repository), Path::new(&worktree.path));
    if path.symlink_metadata().is_err() {
        let last = make::last(git, worktree)?;
        if last.branch.is_none() && loose(git, repository, &[&last.commit], &NAMED)? {
            return Err(NO_BRANCH.into());
        }
        let own = || own_branch(git, repository, &worktree.branch, &last.commit);
        return last.branch.clone().map_or_else(own, Ok);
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
    let below = |k: &&make::Known| k.path != path && k.path.starts_with(path) && k.path.exists();
    if let Some(other) = known.iter().find(below) {
        return Err(format!(
            "Another worktree is inside it: {}.",
            other.path.display()
        ));
    }
    let dir = PathBuf::from(git.line(path, &[&"rev-parse", &"--absolute-git-dir"])?);
    for (name, what) in HALF_DONE {
        let is_name = name.ends_with("_HEAD");
        if dir.join(name).exists() || (is_name && make::commit(git, path, name)?.is_some()) {
            return Err(format!("A {what} is not finished there."));
        }
    }
    let mut branch = None;
    if make::commit(git, path, "HEAD")?.is_some() {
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

    folders(git, path, &entries)?;
    repositories(&inside(git), &dir, Some(worktree.base.clone()))?;
    branch.map_or_else(|| own_branch(git, path, &worktree.branch, "HEAD"), Ok)
}

/// A commit without a branch comes back as the branch of the thread, which somebody can have deleted.
fn own_branch(git: &Git, dir: &Path, name: &str, commit: &str) -> Result<String, String> {
    if make::commit(git, dir, &format!("refs/heads/{name}"))?.is_none() {
        git.get(dir, &[&"branch", &"--no-track", &name, &commit])?;
    }
    Ok(name.into())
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

/// What is in the folders of its submodules, as far as git does not say.
fn folders(git: &Git, dir: &Path, entries: &[u8]) -> Result<(), String> {
    for name in links(entries) {
        let path = dir.join(OsStr::from_bytes(name));
        if is_unknown(&path) {
            in_the_way("not committed", [name].into_iter())?;
        }
        let own = path.join(".git");
        if !own.exists() {
            continue;
        }
        // One that somebody put there, instead of asking git for it.
        if own.is_dir() {
            only_there(&inside(git), &own, None, OsStr::from_bytes(name))?;
            repositories(&inside(git), &own, None)?;
        }
        let inner = git.get(&path, &[&"ls-files", &"-v", &"-s", &"-z"])?;
        folders(git, &path, &inner)?;
    }
    Ok(())
}

/// For the folder of a repository itself. The files that it belongs to can be gone.
fn inside(git: &Git) -> Git {
    git.with("GIT_DIR", ".").with("GIT_WORK_TREE", ".")
}

/// The repositories of submodules that are inside `own`. They go with it, and one stays there when the branch has its
/// submodule no more.
fn repositories(git: &Git, own: &Path, base: Option<String>) -> Result<(), String> {
    let mut open = vec![(own.join("modules"), own.to_owned(), base)];
    while let Some((folder, outer, base)) = open.pop() {
        let entries = match fs::read_dir(&folder) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            entries => entries.map_err(|error| format!("{}: {error}.", folder.display()))?,
        };
        for path in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
            // A name with a slash is a folder in a folder.
            if !path.join("HEAD").exists() {
                open.push((path, outer.clone(), base.clone()));
                continue;
            }
            let name = path.strip_prefix(outer.join("modules")).unwrap_or(&path);
            let mut before = None;
            if let Some(base) = &base {
                let mut known = OsString::from(format!("{base}:"));
                known.push(name);
                let known: [Arg; 4] = [&"rev-parse", &"--verify", &"--quiet", &known];
                if let Some(known) = git.find(&outer, &known)? {
                    before = make::commit(git, &path, &known)?;
                }
            }
            only_there(git, &path, before.as_deref(), name.as_os_str())?;
            open.push((path.join("modules"), path, before));
        }
    }
    Ok(())
}

/// Each commit of a submodule has to be on its remote, or be the one from `before` the thread.
fn only_there(git: &Git, own: &Path, before: Option<&str>, name: &OsStr) -> Result<(), String> {
    let kept: Vec<_> = [Some("--remotes"), before].into_iter().flatten().collect();
    if loose(git, own, &["--exclude=refs/tags/*", "--all"], &kept)? {
        return Err(format!(
            "The submodule {} has commits that are nowhere else.",
            name.to_string_lossy()
        ));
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
