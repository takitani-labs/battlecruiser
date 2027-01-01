use super::git::{Arg, Git};
use super::name::names;
use super::{Head, Worktree};
use bc_engine::system::{self, OsStrExt as _};
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// Whether `make` has something to start from: a repository whose last commit has the folder of the project.
pub fn can(git: &Git, project: &Path) -> Result<bool, String> {
    let has: [Arg; 4] = [&"rev-parse", &"--verify", &"--quiet", &"HEAD:./"];
    Ok(git.root(project)?.is_some() && git.find(project, &has)?.is_some())
}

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
                    head: Head::Branch(branch),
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

/// As it was last, also when that is not its own branch any more. The error is a sentence.
pub fn bring_back(git: &Git, worktree: &Worktree) -> Result<Head, String> {
    let (repository, path) = (Path::new(&worktree.repository), Path::new(&worktree.path));
    let (head, _) = last(git, worktree)?;
    if worktree.is_half_made() {
        undo(git, repository, path);
    }
    // Only an empty one goes.
    let _ = fs::remove_dir(path);
    forget(git, repository, path)?;
    claim(path).map_err(|error| not_created(path, &error))?;
    let (Head::Branch(name) | Head::Commit(name)) = &head;
    add(git, repository, path, name).inspect_err(|_| undo(git, repository, path))?;
    let_go(git, worktree);
    Ok(head)
}

/// Git cleans up a commit that nothing has any more. What is here holds the last one of each worktree that is gone.
const HELD: &str = "refs/battlecruiser/";

fn held(worktree: &Worktree) -> String {
    let name = Path::new(&worktree.path).file_name().unwrap_or_default();
    format!("{HELD}{}", name.display())
}

/// Before the folder goes. Its branch can go too, and then this is what comes back.
pub fn hold(git: &Git, worktree: &Worktree, commit: &str) -> Result<(), String> {
    let hold: [Arg; 3] = [&"update-ref", &held(worktree), &commit];
    git.get(Path::new(&worktree.repository), &hold).map(drop)
}

/// The folder is there and holds what it has checked out.
pub fn let_go(git: &Git, worktree: &Worktree) {
    let let_go: [Arg; 3] = [&"update-ref", &"-d", &held(worktree)];
    let _ = git.get(Path::new(&worktree.repository), &let_go);
}

/// Whether the folder that somebody put there has the commit that comes back.
pub fn has_held(git: &Git, worktree: &Worktree) -> bool {
    let has: [Arg; 4] = [&"merge-base", &"--is-ancestor", &held(worktree), &"HEAD"];
    git.ask(Path::new(&worktree.path), &has)
        .is_ok_and(|said| said.ok)
}

/// What a folder that is gone had checked out, and the commit of that. Git remembers it until somebody tells it to forget
/// the folder. The error is a sentence.
pub fn last(git: &Git, worktree: &Worktree) -> Result<(Head, String), String> {
    let repository = Path::new(&worktree.repository);
    let known = match repository.is_dir() {
        true => known(git, repository)?,
        false => vec![],
    };
    let path = Path::new(&worktree.path);
    let known = known.into_iter().find(|known| known.path == path);
    let head = known.and_then(|known| known.head);
    let head = head.unwrap_or_else(|| worktree.head.clone());
    let found = find(git, repository, &head).map(|commit| (head, commit));
    found.or_else(|why| {
        let commit = find(git, repository, &Head::Commit(held(worktree))).map_err(|_| why)?;
        Ok((Head::Commit(commit.clone()), commit))
    })
}

/// The commit from which it can come back. The error is a sentence.
pub fn find(git: &Git, repository: &Path, head: &Head) -> Result<String, String> {
    let name = match head {
        Head::Branch(branch) => format!("refs/heads/{branch}"),
        Head::Commit(commit) => commit.clone(),
    };
    if repository.is_dir()
        && let Some(commit) = commit(git, repository, &name)?
    {
        return Ok(commit);
    }
    Err(match head {
        // Git takes any bytes for a name, and this stands for some that are no text.
        Head::Branch(branch) if branch.contains(char::REPLACEMENT_CHARACTER) => {
            format!("The branch {branch} has a name that Battlecruiser can't store.")
        }
        Head::Branch(branch) => {
            format!("The worktree of this thread is gone, and so is its branch {branch}.")
        }
        Head::Commit(commit) => {
            format!("The worktree of this thread is gone, and so is the commit {commit}.")
        }
    })
}

/// A worktree on git's list, where it stays when somebody deletes its folder.
#[derive(Default)]
pub struct Known {
    pub path: PathBuf,
    pub head: Option<Head>,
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
                b"HEAD" => last.head = Some(Head::Commit(text())),
                b"branch" => last.head = own(&text()).map(Head::Branch),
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
pub(crate) fn claim(path: &Path) -> io::Result<()> {
    match (fs::create_dir(path), path.parent()) {
        (Err(error), Some(place)) if error.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(place)?;
            fs::create_dir(path)
        }
        (claimed, _) => claimed,
    }
}

/// With `what` checked out: a branch, or a commit alone.
pub(crate) fn add(git: &Git, repository: &Path, path: &Path, what: &str) -> Result<(), String> {
    // A branch can have a name like an option.
    let add: [Arg; 6] = [&"worktree", &"add", &"--quiet", &"--", &path, &what];
    git.work(repository, &add)
        .map_err(|why| format!("The worktree could not be created. {why}"))
}

/// Git cleans up by itself, unless it was killed.
pub(crate) fn undo(git: &Git, repository: &Path, path: &Path) {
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

pub(crate) fn place(repository: &Path) -> PathBuf {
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

/// The branches there are, here and on the remotes, and what is held. A name with a slash takes the one before it too.
fn used(git: &Git, root: &Path) -> Result<HashSet<String>, String> {
    let all: [Arg; 5] = [
        &"for-each-ref",
        &"--format=%(refname)",
        &"refs/heads/",
        &"refs/remotes/",
        &HELD,
    ];
    let refs = git.get(root, &all)?;
    let refs = String::from_utf8_lossy(&refs);
    let names = refs.lines().filter_map(|name| {
        let own = name.strip_prefix("refs/heads/").or(name.strip_prefix(HELD));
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
    Ok(head.and_then(|name| own(&name)))
}

/// The name of a branch, without what git puts before it.
fn own(name: &str) -> Option<String> {
    name.strip_prefix("refs/heads/").map(Into::into)
}

pub fn head(git: &Git, dir: &Path) -> Result<Head, String> {
    if let Some(branch) = branch(git, dir)? {
        return Ok(Head::Branch(branch));
    }
    let commit = commit(git, dir, "HEAD")?;
    commit
        .map(Head::Commit)
        .ok_or_else(|| "Nothing is checked out there.".into())
}

/// Of a worktree, it is the repository that the worktree belongs to.
pub fn repository(git: &Git, root: &Path) -> Result<PathBuf, String> {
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

/// The worktree that `folder` is in when somebody else made that, and the folder in the repository that is the same.
/// `None` in the repository itself, and where that has nothing checked out.
pub fn found(git: &Git, folder: &Path) -> Result<Option<(PathBuf, Worktree)>, String> {
    let Some(root) = git.root(folder)? else {
        return Ok(None);
    };
    let repository = repository(git, &root)?;
    if repository == root || git.root(&repository)?.as_ref() != Some(&repository) {
        return Ok(None);
    }
    let began = match commit(git, &repository, "HEAD")? {
        Some(there) => git.find(&root, &[&"merge-base", &"HEAD", &there])?,
        None => None,
    };
    let Some(base) = began.or(commit(git, &root, "HEAD")?) else {
        return Ok(None);
    };
    let inside = git.line(folder, &[&"rev-parse", &"--show-prefix"])?;
    let same: PathBuf = repository.join(inside).components().collect();
    let same = if same.is_dir() {
        same
    } else {
        repository.clone()
    };
    let worktree = Worktree {
        head: head(git, &root)?,
        base,
        base_branch: branch(git, &repository)?,
        repository: utf8(repository)?,
        path: utf8(root)?,
        removed: false,
    };
    Ok(Some((same, worktree)))
}

fn utf8(path: PathBuf) -> Result<String, String> {
    system::whole_text(&path).ok_or_else(|| {
        let path = path.to_string_lossy();
        format!("{path} has a name that Battlecruiser can't store.")
    })
}
