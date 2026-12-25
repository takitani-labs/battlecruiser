use super::Worktree;
use super::git::{Arg, Git};
use super::name::names;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// A new worktree for a thread of `project`, and the folder in it that is the project's.
pub fn make(
    git: &Git,
    project: &Path,
    title: &str,
    taken: &[String],
) -> Result<(String, Worktree), String> {
    let Some(root) = git.root(project)? else {
        return Err(format!(
            "{} is in no git repository, so it can't have a worktree.",
            project.display()
        ));
    };
    let Some(base) = commit(git, &root, "HEAD")? else {
        return Err(
            "This repository has no commit yet, and a worktree has to start from one.".into(),
        );
    };
    let base_branch = branch(git, &root)?;
    let inside = git.line(project, &[&"rev-parse", &"--show-prefix"])?;
    let repository = repository(git, &root)?;
    let place = place(&repository);
    let repository = utf8(repository)?;

    let mut names = names(title);
    loop {
        let branches = used(git, &root)?;
        // Somebody can still want one back whose folder is gone.
        let known = known(git, &root)?;
        let free = names.find_map(|name| {
            let path = place.join(&name);
            let free = !branches.contains(&name)
                && path.symlink_metadata().is_err()
                && known.iter().all(|known| known.path != path)
                && !taken.iter().any(|taken| Path::new(taken) == path);
            free.then_some((name, path))
        });
        let Some((branch, path)) = free else {
            return Err("There is no name left for the worktree.".into());
        };
        // From here on the folder is ours alone.
        if let Err(error) = claim(&path) {
            if error.kind() == ErrorKind::AlreadyExists {
                continue;
            }
            tidy(&place);
            return Err(not_created(&path, &error));
        }
        // Without the slash at its end.
        let folder: PathBuf = path.join(&inside).components().collect();
        let made = add(git, Path::new(&repository), &path, &base).and_then(|()| {
            if !folder.is_dir() {
                return Err(format!(
                    "The folder {} is not in the last commit, so it would not be in the worktree.",
                    Path::new(&inside).display()
                ));
            }
            let made = (utf8(folder)?, utf8(path.clone())?);
            // Last, because git cleans up a worktree that it can't finish, but not a branch.
            let switch: [Arg; 5] = [&"switch", &"--quiet", &"--no-track", &"-c", &branch];
            let named = git.get(&path, &switch);
            named.map_err(|why| format!("The branch {branch} could not be created. {why}"))?;
            Ok(made)
        });
        match made {
            Ok((folder, path)) => {
                let worktree = Worktree {
                    repository,
                    path,
                    branch,
                    base,
                    base_branch,
                    removed: false,
                };
                return Ok((folder, worktree));
            }
            Err(why) => {
                undo(git, Path::new(&repository), &path);
                // Somebody else was faster.
                if used(git, &root).is_ok_and(|used| used.contains(&branch)) {
                    continue;
                }
                tidy(&place);
                return Err(why);
            }
        }
    }
}

/// As it was checked out last, also when that is not its own branch any more, and which branch that is. The error is a
/// sentence.
pub fn bring_back(git: &Git, worktree: &Worktree) -> Result<Option<String>, String> {
    let (repository, path) = (Path::new(&worktree.repository), Path::new(&worktree.path));
    let last = last(git, worktree)?;
    if worktree.is_half_made() {
        undo(git, repository, path);
    }
    // Only an empty one goes.
    let _ = fs::remove_dir(path);
    forget(git, repository, path)?;
    claim(path).map_err(|error| not_created(path, &error))?;
    let name = last.branch.as_ref().unwrap_or(&last.commit);
    add(git, repository, path, name).inspect_err(|_| undo(git, repository, path))?;
    Ok(last.branch)
}

/// What a folder that is gone had checked out.
pub struct Last {
    pub branch: Option<String>,
    pub commit: String,
}

/// Git remembers it until somebody tells it to forget the folder. The error is a sentence.
pub fn last(git: &Git, worktree: &Worktree) -> Result<Last, String> {
    let repository = Path::new(&worktree.repository);
    let known = match repository.is_dir() {
        true => known(git, repository)?,
        false => vec![],
    };
    let path = Path::new(&worktree.path);
    let known = known.into_iter().find(|known| known.path == path);
    let own = || Some(worktree.branch.clone());
    let branch = known
        .as_ref()
        .map_or_else(own, |known| known.branch.clone());
    let name = match (&branch, known) {
        (Some(branch), _) => format!("refs/heads/{branch}"),
        (None, known) => known.unwrap_or_default().head,
    };
    if repository.is_dir()
        && let Some(commit) = commit(git, repository, &name)?
    {
        return Ok(Last { branch, commit });
    }
    Err(format!(
        "The worktree of this thread is gone, and so is its branch {}.",
        branch.as_ref().unwrap_or(&worktree.branch)
    ))
}

/// A worktree on git's list, where it stays when somebody deletes its folder.
#[derive(Default)]
pub struct Known {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
    pub locked: bool,
}

pub fn known(git: &Git, repository: &Path) -> Result<Vec<Known>, String> {
    let list = git.get(repository, &[&"worktree", &"list", &"--porcelain", &"-z"])?;
    let mut known: Vec<Known> = vec![];
    for line in list.split(|byte| *byte == 0) {
        let mut words = line.splitn(2, |byte| *byte == b' ');
        let (what, value) = (
            words.next().unwrap_or_default(),
            words.next().unwrap_or_default(),
        );
        let text = || String::from_utf8_lossy(value).into_owned();
        if what == b"worktree" {
            known.push(Known {
                path: OsStr::from_bytes(value).into(),
                ..Known::default()
            });
        } else if let Some(last) = known.last_mut() {
            match what {
                b"HEAD" => last.head = text(),
                b"branch" => last.branch = text().strip_prefix("refs/heads/").map(Into::into),
                b"locked" => last.locked = true,
                _ => {}
            }
        }
    }
    Ok(known)
}

/// Git would not create a folder again that it remembers.
pub fn forget(git: &Git, repository: &Path, path: &Path) -> Result<(), String> {
    if path.symlink_metadata().is_ok() || known(git, repository)?.iter().all(|k| k.path != path) {
        return Ok(());
    }
    let remove: [Arg; 4] = [&"worktree", &"remove", &"--force", &path];
    git.get(repository, &remove).map(drop)
}

fn not_created(path: &Path, error: &io::Error) -> String {
    match error.kind() {
        ErrorKind::AlreadyExists => format!("{} is there and is no worktree.", path.display()),
        _ => format!("{} could not be created: {error}.", path.display()),
    }
}

/// Fails when it is there already.
fn claim(path: &Path) -> io::Result<()> {
    match (fs::create_dir(path), path.parent()) {
        (Err(error), Some(place)) if error.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(place)?;
            fs::create_dir(path)
        }
        (claimed, _) => claimed,
    }
}

/// With `what` checked out: a branch, or a commit alone.
fn add(git: &Git, repository: &Path, path: &Path, what: &str) -> Result<(), String> {
    git.work(repository, &[&"worktree", &"add", &"--quiet", &path, &what])
        .map_err(|why| format!("The worktree could not be created. {why}"))
}

/// Git cleans up by itself, unless it was killed.
fn undo(git: &Git, repository: &Path, path: &Path) {
    let _ = fs::remove_dir_all(path);
    let list: [Arg; 5] = [&"worktree", &"remove", &"--force", &"--force", &path];
    let _ = git.get(repository, &list);
}

/// Ours goes when nothing is in it. The other one belongs to the person.
fn tidy(place: &Path) {
    if place.as_os_str().as_encoded_bytes().ends_with(OURS) {
        let _ = fs::remove_dir(place);
    }
}

const OURS: &[u8] = b"--worktrees";

fn place(repository: &Path) -> PathBuf {
    let beside = |end: &str| {
        let mut name = OsString::from(repository);
        name.push(end);
        PathBuf::from(name)
    };
    let short = beside("-wt");
    if short.is_dir() {
        short
    } else {
        beside("--worktrees")
    }
}

/// The branches there are, here and on the remotes. One with a slash takes the name before it too.
fn used(git: &Git, root: &Path) -> Result<HashSet<String>, String> {
    let all: [Arg; 4] = [
        &"for-each-ref",
        &"--format=%(refname)",
        &"refs/heads/",
        &"refs/remotes/",
    ];
    let refs = git.get(root, &all)?;
    let refs = String::from_utf8_lossy(&refs);
    let names = refs.lines().filter_map(|name| {
        let own = name.strip_prefix("refs/heads/");
        own.or_else(|| Some(name.strip_prefix("refs/remotes/")?.split_once('/')?.1))
    });
    Ok(names
        .filter_map(|n| Some(n.split('/').next()?.into()))
        .collect())
}

/// The commit that has this name. `None` when nothing has.
pub fn commit(git: &Git, dir: &Path, name: &str) -> Result<Option<String>, String> {
    let name = format!("{name}^{{commit}}");
    git.find(dir, &[&"rev-parse", &"--verify", &"--quiet", &name])
}

/// The one that is checked out. `None` when it is a commit without a branch.
pub fn branch(git: &Git, dir: &Path) -> Result<Option<String>, String> {
    let head = git.find(dir, &[&"symbolic-ref", &"--quiet", &"HEAD"])?;
    Ok(head.and_then(|name| Some(name.strip_prefix("refs/heads/")?.into())))
}

/// Of a worktree, it is the repository that the worktree belongs to.
fn repository(git: &Git, root: &Path) -> Result<PathBuf, String> {
    let own = git.line(root, &[&"rev-parse", &"--absolute-git-dir"])?;
    let shared: [Arg; 3] = [&"rev-parse", &"--path-format=absolute", &"--git-common-dir"];
    let shared = PathBuf::from(git.line(root, &shared)?);
    Ok(if shared == own {
        root.into()
    } else if shared.ends_with(".git") {
        shared.parent().map_or(shared.clone(), Path::to_owned)
    } else {
        shared
    })
}

fn utf8(path: PathBuf) -> Result<String, String> {
    let text = path.into_os_string().into_string();
    text.map_err(|path| {
        let path = path.to_string_lossy();
        format!("{path} has a name that Battlecruiser can't store.")
    })
}
