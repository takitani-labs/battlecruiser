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
    let repo = Repo::new();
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
    // The next one has another name.
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    mode(&aside.join("cache"), 0o755).unwrap();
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

#[test]
fn only_a_submodule_with_commits_of_its_own_is_in_the_way() {
    let repo = Repo::new();
    let library = repo.around().join("home/library");
    fs::create_dir(&library).unwrap();
    said(&repo.git, &library, &["init", "--quiet"]);
    put(&library.join("lib"), "");
    commit(&repo, &library);
    repo.run(
        "",
        &[
            "submodule",
            "--quiet",
            "add",
            library.to_str().unwrap(),
            "lib",
        ],
    );
    repo.commit("submodule");
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    // It is empty until somebody asks for it.
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    make::bring_back(&repo.git, &worktree).unwrap();
    said(
        &repo.git,
        path,
        &["submodule", "--quiet", "update", "--init"],
    );
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    assert!(!path.exists());

    make::bring_back(&repo.git, &worktree).unwrap();
    said(
        &repo.git,
        path,
        &["submodule", "--quiet", "update", "--init"],
    );
    let lib = path.join("lib");
    put(&lib.join("lib"), "for later");
    said(&repo.git, &lib, &["stash", "--quiet"]);
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(
        error,
        "The submodule lib has commits that are nowhere else."
    );
    said(&repo.git, &lib, &["stash", "drop", "--quiet"]);
    put(&lib.join("untracked"), "");
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(error, "Some of it is not committed: lib.");
    commit(&repo, &lib);
    said(
        &repo.git,
        path,
        &["commit", "--quiet", "--all", "-m", "newer"],
    );
    let error = repo.remove(&worktree).unwrap_err();
    assert_eq!(
        error,
        "The submodule lib has commits that are nowhere else."
    );
    assert!(lib.join("untracked").exists());
}
