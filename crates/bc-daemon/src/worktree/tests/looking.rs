use super::*;
use bc_proto::ChangeKind::*;
use bc_proto::Changes;
use std::os::unix::fs::symlink;

const PICTURE: &[u8] = b"\x89PNG\0\x01\x02";

/// One of each, so that a change of every kind can follow.
fn full() -> Repo {
    let repo = Repo::new();
    let long: String = (0..40).map(|n| format!("line {n}\n")).collect();
    let long = long.replace("line 9\n", "\n");
    for name in [
        "changed",
        "staged",
        "both",
        "moved",
        "moved and changed",
        "removed",
    ] {
        repo.write(name, &long);
    }
    repo.write("windows", "one\r\ntwo\r\n");
    repo.write("no end", "one\ntwo");
    repo.write("picture", PICTURE);
    repo.write("script", "true\n");
    repo.write("a file", "that becomes a folder\n");
    repo.write("*[a]?\\", "and this\n");
    repo.write("target of a link", "");
    symlink("target of a link", repo.at("link")).unwrap();
    symlink("target of a link", repo.at("link to file")).unwrap();
    repo.commit("full");
    repo
}

/// Of every kind, in a folder with what `full` has.
fn change(git: &Git, at: &Path) {
    let run = |args: &[&str]| said(git, at, args);
    let edit = |name: &str, from: &str, to: &str| {
        let text = fs::read_to_string(at.join(name)).unwrap();
        assert!(text.contains(from));
        fs::write(at.join(name), text.replace(from, to)).unwrap();
    };
    edit("changed", "line 7\n", "line seven\n");
    edit("staged", "line 7\n", "line seven\nand more\n");
    edit("both", "line 3\n", "line three\n");
    run(&["add", "staged", "both"]);
    edit("both", "line 30\n", "");
    run(&["mv", "moved", "moved here"]);
    fs::create_dir(at.join("folder")).unwrap();
    run(&["mv", "moved and changed", "folder/moved"]);
    edit("folder/moved", "line 11\n", "line eleven\n");
    fs::remove_file(at.join("removed")).unwrap();
    edit("windows", "two\r\n", "zwei\r\n");
    edit("no end", "two", "two\nthree");
    fs::write(at.join("picture"), [PICTURE, b"more"].concat()).unwrap();
    fs::set_permissions(at.join("script"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(at.join("a file")).unwrap();
    put(&at.join("a file/inside"), "of a folder\n");
    fs::remove_file(at.join("*[a]?\\")).unwrap();
    put(&at.join("*[a]?\\/inside"), "of another\n");
    fs::remove_file(at.join("link")).unwrap();
    symlink("nowhere", at.join("link")).unwrap();
    fs::remove_file(at.join("link to file")).unwrap();
    put(&at.join("link to file"), "a file\n");
    put(&at.join("new/deep/file"), "one\ntwo\nthree");
    put(&at.join("new/empty"), "");
    put(&at.join("new/picture"), PICTURE);
    put(&at.join("new/windows"), "one\r\ntwo\r\n");
    symlink("/nowhere", at.join("new/link")).unwrap();
    symlink("deep", at.join("new/link to folder")).unwrap();
    symlink("empty", at.join("new/link to file")).unwrap();
    put(&at.join("-x"), "dash\n");
    put(&at.join("-"), "only a dash\n");
    put(&at.join(":(top)*"), "magic\n");
    put(&at.join("ünï \"q\" 'q'\\"), "quotes\n");
}

const CHANGED: &[&str] = &[
    "*[a]?\\ Deleted +0 -1",
    "*[a]?\\/inside Added +1 -0",
    "- Added +1 -0",
    "-x Added +1 -0",
    ":(top)* Added +1 -0",
    "a file Deleted +0 -1",
    "a file/inside Added +1 -0",
    "both Changed +1 -2",
    "changed Changed +1 -1",
    "moved and changed -> folder/moved Moved +1 -1",
    "link Changed +1 -1",
    "link to file Changed +1 -1",
    "moved -> moved here Moved +0 -0",
    "new/deep/file Added +3 -0",
    "new/empty Added +0 -0",
    "new/link Added +1 -0",
    "new/link to file Added +1 -0",
    "new/link to folder Added +1 -0",
    "new/picture Added binary",
    "new/windows Added +2 -0",
    "no end Changed +2 -1",
    "picture Changed binary",
    "removed Deleted +0 -40",
    "script Mode +0 -0",
    "staged Changed +2 -1",
    "windows Changed +1 -1",
    "ünï \"q\" 'q'\\ Added +1 -0",
];

#[test]
fn every_kind_of_change_in_a_plain_folder() {
    let repo = full();
    change(&repo.git, &repo.at(""));
    let look = repo.look();
    assert_eq!(look.rows(), CHANGED);
    let empty = |name: &str| {
        let list = look.list();
        let file = list
            .files
            .iter()
            .find(|f| f.path.to_string() == name)
            .unwrap();
        let (part, text) = look.diff(file);
        assert_eq!(
            (part.bytes, part.total, text.as_str()),
            (0, 0, ""),
            "{name}"
        );
    };
    for name in [
        "picture",
        "new/picture",
        "new/empty",
        "script",
        "moved here",
    ] {
        empty(name);
    }
    look.agrees_with_git("HEAD");
    // From a folder inside it is the same list.
    let inside = Look {
        folder: repo.at("new/deep"),
        ..repo.look()
    };
    assert_eq!(inside.list(), look.list());
}

#[test]
fn settings_of_the_person_do_not_change_the_answer() {
    let repo = full();
    change(&repo.git, &repo.at(""));
    let expected = repo.look().list();
    let diff = |repo: &Repo| {
        let look = repo.look();
        let files = look.list().files;
        files.iter().map(|f| look.diff(f)).collect::<Vec<_>>()
    };
    let diffs = diff(&repo);
    let broken = repo.around().join("home/broken");
    program(&broken, "exit 3");
    let broken = broken.to_str().unwrap();
    for (name, value) in [
        ("diff.renames", "false"),
        ("diff.external", broken),
        ("diff.broken.command", broken),
        ("diff.broken.textconv", broken),
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.context", "0"),
        ("diff.interHunkContext", "50"),
        ("diff.relative", "true"),
        ("diff.submodule", "log"),
        ("diff.ignoreSubmodules", "all"),
        ("diff.suppressBlankEmpty", "true"),
        ("diff.colorMoved", "zebra"),
        ("diff.wsErrorHighlight", "all"),
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("core.pager", broken),
        ("core.quotePath", "false"),
        ("pager.diff", "true"),
        ("status.showUntrackedFiles", "no"),
    ] {
        repo.run("", &["config", name, value]);
    }
    repo.write(".git/info/attributes", "changed diff=broken\n");
    assert_eq!(repo.look().list(), expected);
    assert_eq!(diff(&repo), diffs);
}

#[test]
fn a_worktree_shows_all_since_it_left_its_base() {
    let repo = full();
    let worktree = repo.made("x");
    let look = repo.look_into(&worktree);
    assert_eq!(look.list(), Changes::default());
    let path = look.folder.as_path();
    put(&path.join("file"), "one\ntwo\nthree\nfour\n");
    put(&path.join("committed"), "a\n");
    look.git(&["add", "--all"]);
    look.git(&["commit", "--quiet", "-m", "work"]);
    put(&path.join("file"), "zero\none\ntwo\nthree\nfour\n");
    put(&path.join("new"), "b\n");
    let rows = [
        "committed Added +1 -0",
        "file Changed +2 -0",
        "new Added +1 -0",
    ];
    assert_eq!(look.rows(), rows);

    // The base goes on without it.
    repo.write("of others", "x\n");
    repo.write("removed", "other\n");
    repo.commit("others");
    assert_eq!(look.rows(), rows);
    // Then it goes on from there.
    look.git(&["stash", "--quiet", "--include-untracked"]);
    look.git(&["rebase", "--quiet", "master"]);
    look.git(&["stash", "pop", "--quiet"]);
    assert!(path.join("of others").exists());
    assert_eq!(look.rows(), rows);
    // Or it takes the base in.
    repo.write("of others", "x\ny\n");
    repo.commit("more of others");
    look.git(&["add", "--all"]);
    look.git(&["commit", "--quiet", "-m", "all"]);
    look.git(&["merge", "--quiet", "--no-edit", "master"]);
    assert_eq!(look.rows(), rows);

    // Another branch, and then none: what counts is the commit that it began at.
    repo.run("", &["checkout", "--quiet", "--detach"]);
    repo.run("", &["branch", "-D", "master"]);
    let rows = [
        "committed Added +1 -0",
        "file Changed +2 -0",
        "new Added +1 -0",
        "of others Added +2 -0",
        "removed Changed +1 -40",
    ];
    assert_eq!(look.rows(), rows);
    look.agrees_with_git(&worktree.base);
}

#[test]
fn every_kind_of_change_in_a_worktree_committed_or_not() {
    let repo = full();
    let worktree = repo.made("x");
    let look = repo.look_into(&worktree);
    change(&repo.git, &look.folder);
    assert_eq!(look.rows(), CHANGED);
    look.agrees_with_git(&worktree.base);
    let list = look.list();
    let diffs: Vec<_> = list.files.iter().map(|f| look.diff(f)).collect();
    look.git(&["add", "--all"]);
    look.git(&["commit", "--quiet", "-m", "all"]);
    assert_eq!(look.list(), list);
    // And when only its branch is left.
    assert_eq!(repo.remove(&worktree), Ok("x".into()));
    assert_eq!(look.list(), list);
    let left: Vec<_> = list.files.iter().map(|f| look.diff(f)).collect();
    assert_eq!(left, diffs);
    repo.run("", &["branch", "-D", "x"]);
    let error = changes::list(&repo.git, &look.folder, Some(&worktree)).unwrap_err();
    assert_eq!(
        error,
        "The worktree of this thread is gone, and so is its branch x."
    );
}

#[test]
fn what_two_sides_changed_is_a_conflict_until_somebody_decides() {
    let repo = Repo::new();
    for name in ["mine is gone", "theirs is gone"] {
        repo.write(name, "base\n");
    }
    repo.commit("base");
    repo.run("", &["checkout", "--quiet", "-b", "side"]);
    repo.write("file", "one\nside\nthree\n");
    repo.write("only there", "x\n");
    repo.write("mine is gone", "side\n");
    fs::remove_file(repo.at("theirs is gone")).unwrap();
    repo.commit("side");
    repo.run("", &["checkout", "--quiet", "master"]);
    let worktree = repo.made("x");
    let look = repo.look_into(&worktree);
    put(&look.folder.join("file"), "one\nmine\nthree\n");
    put(&look.folder.join("theirs is gone"), "mine\n");
    fs::remove_file(look.folder.join("mine is gone")).unwrap();
    look.git(&["add", "--all"]);
    look.git(&["commit", "--quiet", "-m", "mine"]);
    stuck(&repo, &look.folder, &["merge", "side"]);
    let conflict = [
        "file Conflict +5 -1",
        "mine is gone Conflict +1 -1",
        "only there Added +1 -0",
        "theirs is gone Conflict +1 -1",
    ];
    assert_eq!(look.rows(), conflict);
    let file = &look.list().files[0];
    let text = "@@ -1,3 +1,7 @@\n one\n-two\n+<<<<<<< HEAD\n+mine\n+=======\n+side\n+>>>>>>> side\n three\n";
    assert_eq!(look.diff(file).1, text);
    look.git(&["merge", "--abort"]);

    // Git calls the two sides by other names, and the first is what the rebase stands on.
    stuck(&repo, &look.folder, &["rebase", "side"]);
    assert_eq!(look.rows(), conflict);
    let gone = &look.list().files[1];
    assert_eq!(look.diff(gone).1, "@@ -1 +1 @@\n-base\n+side\n");
    look.git(&["rebase", "--abort"]);

    // Of a plain folder the last commit is the base, and a file can be in conflict that is just like it.
    repo.write("mine is gone", "base again\n");
    repo.commit("master");
    let look = repo.look();
    stuck(&repo, &look.folder, &["merge", "x"]);
    let rows = look.rows();
    assert!(
        rows.contains(&"mine is gone Conflict +0 -0".into()),
        "{rows:?}"
    );
}

#[test]
fn a_mode_alone_is_not_a_change_of_what_is_in_a_file() {
    let repo = Repo::new();
    repo.write("same", PICTURE);
    repo.write("staged", PICTURE);
    repo.write("other", PICTURE);
    repo.commit("pictures");
    for name in ["file", "same", "staged", "other"] {
        fs::set_permissions(repo.at(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    repo.run("", &["add", "staged"]);
    fs::write(repo.at("other"), [PICTURE, b"x"].concat()).unwrap();
    let rows = [
        "file Mode +0 -0",
        "other Changed binary",
        "same Mode binary",
        "staged Mode binary",
    ];
    assert_eq!(repo.look().rows(), rows);
}

#[test]
fn repositories_inside_are_one_row_each() {
    let repo = Repo::new();
    let library = repo.around().join("home/library");
    fs::create_dir(&library).unwrap();
    said(&repo.git, &library, &["init", "--quiet"]);
    put(&library.join("lib"), "");
    said(&repo.git, &library, &["add", "--all"]);
    said(&repo.git, &library, &["commit", "--quiet", "-m", "one"]);
    let add = |name| {
        let add = [
            "submodule",
            "--quiet",
            "add",
            library.to_str().unwrap(),
            name,
        ];
        repo.run("", &add);
    };
    add("lib");
    repo.commit("lib");
    add("second");
    put(&repo.at("lib/lib"), "changed inside\n");
    let nested = repo.at("nested");
    said(&repo.git, &repo.at(""), &["init", "--quiet", "nested"]);
    put(&nested.join("file"), "");
    // An option that hides them must not.
    repo.run("", &["config", "submodule.lib.ignore", "all"]);
    let look = repo.look();
    let rows = look.rows();
    assert_eq!(
        rows[1..],
        [
            "lib Submodule +0 -0",
            "nested/ Submodule",
            "second Submodule +1 -0"
        ]
    );
    let files = look.list().files;
    let [inside, nested, new] = [1, 2, 3].map(|at| look.diff(&files[at]).1);
    assert!(
        inside.starts_with("@@ -1 +1 @@\n-Subproject commit "),
        "{inside}"
    );
    assert!(inside.ends_with("-dirty\n"), "{inside}");
    assert_eq!(nested, "");
    assert!(
        new.starts_with("@@ -0,0 +1 @@\n+Subproject commit "),
        "{new}"
    );
    repo.run("", &["commit", "--quiet", "-m", "second"]);
    fs::remove_dir_all(repo.at("lib")).unwrap();
    let gone = &look.list().files[0];
    assert_eq!(
        (gone.path.to_string(), gone.kind),
        ("lib".into(), Submodule)
    );
    assert!(
        look.diff(gone)
            .1
            .starts_with("@@ -1 +0,0 @@\n-Subproject commit ")
    );
}

#[test]
fn before_the_first_commit_everything_is_new() {
    let repo = Repo::empty();
    assert_eq!(repo.look().list(), Changes::default());
    repo.write("staged", "one\n");
    repo.run("", &["add", "staged"]);
    repo.write("new", "one\ntwo\n");
    let look = repo.look();
    assert_eq!(look.rows(), ["new Added +2 -0", "staged Added +1 -0"]);
    let files = look.list().files;
    assert_eq!(look.diff(&files[1]).1, "@@ -0,0 +1 @@\n+one\n");
}

#[test]
fn a_folder_without_a_repository_is_no_error() {
    let repo = Repo::new();
    let home = repo.around().join("home");
    assert_eq!(changes::list(&repo.git, &home, None), Ok(None));
    assert_eq!(changes::list(&repo.git, &repo.at(".git"), None), Ok(None));
    let error = changes::list(&repo.git, &home.join("gone"), None).unwrap_err();
    assert_eq!(
        error,
        format!("The folder {} is gone.", home.join("gone").display())
    );
    let error = changes::diff(&repo.git, &home, None, &FilePath::Text("x".into()), None);
    assert_eq!(
        error.unwrap_err(),
        "The folder is in no git repository any more."
    );
}

#[test]
fn a_file_outside_or_one_that_did_not_change_has_no_diff() {
    let repo = Repo::new();
    repo.write(".gitignore", "secret\n");
    repo.commit("ignore");
    repo.write("secret", "x\n");
    let look = |path: &str| {
        let path = FilePath::Text(path.into());
        changes::diff(&repo.git, &repo.at(""), None, &path, None)
    };
    for path in ["file", "gone", "secret", "", ".", "*"] {
        assert_eq!(
            look(path).map(|(_, text)| text),
            Ok(String::new()),
            "{path}"
        );
    }
    for path in ["../home/.gitconfig", "/etc/passwd"] {
        assert!(
            look(path).unwrap_err().contains("outside repository"),
            "{path}"
        );
    }
}

#[test]
fn a_file_can_move_into_a_folder_of_its_own_name() {
    let repo = full();
    repo.run("", &["mv", "moved", "elsewhere"]);
    fs::create_dir(repo.at("moved")).unwrap();
    repo.run("", &["mv", "elsewhere", "moved/here"]);
    repo.write("moved/other", "new\n");
    let long = fs::read_to_string(repo.at("moved/here")).unwrap();
    repo.write("moved/here", long.replace("line 7\n", "line seven\n"));
    let look = repo.look();
    let rows = ["moved -> moved/here Moved +1 -1", "moved/other Added +1 -0"];
    assert_eq!(look.rows(), rows);
    look.agrees_with_git("HEAD");
}

#[test]
fn a_file_that_git_let_go_of_and_somebody_wrote_again_has_both_sides() {
    let repo = Repo::new();
    repo.run("", &["rm", "--quiet", "file"]);
    let look = repo.look();
    assert_eq!(look.rows(), ["file Deleted +0 -3"]);
    repo.write("file", "again\n");
    assert_eq!(look.rows(), ["file Changed +1 -3"]);
    let (_, text) = look.diff(&look.list().files[0]);
    assert_eq!(
        text,
        "@@ -1,3 +0,0 @@\n-one\n-two\n-three\n@@ -0,0 +1 @@\n+again\n"
    );
}
