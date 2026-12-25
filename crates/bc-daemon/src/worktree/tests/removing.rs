use super::*;

/// Commits all there is in the worktree.
fn commit(repo: &Repo, path: &Path) {
    said(&repo.git, path, &["add", "--all"]);
    said(&repo.git, path, &["commit", "--quiet", "-m", "work"]);
}

#[test]
fn what_is_not_committed_is_in_the_way_and_what_is_ignored_is_not() {
    let repo = Repo::new();
    repo.write(".gitignore", "target\n");
    repo.commit("ignore");
    // What the person set must not hide anything.
    repo.run("", &["config", "status.showUntrackedFiles", "no"]);
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    put(&path.join("target/debug/large"), "build output");
    let refused = |why: &str| {
        assert_eq!(repo.remove(&worktree).unwrap_err(), why);
        assert!(path.join("target/debug/large").exists());
    };
    put(&path.join("file"), "changed\n");
    refused("Some of it is not committed: file.");
    said(&repo.git, path, &["add", "file"]);
    refused("Some of it is not committed: file.");
    for name in ["a\nb", "folder/b", "folder/c", "d", "e"] {
        put(&path.join(name), "");
    }
    refused("Some of it is not committed: file, a b, d and 2 more.");
    commit(&repo, path);
    said(&repo.git, path, &["rm", "--quiet", "--cached", "d"]);
    refused("Some of it is not committed: d, d.");
    said(&repo.git, path, &["reset", "--quiet"]);

    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    assert!(!path.exists());
    assert_eq!(repo.branches(), "master\nx\n");
    assert!(!repo.run("", &["worktree", "list"]).contains("--worktrees"));
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(path.join("folder/c").exists());
    // Somebody was faster, and git knows nothing of it.
    fs::remove_dir_all(path).unwrap();
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    assert!(!repo.run("", &["worktree", "list"]).contains("--worktrees"));
}

#[test]
fn what_git_was_told_not_to_look_at_is_in_the_way() {
    let repo = Repo::new();
    for (name, flag, back) in [
        ("a", "--skip-worktree", "--no-skip-worktree"),
        ("b", "--assume-unchanged", "--no-assume-unchanged"),
    ] {
        let worktree = repo.made(name);
        let path = Path::new(&worktree.path);
        said(&repo.git, path, &["update-index", flag, "file"]);
        put(&path.join("file"), "changed\n");
        assert_eq!(said(&repo.git, path, &["status", "--porcelain"]), "");
        let error = repo.remove(&worktree).unwrap_err();
        let why = "Some of it is hidden from git, so nobody knows if it changed: file.";
        assert_eq!(error, why);
        said(&repo.git, path, &["update-index", back, "file"]);
        said(&repo.git, path, &["checkout", "file"]);
        assert_eq!(repo.remove(&worktree), Ok(name.into()));
    }
    // A sparse checkout leaves files out, and there is nothing to lose in those.
    let worktree = repo.made("c");
    let path = Path::new(&worktree.path);
    said(
        &repo.git,
        path,
        &["sparse-checkout", "set", "--no-cone", "/nothing"],
    );
    assert!(!path.join("file").exists());
    assert_eq!(repo.remove(&worktree), Ok("c".into()));
}

#[test]
fn what_is_half_done_is_in_the_way() {
    half_done(Repo::new());
    // References are no files there.
    if let Some(repo) = with_reftable() {
        half_done(repo);
    }
}

fn half_done(repo: Repo) {
    repo.run("", &["checkout", "--quiet", "-b", "side"]);
    repo.write("file", "one\nside\nthree\n");
    repo.commit("side");
    repo.run("", &["checkout", "--quiet", "master"]);
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    put(&path.join("file"), "one\nmine\nthree\n");
    commit(&repo, path);
    let refused = |what: &str| {
        let error = repo.remove(&worktree).unwrap_err();
        assert_eq!(error, format!("A {what} is not finished there."));
    };
    for (what, step) in [
        ("merge", "merge"),
        ("rebase", "rebase"),
        ("cherry-pick", "cherry-pick"),
    ] {
        stuck(&repo, path, &[step, "side"]);
        refused(what);
        // Also when nothing is in conflict any more.
        said(&repo.git, path, &["checkout", "HEAD", "--", "file"]);
        assert_eq!(said(&repo.git, path, &["status", "--porcelain"]), "");
        refused(what);
        said(&repo.git, path, &[step, "--abort"]);
    }
    let parent = repo.run("", &["rev-parse", "master"]);
    stuck(&repo, path, &["revert", "--no-edit", "side"]);
    refused("revert");
    said(&repo.git, path, &["revert", "--abort"]);
    said(&repo.git, path, &["bisect", "start", "HEAD", parent.trim()]);
    refused("bisect");
    said(&repo.git, path, &["bisect", "reset"]);
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
}

#[test]
fn commits_without_a_branch_are_in_the_way_and_another_branch_is_the_one_to_come_back_to() {
    let repo = Repo::new();
    let worktree = repo.made("x");
    let path = &PathBuf::from(&worktree.path);
    said(&repo.git, path, &["checkout", "--quiet", "--detach"]);
    put(&path.join("work"), "done");
    commit(&repo, path);
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(error, "The last commit there is on no branch.");
    // The agent gave its work a better name.
    said(
        &repo.git,
        path,
        &["checkout", "--quiet", "-b", "better/name"],
    );
    let branch = repo.remove(&worktree).unwrap();
    assert_eq!(branch, "better/name");
    let worktree = Worktree { branch, ..worktree };
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(path.join("work").exists());
    // Without a branch, but on one.
    said(&repo.git, path, &["checkout", "--quiet", "--detach"]);
    assert_eq!(repo.remove(&worktree), Ok("better/name".into()));
}

#[test]
fn a_worktree_that_somebody_locked_stays() {
    let repo = Repo::new();
    let worktree = repo.made("x");
    repo.run(
        "",
        &["worktree", "lock", "--reason", "mine", &worktree.path],
    );
    assert_eq!(
        repo.remove(&worktree).unwrap_err(),
        "Somebody locked this worktree."
    );
    assert!(Path::new(&worktree.path).join("file").exists());
    // Its folder is on a disk that is not there now.
    fs::remove_dir_all(&worktree.path).unwrap();
    let error = make::bring_back(&repo.git, &worktree).unwrap_err();
    assert!(
        error.starts_with("Git says: cannot remove a locked working tree"),
        "{error}"
    );
    let error = repo.remove(&worktree).unwrap_err();
    assert!(
        error.contains("cannot remove a locked working tree"),
        "{error}"
    );
    assert!(repo.run("", &["worktree", "list"]).contains("locked"));
}

#[test]
fn another_worktree_inside_is_in_the_way() {
    let repo = Repo::new();
    repo.write(".gitignore", "helpers\n");
    repo.commit("ignore");
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    said(
        &repo.git,
        path,
        &["worktree", "add", "--quiet", "helpers/one"],
    );
    put(&path.join("helpers/one/new"), "work");
    let error = repo.remove(&worktree).unwrap_err();
    let inside = path.join("helpers/one");
    assert_eq!(
        error,
        format!("Another worktree is inside it: {}.", inside.display())
    );
    assert!(inside.join("new").exists());
    // Git still knows one that somebody deleted.
    fs::remove_dir_all(inside).unwrap();
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
}

#[test]
fn what_cannot_be_deleted_does_not_leave_half_a_worktree() {
    let repo = Repo::new();
    repo.write(".gitignore", "cache\n");
    repo.commit("ignore");
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    put(&path.join("cache/locked"), "");
    let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode));
    mode(&path.join("cache"), 0o555).unwrap();
    let (branch, done) = remove::remove(&repo.git, &worktree);
    assert_eq!(branch.as_deref(), Some("x"));
    let aside = path.with_file_name("x.removed-1");
    let why = format!(
        "The worktree is removed, but some of it is left in {}: ",
        aside.display()
    );
    let error = done.unwrap_err();
    assert!(error.starts_with(&why), "{error}");
    assert!(!path.exists() && aside.join("cache/locked").exists());
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(path.join("file").exists());
    // The next one has another name, and tries again.
    let (branch, done) = remove::remove(&repo.git, &worktree);
    assert_eq!(branch.as_deref(), Some("x"));
    assert!(done.unwrap_err().starts_with(&why));
    assert!(aside.exists() && !path.with_file_name("x.removed-2").exists());
    mode(&aside.join("cache"), 0o755).unwrap();
}

#[test]
fn what_a_daemon_left_that_was_killed_goes_with_the_next_removal() {
    let repo = Repo::new();
    let worktree = repo.made("x");
    let place = Path::new(&worktree.path).parent().unwrap();
    let names = [
        "x.removed-1",
        "x.removed-12",
        "x.removed-",
        "x.removed-by-me",
        "x-2.removed-1",
    ];
    for name in names {
        put(&place.join(name).join("target/large"), "");
    }
    let left = |expected: &[&str]| {
        for name in names {
            assert_eq!(
                place.join(name).exists(),
                expected.contains(&name),
                "{name}"
            );
        }
    };
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    left(&names[2..]);
    // Also when the folder itself is gone already.
    put(&place.join("x.removed-1/target/large"), "");
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    left(&names[2..]);
}

#[test]
fn a_folder_that_git_does_not_let_go_of_is_back_in_its_place() {
    let mut repo = Repo::new();
    let worktree = repo.made("x");
    let refuses = repo.around().join("home/git");
    let script = "case \"$*\" in *'worktree remove'*) echo 'fatal: no.' >&2; exit 128;; esac\nexec git \"$@\"";
    program(&refuses, script);
    repo.git.program = refuses;
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(error, "The worktree could not be removed. Git says: no.");
    assert!(Path::new(&worktree.path).join("file").exists());
    assert_eq!(repo.look_into(&worktree).rows(), [""; 0]);
}

/// "Merge it and delete the branch."
#[test]
fn a_branch_that_is_merged_and_deleted_is_made_again() {
    let repo = Repo::new();
    for gone in [false, true] {
        let worktree = repo.made("x");
        let path = Path::new(&worktree.path);
        put(&path.join("work"), format!("{gone}"));
        commit(&repo, path);
        repo.run("", &["merge", "--quiet", "x"]);
        said(
            &repo.git,
            path,
            &["checkout", "--quiet", "--detach", "master"],
        );
        said(&repo.git, path, &["branch", "-D", "x"]);
        if gone {
            fs::remove_dir_all(path).unwrap();
        }
        assert_eq!(repo.remove(&worktree), Ok("x".into()));
        assert_eq!(repo.branches(), "master\nx\n");
        let back = make::bring_back(&repo.git, &worktree);
        assert_eq!(back, Ok(Some("x".into())));
        assert_eq!(
            fs::read_to_string(path.join("work")).unwrap(),
            format!("{gone}")
        );
        assert_eq!(repo.remove(&worktree), Ok("x".into()));
        repo.run("", &["branch", "-D", "x"]);
    }
}

/// Nobody has them but this repository, and that is enough: the branch stays.
#[test]
fn commits_on_a_branch_that_only_the_agent_knows_stay_with_that_branch() {
    let repo = Repo::new();
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    said(&repo.git, path, &["switch", "--quiet", "-c", "feat/login"]);
    put(&path.join("work"), "done");
    commit(&repo, path);
    let work = said(&repo.git, path, &["rev-parse", "HEAD"]);
    assert_eq!(repo.remove(&worktree), Ok("feat/login".into()));
    assert_eq!(repo.branches(), "feat/login\nmaster\nx\n");
    assert_eq!(repo.run("", &["rev-parse", "feat/login"]), work);
    assert_eq!(
        repo.run("", &["branch", "--contains", work.trim()]),
        "  feat/login\n"
    );
}

#[test]
fn a_folder_that_lost_its_link_to_git_stays() {
    let repo = Repo::new();
    // Around it is a repository that ignores all there is.
    said(&repo.git, &repo.around(), &["init", "--quiet"]);
    put(&repo.around().join(".gitignore"), "*\n");
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    put(&path.join("work"), "");
    fs::remove_file(path.join(".git")).unwrap();
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(
        error,
        format!("{} is there and is no worktree.", path.display())
    );
    assert!(path.join("work").exists());
}

#[test]
fn a_last_commit_without_a_branch_is_not_forgotten_with_its_folder() {
    let repo = Repo::new();
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    said(&repo.git, path, &["checkout", "--quiet", "--detach"]);
    put(&path.join("work"), "done");
    commit(&repo, path);
    fs::remove_dir_all(path).unwrap();
    assert_eq!(
        repo.remove(&worktree).unwrap_err(),
        "The last commit there is on no branch."
    );
    let rows = changes::list(&repo.git, path, Some(&worktree))
        .unwrap()
        .unwrap()
        .files;
    assert_eq!(rows[0].path.to_string(), "work");
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(path.join("work").exists());
    // On another branch it is that branch.
    said(&repo.git, path, &["checkout", "--quiet", "-b", "other"]);
    fs::remove_dir_all(path).unwrap();
    make::bring_back(&repo.git, &worktree).unwrap();
    assert_eq!(
        said(&repo.git, path, &["branch", "--show-current"]),
        "other\n"
    );
    fs::remove_dir_all(path).unwrap();
    assert_eq!(repo.remove(&worktree), Ok("other".into()));
}

const LOOSE: &str = "The submodule lib has commits that are nowhere else.";

#[test]
fn only_a_submodule_with_commits_of_its_own_is_in_the_way() {
    let (repo, _) = with_library();
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    let fetch = || {
        said(
            &repo.git,
            path,
            &["submodule", "--quiet", "update", "--init"],
        )
    };
    // It is empty until somebody asks for it.
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    make::bring_back(&repo.git, &worktree).unwrap();
    // Git never looks into it then.
    put(&path.join("lib/notes"), "nowhere else\n");
    assert_eq!(said(&repo.git, path, &["status", "--porcelain"]), "");
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(error, "Some of it is not committed: lib.");
    fs::remove_file(path.join("lib/notes")).unwrap();
    fetch();
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    assert!(!path.exists());

    make::bring_back(&repo.git, &worktree).unwrap();
    fetch();
    let lib = path.join("lib");
    put(&lib.join("lib"), "for later");
    said(&repo.git, &lib, &["stash", "--quiet"]);
    assert_eq!(repo.remove(&worktree).unwrap_err(), LOOSE);
    said(&repo.git, &lib, &["stash", "drop", "--quiet"]);
    put(&lib.join("untracked"), "");
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(error, "Some of it is not committed: lib.");
    commit(&repo, &lib);
    commit(&repo, path);
    assert_eq!(repo.remove(&worktree).unwrap_err(), LOOSE);
    assert!(lib.join("untracked").exists());

    // The branch can do without it, and its repository is there all the same.
    said(&repo.git, path, &["rm", "--quiet", "-f", "lib"]);
    commit(&repo, path);
    assert!(!lib.exists());
    assert_eq!(repo.remove(&worktree).unwrap_err(), LOOSE);
    let inside = repo.at(".git/worktrees/x/modules/lib");
    let inside = repo
        .git
        .with("GIT_DIR", &inside)
        .with("GIT_WORK_TREE", &inside);
    let push: [git::Arg; 4] = [&"push", &"--quiet", &"origin", &"HEAD:refs/heads/work"];
    inside.get(path, &push).unwrap();
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
}

#[test]
fn a_submodule_in_a_submodule_is_looked_into_too() {
    let (repo, _) = with_library();
    let around = repo.around().join("home/outer");
    let url = format!("file://{}", repo.at("").display());
    repo.run("", &["clone", "--quiet", &url, around.to_str().unwrap()]);
    let outer = format!("file://{}", around.display());
    // A name with a slash is a folder in a folder.
    repo.run("", &["submodule", "--quiet", "add", &outer, "parts/outer"]);
    repo.commit("outer");
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    let fetch = ["submodule", "--quiet", "update", "--init", "--recursive"];
    said(&repo.git, path, &fetch);
    let inner = path.join("parts/outer/lib");
    put(&inner.join("work"), "");
    commit(&repo, &inner);
    let work = said(&repo.git, &inner, &["rev-parse", "HEAD"]);
    said(&repo.git, &inner, &["checkout", "--quiet", "HEAD~1"]);
    said(
        &repo.git,
        &inner,
        &["branch", "--quiet", "work", work.trim()],
    );
    assert_eq!(said(&repo.git, path, &["status", "--porcelain"]), "");
    assert_eq!(repo.remove(&worktree).unwrap_err(), LOOSE);
    said(&repo.git, &inner, &["branch", "-D", "work"]);
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
}

/// The commit that the repository names is on no branch that was fetched, and nothing in it is of the thread.
#[test]
fn a_shallow_submodule_is_not_in_the_way_until_somebody_works_in_it() {
    let (repo, library) = with_library();
    said(
        &repo.git,
        &library,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    repo.run("lib", &["checkout", "--quiet", "HEAD~1"]);
    let shallow = [
        "config",
        "-f",
        ".gitmodules",
        "submodule.lib.shallow",
        "true",
    ];
    repo.run("", &shallow);
    repo.commit("behind");
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    let fetch = ["submodule", "--quiet", "update", "--init"];
    said(&repo.git, path, &fetch);
    let lib = path.join("lib");
    assert!(
        !said(
            &repo.git,
            &lib,
            &["branch", "--remotes", "--contains", "HEAD"]
        )
        .contains("master")
    );
    put(&lib.join("work"), "");
    commit(&repo, &lib);
    commit(&repo, path);
    assert_eq!(repo.remove(&worktree).unwrap_err(), LOOSE);
    said(&repo.git, path, &["reset", "--quiet", "--hard", "HEAD~1"]);
    said(&repo.git, path, &fetch);
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
}
