mod limits;
mod looking;
mod making;
mod removing;
mod running;
mod trees;

use super::git::Git;
use super::*;
use bc_proto::{Changed, ChangedFile, Changes, Part};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// A repository called `repo` with one commit, in a folder of its own, and a person with settings of their own.
struct Repo {
    dir: tempfile::TempDir,
    git: Git,
}

impl Repo {
    fn empty() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        for name in ["home", "repo"] {
            fs::create_dir(path.join(name)).unwrap();
        }
        let settings = "[user]\nname=Me\nemail=me@example.com\n[init]\ndefaultBranch=master\n\
            [protocol \"file\"]\nallow=always\n[advice]\ndetachedHead=false\n";
        fs::write(path.join("home/.gitconfig"), settings).unwrap();
        let env = [
            ("HOME", path.join("home").into_os_string()),
            ("PATH", std::env::var_os("PATH").unwrap()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ];
        let git = Git {
            program: "git".into(),
            env: env.map(|(name, value)| (name.into(), value)).into(),
            look: Duration::from_secs(60),
            work: Duration::from_secs(60),
            scratch: path.join("home"),
        };
        let repo = Self { dir, git };
        repo.run("", &["init", "--quiet"]);
        repo
    }

    fn new() -> Self {
        let repo = Self::empty();
        repo.write("file", "one\ntwo\nthree\n");
        repo.commit("first");
        repo
    }

    /// Of the folder around the repository.
    fn around(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn at(&self, name: impl AsRef<OsStr>) -> PathBuf {
        self.around().join("repo").join(name.as_ref())
    }

    fn write(&self, name: impl AsRef<OsStr>, data: impl AsRef<[u8]>) {
        put(&self.at(name), data);
    }

    /// Whatever it says must be a success.
    fn run(&self, at: &str, args: &[&str]) -> String {
        said(&self.git, &self.at(at), args)
    }

    fn commit(&self, message: &str) {
        self.run("", &["add", "--all"]);
        self.run("", &["commit", "--quiet", "--allow-empty", "-m", message]);
    }

    fn make(&self, title: &str) -> Result<(String, Worktree), String> {
        make::make(&self.git, &self.at(""), title, &[])
    }

    fn made(&self, title: &str) -> Worktree {
        self.make(title).unwrap().1
    }

    /// The branch that it had checked out, or the commit.
    fn remove(&self, worktree: &Worktree) -> Result<String, String> {
        let (head, done) = remove::remove(&self.git, worktree, || true);
        let (Head::Branch(name) | Head::Commit(name)) = done.map(|()| head.unwrap())?;
        Ok(name)
    }

    fn scripted(&mut self, text: &str) {
        let path = self.around().join("home/git");
        scripted(&mut self.git, path, text);
    }

    fn branches(&self) -> String {
        self.run(
            "",
            &["for-each-ref", "--format=%(refname:short)", "refs/heads/"],
        )
    }

    /// What keeps the commits of worktrees that are gone.
    fn held(&self) -> String {
        let format = "--format=%(refname) %(objectname)";
        self.run("", &["for-each-ref", format, "refs/battlecruiser/"])
    }

    /// Everything beside the repository, but not the home.
    fn beside(&self) -> Vec<String> {
        let names = fs::read_dir(self.around()).unwrap();
        let names = names.map(|e| e.unwrap().file_name().into_string().unwrap());
        let mut names: Vec<_> = names.filter(|n| n != "home" && n != "repo").collect();
        names.sort();
        names
    }
}

fn put(path: &Path, data: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

/// Git as the person has it.
fn said(git: &Git, at: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(at)
        .env_clear()
        .envs(git.env.iter().map(|(name, value)| (name, value)))
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A step that ends in a conflict.
fn stuck(repo: &Repo, path: &Path, args: &[&str]) {
    let mut command = Command::new("git");
    command.args(args).current_dir(path).env_clear();
    command.envs(repo.git.env.iter().map(|(name, value)| (name, value)));
    let out = command.env("GIT_EDITOR", "true").output().unwrap();
    assert!(!out.status.success(), "{args:?}: {out:?}");
}

/// `None` when this git is too old for it.
fn with_reftable() -> Option<Repo> {
    let repo = Repo::empty();
    fs::remove_dir_all(repo.at(".git")).unwrap();
    let init: [git::Arg; 3] = [&"init", &"--quiet", &"--ref-format=reftable"];
    repo.git.get(&repo.at(""), &init).ok()?;
    repo.write("file", "one\ntwo\nthree\n");
    repo.commit("first");
    Some(repo)
}

/// A repository with a submodule `lib`, and what that was cloned from: a first commit, and a second one on top.
fn with_library() -> (Repo, PathBuf) {
    let repo = Repo::new();
    let library = repo.around().join("home/library");
    fs::create_dir(&library).unwrap();
    said(&repo.git, &library, &["init", "--quiet"]);
    for text in ["one\n", "two\n"] {
        put(&library.join("lib"), text);
        said(&repo.git, &library, &["add", "--all"]);
        said(&repo.git, &library, &["commit", "--quiet", "-m", "library"]);
    }
    let url = format!("file://{}", library.display());
    repo.run("", &["submodule", "--quiet", "add", &url, "lib"]);
    repo.commit("library");
    (repo, library)
}

impl Worktree {
    fn branch(&self) -> &str {
        match &self.head {
            Head::Branch(branch) => branch,
            Head::Commit(_) => panic!("{self:?}"),
        }
    }
}

fn on(branch: &str) -> Head {
    Head::Branch(branch.into())
}

/// Puts a script in the place of git. It does nothing when it gets the settings alone.
fn scripted(git: &mut Git, path: PathBuf, text: &str) {
    let settings = git::SETTINGS.len();
    program(&path, &format!("[ $# = {settings} ] && exit\n{text}"));
    git.program = path;
    // Another test that starts a program at this moment can hold the file open for a moment.
    while let Err(why) = git.ask(Path::new("/"), &[]) {
        assert!(why.contains("Text file busy"), "{why}");
    }
}

fn program(path: &Path, script: &str) {
    put(path, format!("#!/bin/sh\n{script}\n"));
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The changes in a folder.
struct Look<'a> {
    repo: &'a Repo,
    folder: PathBuf,
    worktree: Option<&'a Worktree>,
}

impl Look<'_> {
    fn list(&self) -> Changes {
        let list = changes::list(&self.repo.git, &self.folder, self.worktree);
        list.unwrap().unwrap()
    }

    fn diff(&self, file: &ChangedFile) -> (Part, String) {
        let (path, from) = (&file.path, file.from.as_ref());
        changes::diff(&self.repo.git, &self.folder, self.worktree, path, from).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        said(&self.repo.git, &self.folder, args)
    }

    /// As short as it can be: path, what happened, lines added and removed.
    fn rows(&self) -> Vec<String> {
        let row = |f: &ChangedFile| {
            let from = f.from.as_ref().map(|from| format!("{from} -> "));
            let lines = f.lines.map(|l| format!(" +{} -{}", l.added, l.removed));
            let binary = if f.binary { " binary" } else { "" };
            let (from, lines) = (from.unwrap_or_default(), lines.unwrap_or_default());
            format!("{from}{} {:?}{lines}{binary}", f.path, f.kind)
        };
        self.list().files.iter().map(row).collect()
    }

    /// Everything has to be what `git diff` prints against `base`, once it knows of the new files too.
    fn agrees_with_git(&self, base: &str) {
        let files = self.list().files;
        let ours: Vec<_> = files
            .iter()
            .map(|f| (f.path.clone(), self.diff(f).1))
            .collect();
        self.git(&["add", "--intent-to-add", "--all"]);
        let diff = self.git(&["diff", "-M", base]);
        let mut theirs = vec![];
        let mut inside = false;
        for line in diff.split_inclusive('\n') {
            if line.starts_with("diff --git ") {
                inside = false;
            }
            inside |= line.starts_with("@@");
            if inside {
                theirs.push(line);
            }
        }
        let ours: String = ours.into_iter().map(|(_, text)| text).collect();
        assert_eq!(ours, theirs.concat());
        let numbers = self.git(&["diff", "-M", "--numstat", base]);
        let mut total = Changed::default();
        for line in numbers.lines() {
            let mut fields = line.split('\t').map(|n| n.parse().unwrap_or(0));
            total.added += fields.next().unwrap();
            total.removed += fields.next().unwrap();
        }
        let listed = self.list();
        assert_eq!(listed.lines, total);
        assert_eq!(listed.files.len(), numbers.lines().count(), "{numbers}");
    }
}

impl Repo {
    fn look(&self) -> Look<'_> {
        Look {
            repo: self,
            folder: self.at(""),
            worktree: None,
        }
    }

    fn look_into<'a>(&'a self, worktree: &'a Worktree) -> Look<'a> {
        Look {
            repo: self,
            folder: worktree.path.clone().into(),
            worktree: Some(worktree),
        }
    }
}
