use super::*;

fn gone(repo: &Repo, before: &str) {
    assert_eq!(repo.branches(), before);
    assert_eq!(repo.beside(), [""; 0]);
    // Git can leave the folder itself, or one with nothing in it.
    let left = fs::read_dir(repo.at(".git/worktrees"));
    for left in left.into_iter().flatten() {
        fs::remove_dir(left.unwrap().path()).unwrap();
    }
}

#[test]
fn a_worktree_lies_beside_its_repository_and_starts_from_what_is_checked_out() {
    let repo = Repo::new();
    repo.write("file", "not committed\n");
    repo.write("untracked", "");
    let (folder, worktree) = repo.make("Arruma o login do pórtal").unwrap();
    let path = repo
        .around()
        .join("repo--worktrees/arruma-o-login-do-portal");
    assert_eq!(Path::new(&folder), path);
    let base = repo.run("", &["rev-parse", "HEAD"]).trim().to_owned();
    let expected = Worktree {
        repository: repo.at("").to_str().unwrap().trim_end_matches('/').into(),
        path: folder,
        head: on("arruma-o-login-do-portal"),
        base,
        base_branch: Some("master".into()),
        removed: false,
    };
    assert_eq!(worktree, expected);
    assert_eq!(
        fs::read_to_string(path.join("file")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert!(!path.join("untracked").exists());
    assert_eq!(
        fs::read_to_string(repo.at("file")).unwrap(),
        "not committed\n"
    );
    let status = said(&repo.git, &path, &["status", "--porcelain", "--branch"]);
    assert_eq!(status, "## arruma-o-login-do-portal\n");
}

#[test]
fn the_short_folder_is_taken_when_it_is_there() {
    let repo = Repo::new();
    put(&repo.around().join("repo-wt"), "a file does not count");
    assert!(repo.made("a").path.ends_with("/repo--worktrees/a"));
    fs::remove_file(repo.around().join("repo-wt")).unwrap();
    fs::create_dir(repo.around().join("repo-wt")).unwrap();
    assert!(repo.made("b").path.ends_with("/repo-wt/b"));
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let repo = Repo::new();
    let next = |taken: &[String]| {
        let made = make::make(&repo.git, &repo.at(""), "Fix it", taken);
        made.unwrap().1.branch().to_owned()
    };
    repo.run("", &["branch", "fix-it"]);
    assert_eq!(next(&[]), "fix-it-2");
    fs::create_dir(repo.around().join("repo--worktrees/fix-it-3")).unwrap();
    assert_eq!(next(&[]), "fix-it-4");
    // Git could not create `fix-it-5` beside it.
    repo.run("", &["branch", "fix-it-5/part"]);
    // The next message of its thread needs that folder.
    let other = repo.around().join("repo--worktrees/fix-it-6");
    assert_eq!(next(&[other.to_str().unwrap().into()]), "fix-it-7");
    // Only a branch takes a name.
    repo.run("", &["tag", "fix-it-6", "HEAD"]);
    repo.commit("second");
    assert_eq!(next(&[]), "fix-it-6");
    let made = repo.around().join("repo--worktrees/fix-it-6");
    let heads = said(
        &repo.git,
        &made,
        &["rev-parse", "HEAD", "refs/heads/master"],
    );
    let (own, master) = heads.trim().split_once('\n').unwrap();
    assert_eq!(own, master);
}

/// It could not be pushed under that name.
#[test]
fn a_name_that_only_the_remote_has_is_taken() {
    let repo = Repo::new();
    for name in ["fix-login", "fix-other/part"] {
        let name = format!("refs/remotes/origin/{name}");
        repo.run("", &["update-ref", &name, "HEAD"]);
    }
    assert_eq!(repo.made("fix login").branch(), "fix-login-2");
    assert_eq!(repo.made("fix other").branch(), "fix-other-2");
    assert_eq!(repo.made("origin").branch(), "origin");
}

#[test]
fn a_branch_that_somebody_makes_in_between_takes_its_name() {
    let mut repo = Repo::new();
    repo.scripted("case \"$*\" in *'switch '*' x') git branch x HEAD;; esac\nexec git \"$@\"");
    let worktree = repo.made("x");
    assert_eq!(worktree.branch(), "x-2");
    assert!(worktree.path.ends_with("/repo--worktrees/x-2"));
    assert_eq!(repo.branches(), "master\nx\nx-2\n");
    assert_eq!(repo.beside(), ["repo--worktrees"]);
    assert!(!repo.around().join("repo--worktrees/x").exists());
}

/// It keeps all branches in one file, and each start has to lock that.
#[test]
fn somebody_who_holds_the_branches_for_a_moment_is_waited_for() {
    let Some(mut repo) = with_reftable() else {
        return;
    };
    let lock = repo.at(".git/reftable/tables.list.lock");
    let script = format!(
        "case \"$*\" in *'switch '*) : > '{0}'; (sleep 0.5; rm '{0}') > /dev/null 2>&1 & ;; esac\n\
         exec git \"$@\"",
        lock.display()
    );
    repo.scripted(&script);
    assert_eq!(repo.made("x").branch(), "x");
}

#[test]
fn many_can_start_at_once_with_the_same_title() {
    let repo = Repo::new();
    let names = std::thread::scope(|scope| {
        let starts: Vec<_> = (0..8).map(|_| scope.spawn(|| repo.made("same"))).collect();
        let mut names: Vec<_> = starts
            .into_iter()
            .map(|s| s.join().unwrap().branch().to_owned())
            .collect();
        names.sort();
        names
    });
    let mut unique = names.clone();
    unique.dedup();
    assert_eq!(unique.len(), 8, "{names:?}");
    for name in names {
        let path = repo.around().join("repo--worktrees").join(&name);
        assert_eq!(
            said(&repo.git, &path, &["branch", "--show-current"]).trim(),
            name
        );
        assert_eq!(said(&repo.git, &path, &["status", "--porcelain"]), "");
    }
}

#[test]
fn a_worktree_of_a_worktree_belongs_to_the_repository_and_starts_from_the_worktree() {
    let repo = Repo::new();
    let first = repo.made("first");
    let at = Path::new(&first.path);
    put(&at.join("more"), "");
    said(&repo.git, at, &["add", "more"]);
    said(&repo.git, at, &["commit", "--quiet", "-m", "more"]);
    let (_, second) = make::make(&repo.git, at, "second", &[]).unwrap();
    assert_eq!(second.repository, first.repository);
    assert!(second.path.ends_with("/repo--worktrees/second"));
    assert_eq!(second.base_branch.as_deref(), Some("first"));
    assert_ne!(second.base, first.base);
    assert!(Path::new(&second.path).join("more").exists());
}

#[test]
fn a_bare_repository_with_worktrees_works_too() {
    let repo = Repo::new();
    repo.run("..", &["clone", "--quiet", "--bare", "repo", "bare.git"]);
    repo.run(
        "../bare.git",
        &["worktree", "add", "--quiet", "../checked-out", "master"],
    );
    let project = repo.around().join("checked-out");
    let (_, worktree) = make::make(&repo.git, &project, "x", &[]).unwrap();
    assert!(worktree.repository.ends_with("/bare.git"), "{worktree:?}");
    assert!(worktree.path.ends_with("/bare.git--worktrees/x"));
}

#[test]
fn a_project_inside_the_repository_is_in_the_same_place_in_the_worktree() {
    let repo = Repo::new();
    let inside = "a folder/maçã";
    repo.write(format!("{inside}/file"), "");
    repo.commit("inside");
    let (folder, worktree) = make::make(&repo.git, &repo.at(inside), "x", &[]).unwrap();
    let path = repo.around().join("repo--worktrees/x");
    assert_eq!(Path::new(&worktree.path), path);
    assert_eq!(folder, path.join(inside).to_str().unwrap());
    assert!(Path::new(&folder).join("file").exists());

    // Nothing of this one is committed, so the thread would have nowhere to work.
    let branches = repo.branches();
    repo.write("new/file", "");
    let can = |folder| make::can(&repo.git, &repo.at(folder));
    assert_eq!(
        [can(""), can(inside), can("new")],
        [Ok(true), Ok(true), Ok(false)]
    );
    let error = make::make(&repo.git, &repo.at("new"), "y", &[]).unwrap_err();
    let why = "The folder new/ is not in the last commit, so it would not be in the worktree.";
    assert_eq!(error, why);
    assert_eq!(repo.branches(), branches);
    assert!(!repo.around().join("repo--worktrees/y").exists());
}

#[test]
fn a_path_can_have_spaces_accents_and_dashes() {
    let repo = Repo::new();
    let odd = repo.around().join("-minha pasta/é 'aqui'\"$x");
    fs::create_dir(odd.parent().unwrap()).unwrap();
    fs::rename(repo.at(""), &odd).unwrap();
    let (folder, worktree) = make::make(&repo.git, &odd, "x", &[]).unwrap();
    let beside = odd.parent().unwrap().join("é 'aqui'\"$x--worktrees/x");
    assert_eq!(Path::new(&folder), beside);
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    assert!(!beside.exists());
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(beside.join("file").exists());
}

#[test]
fn a_detached_head_is_a_start_without_a_branch() {
    let repo = Repo::new();
    repo.run("", &["checkout", "--quiet", "--detach"]);
    let worktree = repo.made("x");
    assert_eq!(worktree.base_branch, None);
    assert_eq!(worktree.base, repo.run("", &["rev-parse", "master"]).trim());
}

#[test]
fn where_there_is_nothing_to_start_from_a_sentence_says_so() {
    let repo = Repo::empty();
    assert_eq!(
        repo.make("x").unwrap_err(),
        "This repository has no commit yet, and a worktree has to start from one."
    );
    gone(&repo, "");
    let home = repo.around().join("home");
    let can = |folder: &Path| make::can(&repo.git, folder);
    assert_eq!([can(&repo.at("")), can(&home)], [Ok(false), Ok(false)]);
    let error = make::make(&repo.git, &home, "x", &[]).unwrap_err();
    let why = "is in no git repository, so it can't have a worktree.";
    assert_eq!(error, format!("{} {why}", home.display()));
    let nowhere = home.join("nowhere");
    let error = make::make(&repo.git, &nowhere, "x", &[]).unwrap_err();
    assert_eq!(error, format!("The folder {} is gone.", nowhere.display()));
    let git = Git {
        program: "/nowhere/git".into(),
        ..repo.git
    };
    let error = make::make(&git, &home, "x", &[]).unwrap_err();
    assert_eq!(error, "Git is not installed.");
}

#[test]
fn what_fails_half_way_leaves_nothing() {
    let repo = Repo::new();
    // The files can't be written, and git says so only after it has created the folder and the branch is there.
    repo.run("", &["config", "filter.broken.smudge", "false"]);
    repo.run("", &["config", "filter.broken.required", "true"]);
    repo.write(".git/info/attributes", "file filter=broken\n");
    let error = repo.make("x").unwrap_err();
    let why = "The worktree could not be created. Git says: external filter 'false' failed. \
        file: smudge filter broken failed.";
    assert_eq!(error, why);
    gone(&repo, "master\n");
    // The person's own folder stays.
    fs::create_dir(repo.around().join("repo-wt")).unwrap();
    repo.make("x").unwrap_err();
    assert_eq!(repo.beside(), ["repo-wt"]);
    fs::remove_dir(repo.around().join("repo-wt")).unwrap();
    fs::remove_file(repo.at(".git/info/attributes")).unwrap();

    // A lock of the refs stops the branch, and the reason is not that its name is taken.
    fs::create_dir_all(repo.at(".git/refs/heads")).unwrap();
    let locked = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(repo.at(".git/refs/heads"), mode).unwrap();
    };
    locked(0o500);
    let error = repo.make("x").unwrap_err();
    locked(0o700);
    assert!(
        error.starts_with("The branch x could not be created. Git says: "),
        "{error}"
    );
    assert!(error.contains("Permission denied"), "{error}");
    gone(&repo, "master\n");

    // The folder beside the repository can't be created.
    let around = repo.around();
    let mode = |mode| fs::set_permissions(&around, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let error = repo.make("x").unwrap_err();
    mode(0o700);
    assert!(
        error.ends_with("x could not be created: Permission denied (os error 13)."),
        "{error}"
    );
    gone(&repo, "master\n");
}

#[test]
fn a_git_that_is_killed_while_it_writes_leaves_nothing() {
    let mut repo = Repo::new();
    repo.run("", &["config", "filter.slow.smudge", "sleep 1000"]);
    repo.write(".git/info/attributes", "file filter=slow\n");
    repo.git.work = Duration::from_millis(400);
    let error = repo.make("x").unwrap_err();
    assert!(
        error.ends_with("Git did not finish within 0 seconds."),
        "{error}"
    );
    gone(&repo, "master\n");
}

#[test]
fn nothing_that_the_repository_configures_runs() {
    let repo = Repo::new();
    let ran = repo.around().join("home/ran");
    let script = format!("echo \"$0\" >> '{}'", ran.display());
    for hook in [
        "post-checkout",
        "reference-transaction",
        "post-index-change",
    ] {
        program(&repo.at(format!(".git/hooks/{hook}")), &script);
        let [command, event] = ["command", "event"].map(|key| format!("hook.own-{hook}.{key}"));
        repo.run("", &["config", &command, &script]);
        repo.run("", &["config", &event, hook]);
    }
    let watch = repo.around().join("home/watch");
    program(&watch, &script);
    repo.run("", &["config", "core.fsmonitor", watch.to_str().unwrap()]);
    let _ = fs::remove_file(&ran);
    let worktree = repo.made("x");
    let folder = Path::new(&worktree.path);
    changes::list(&repo.git, folder, Some(&worktree)).unwrap();
    repo.remove(&worktree).unwrap();
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(!ran.exists(), "{}", fs::read_to_string(&ran).unwrap());
    // They do run for the person.
    repo.run("", &["checkout", "--quiet", "-b", "other"]);
    assert!(ran.exists());
}

#[test]
fn a_folder_that_is_gone_comes_back_from_its_branch() {
    let repo = Repo::new();
    let worktree = repo.made("x");
    let path = Path::new(&worktree.path);
    put(&path.join("work"), "done");
    said(&repo.git, path, &["add", "work"]);
    said(&repo.git, path, &["commit", "--quiet", "-m", "work"]);
    // Git still has it on its list then.
    fs::remove_dir_all(path).unwrap();
    make::bring_back(&repo.git, &worktree).unwrap();
    assert_eq!(fs::read_to_string(path.join("work")).unwrap(), "done");
    assert_eq!(
        said(&repo.git, path, &["status", "--porcelain", "--branch"]),
        "## x\n"
    );
    fs::remove_dir_all(path).unwrap();
    fs::create_dir(path).unwrap();
    make::bring_back(&repo.git, &worktree).unwrap();
    assert!(path.join("work").exists());

    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    put(&path.join("in the way"), "");
    let error = make::bring_back(&repo.git, &worktree).unwrap_err();
    assert_eq!(
        error,
        format!("{} is there and is no worktree.", path.display())
    );
    assert!(path.join("in the way").exists());
    fs::remove_dir_all(path).unwrap();

    repo.run("", &["checkout", "--quiet", "x"]);
    let error = make::bring_back(&repo.git, &worktree).unwrap_err();
    let why = "The worktree could not be created. Git says: 'x' is already ";
    assert!(error.starts_with(why), "{error}");
    assert!(!path.exists());

    repo.run("", &["checkout", "--quiet", "master"]);
    repo.run("", &["branch", "-D", "x"]);
    repo.run("", &["update-ref", "-d", "refs/battlecruiser/x"]);
    let why = "The worktree of this thread is gone, and so is its branch x.";
    assert_eq!(make::bring_back(&repo.git, &worktree).unwrap_err(), why);
    assert!(!path.exists());
    fs::rename(repo.at(""), repo.around().join("moved")).unwrap();
    assert_eq!(make::bring_back(&repo.git, &worktree).unwrap_err(), why);
}

#[test]
fn a_folder_that_git_did_not_finish_is_made_again() {
    for relative in ["false", "true"] {
        let repo = Repo::new();
        repo.run("", &["config", "worktree.useRelativePaths", relative]);
        let worktree = repo.made("x");
        // As a power cut leaves it.
        let path = Path::new(&worktree.path);
        fs::remove_file(path.join("file")).unwrap();
        put(&repo.at(".git/worktrees/x/locked"), "initializing\n");
        make::bring_back(&repo.git, &worktree).unwrap();
        assert!(path.join("file").exists());
        let status = said(&repo.git, path, &["status", "--porcelain", "--branch"]);
        assert_eq!(status, "## x\n");
        assert_eq!(repo.remove(&worktree), Ok("x".into()));
    }
}

#[test]
fn a_folder_that_somebody_can_still_want_back_keeps_its_name() {
    let repo = Repo::new();
    let mine = repo.around().join("repo--worktrees/fix-it");
    let mine = mine.to_str().unwrap();
    repo.run("", &["worktree", "add", "--quiet", "--detach", mine]);
    fs::remove_dir_all(mine).unwrap();
    assert_eq!(repo.made("fix it").branch(), "fix-it-2");
    assert!(repo.run("", &["worktree", "list"]).contains(mine));
}
