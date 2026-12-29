use super::*;
use std::process::Command;
use std::time::{Duration, SystemTime};

struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    /// A person with a repository, where a thread works in the folder `repo/app`.
    fn new() -> Self {
        let place = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(place.at("repo/app")).unwrap();
        place.git(&["init", "--quiet"]);
        place
    }

    fn git(&self, args: &[&str]) {
        let made = Command::new("git")
            .args(args)
            .current_dir(self.at("repo"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .status();
        assert!(made.is_ok_and(|s| s.success()), "{args:?}");
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(path)
    }

    fn write(&self, path: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, path.to_str().unwrap()).unwrap();
    }

    fn read(&self, path: &str, beside: Option<&str>, touched: &[&str]) -> Result<Reply, CallError> {
        let wanted = Wanted {
            find: false,
            path: path.into(),
            beside: beside.map(|path| self.at(path).to_str().unwrap().into()),
            folder: self.at("repo/app").to_str().unwrap().into(),
            touched: touched.iter().map(|at| (*at).into()).collect(),
            others: vec!["~/brain".into(), "old".into()],
        };
        read(&Git::new(), Some(self.at("")), &wanted)
    }

    /// Every file here says where it is.
    #[track_caller]
    fn finds(&self, path: &str, beside: Option<&str>, touched: &[&str], there: &str) {
        let there = self.at(there).to_str().unwrap().to_string();
        let file = Reply::File {
            path: there.clone(),
            text: there,
        };
        assert_eq!(self.read(path, beside, touched), Ok(file));
    }

    #[track_caller]
    fn says(&self, path: &str, touched: &[&str], why: &str) {
        let why = why.replace("HERE", self.at("repo/app").to_str().unwrap());
        assert_eq!(self.read(path, None, touched).unwrap_err().message, why);
    }
}

#[test]
fn a_whole_path_is_that_file_or_none() {
    let p = Place::new();
    p.write("notes/plan.md");
    p.write("repo/app/plan.md");
    p.finds(
        p.at("notes/plan.md").to_str().unwrap(),
        None,
        &[],
        "notes/plan.md",
    );
    p.finds("~/notes/plan.md", None, &[], "notes/plan.md");
    p.says("~/plan.md", &["~/notes"], "There is no ~/plan.md.");
    p.write("main.rs");
    p.finds("main.rs", None, &["~"], "main.rs");
}

#[test]
fn the_nearest_file_with_the_name_is_meant() {
    let p = Place::new();
    p.says(
        "plan.md",
        &["~/notes", "docs"],
        "There is no plan.md in HERE.",
    );
    p.write("repo/other/deep/plan.md");
    p.finds(
        "plan.md",
        None,
        &["~/notes", "docs"],
        "repo/other/deep/plan.md",
    );
    p.write("repo/app/docs/plan.md");
    p.finds(
        "plan.md",
        None,
        &["~/notes", "docs"],
        "repo/app/docs/plan.md",
    );
    p.write("notes/plan.md");
    p.finds("plan.md", None, &["~/notes", "docs"], "notes/plan.md");
    p.write("repo/app/plan.md");
    p.finds("plan.md", None, &["~/notes", "docs"], "repo/app/plan.md");
    p.finds(
        "plan.md",
        Some("repo/app/docs/index.md"),
        &[],
        "repo/app/docs/plan.md",
    );
    p.finds(
        "../plan.md",
        Some("repo/app/docs/index.md"),
        &[],
        "repo/app/plan.md",
    );
}

#[test]
fn the_folders_in_a_path_count() {
    let p = Place::new();
    p.write("repo/one/docs/plan.md");
    p.write("notes/plan.md");
    p.write("repo/one/mydocs/plan.md");
    p.finds("docs/plan.md", None, &["~/notes"], "repo/one/docs/plan.md");
    p.finds(
        "./docs/plan.md",
        None,
        &["~/notes"],
        "repo/one/docs/plan.md",
    );
    p.says(
        "more/plan.md",
        &["~/notes"],
        "There is no more/plan.md in HERE.",
    );
}

#[test]
fn it_can_be_beside_other_documents_of_the_agents() {
    let p = Place::new();
    p.write("brain/plan.md");
    p.write("repo/app/old/plan.md");
    p.write("brain/drafts/notes.md");
    p.finds("drafts/notes.md", None, &[], "brain/drafts/notes.md");
    p.finds("brain/plan.md", None, &[], "brain/plan.md");
    // One of the project is more likely.
    p.finds("plan.md", None, &[], "repo/app/old/plan.md");
    fs::remove_dir_all(p.at("repo/app/old")).unwrap();
    p.finds("plan.md", None, &[], "brain/plan.md");
}

#[test]
fn of_several_in_the_repository_it_is_the_one_that_changed_last() {
    let p = Place::new();
    let paths = ["repo/a/plan.md", "repo/b/plan.md", "repo/c/plan.md"];
    for (path, age) in paths.into_iter().zip([20, 10, 30]) {
        p.write(path);
        let at = SystemTime::now() - Duration::from_secs(age);
        File::options()
            .write(true)
            .open(p.at(path))
            .unwrap()
            .set_modified(at)
            .unwrap();
    }
    p.finds("plan.md", None, &[], "repo/b/plan.md");
}

#[test]
fn other_worktrees_only_count_for_the_same_path() -> std::io::Result<()> {
    let p = Place::new();
    let me = ["-c", "user.name=Me", "-c", "user.email=me@example.com"];
    p.git(
        &[
            &me[..],
            &["commit", "--quiet", "--allow-empty", "-m", "first"],
        ]
        .concat(),
    );
    for tree in ["../one", "../two"] {
        p.git(&["worktree", "add", "--quiet", "--detach", tree]);
    }
    p.write("one/src/a.rs");
    p.write("two/src/a.rs");
    File::options()
        .write(true)
        .open(p.at("two/src/a.rs"))?
        .set_modified(SystemTime::now() - Duration::from_secs(60))?;
    p.finds("src/a.rs", None, &[], "one/src/a.rs");
    p.kind("./src/a.rs", None, "one/src/a.rs", FileKind::Text);
    p.write("outside.rs");
    for path in ["a.rs", "src/a.rs/", "src", "../outside.rs"] {
        assert!(
            matches!(p.find(path, None), Err(e) if e.code == ErrorCode::NotFound),
            "{path}"
        );
    }
    p.write("repo/inside/src/a.rs");
    p.finds("src/a.rs", None, &[], "repo/inside/src/a.rs");
    Ok(())
}

#[test]
fn what_is_ignored_or_no_file_is_not_found() {
    let p = Place::new();
    fs::write(p.at("repo/.gitignore"), "out\n").unwrap();
    p.write("repo/out/plan.md");
    fs::create_dir(p.at("repo/app/plan.md")).unwrap();
    p.says("plan.md", &[], "There is no plan.md in HERE.");
    p.says("", &[""], "There is no  in HERE.");
    p.write("repo/app/out/plan.md");
    p.finds("plan.md", None, &["out"], "repo/app/out/plan.md");
}

#[test]
fn a_thread_can_be_outside_of_a_repository() {
    let p = Place::new();
    fs::remove_dir_all(p.at("repo/.git")).unwrap();
    p.write("repo/plan.md");
    p.says("plan.md", &[], "There is no plan.md in HERE.");
}

#[test]
fn only_a_text_of_a_sane_size_is_read() {
    let p = Place::new();
    fs::write(p.at("repo/app/a.md"), b"a\0b").unwrap();
    p.says("a.md", &[], "a.md is not a text.");
    fs::write(p.at("repo/app/b.md"), vec![b'a'; MOST as usize + 1]).unwrap();
    p.says("b.md", &[], "b.md is larger than 4 MB.");
    fs::write(p.at("repo/app/c.md"), b"caf\xe9").unwrap();
    let Ok(Reply::File { text, .. }) = p.read("c.md", None, &[]) else {
        panic!("not read");
    };
    assert_eq!(text, "caf\u{fffd}");
}

impl Place {
    fn find(&self, path: &str, beside: Option<&str>) -> Result<Reply, CallError> {
        let wanted = Wanted {
            find: true,
            path: path.into(),
            beside: beside.map(|path| self.at(path).to_string_lossy().into_owned()),
            folder: self.at("repo/app").to_string_lossy().into_owned(),
            touched: vec!["~/notes/src".into()],
            others: vec![],
        };
        read(&Git::new(), Some(self.at("")), &wanted)
    }

    #[track_caller]
    fn kind(&self, path: &str, beside: Option<&str>, found: &str, kind: FileKind) {
        assert_eq!(
            self.find(path, beside),
            Ok(Reply::Found {
                path: self.at(found).to_string_lossy().into_owned(),
                kind,
            })
        );
    }
}

#[test]
fn folders_are_found_only_by_their_path() {
    let p = Place::new();
    p.write("repo/app/src/a.rs");
    p.write("notes/src/b.rs");
    p.write("repo/elsewhere/more/c.rs");
    p.kind("~/notes/src", None, "notes/src", FileKind::Folder);
    p.kind("src/", None, "repo/app/src", FileKind::Folder);
    p.kind("src", Some("notes/a.md"), "notes/src", FileKind::Folder);
    p.kind("../", None, "repo", FileKind::Folder);
    p.kind("b.rs", None, "notes/src/b.rs", FileKind::Text);
    p.kind("c.rs", None, "repo/elsewhere/more/c.rs", FileKind::Text);
    for path in ["more", "more/", "c.rs/", "src/a.rs/", "/dev/null", ""] {
        assert_eq!(
            p.find(path, None).unwrap_err().code,
            ErrorCode::NotFound,
            "{path}"
        );
    }
    p.says("src/", &[], "There is no src/ in HERE.");
    p.says("c.rs/", &[], "There is no c.rs/ in HERE.");
}

#[test]
fn the_resolved_file_decides_what_can_open_it() {
    let p = Place::new();
    let dir = p.at("repo/app");
    for (name, data, kind) in [
        ("empty", &b""[..], FileKind::Text),
        ("run.sh", b"#!/bin/sh", FileKind::Text),
        ("book.PdF", b"a\0b", FileKind::Media),
        ("a.csv", b"one,two", FileKind::Media),
        ("page.HTML", b"<p>", FileKind::Page),
        ("old.htm", b"<p>", FileKind::Page),
        ("page.xml", b"<p>", FileKind::Text),
        ("broken.html", b"<p>\0", FileKind::Other),
        ("bin", b"x\0", FileKind::Other),
    ] {
        fs::write(dir.join(name), data).unwrap();
        p.kind(name, None, &format!("repo/app/{name}"), kind);
    }
    for (link, name, kind) in [
        ("report.pdf", "run.sh", FileKind::Text),
        ("photo.jpg", "bin", FileKind::Other),
        ("report.html", "run.sh", FileKind::Text),
        ("page", "page.HTML", FileKind::Page),
        ("book", "book.PdF", FileKind::Media),
    ] {
        std::os::unix::fs::symlink(name, dir.join(link)).unwrap();
        p.kind(link, None, &format!("repo/app/{name}"), kind);
    }
    for (n, kind) in [(7999, FileKind::Other), (8000, FileKind::Text)] {
        let mut data = vec![1; n];
        data.push(0);
        fs::write(dir.join("data"), data).unwrap();
        p.kind("data", None, "repo/app/data", kind);
    }
}
