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
        let made = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(place.at("repo"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .status();
        assert!(made.unwrap().success());
        place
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
