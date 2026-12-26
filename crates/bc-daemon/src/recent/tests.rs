use super::*;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

struct Person(TempDir);

impl Person {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(path)
    }

    /// `at` in seconds. A `~` in the text is the home folder.
    fn write(&self, path: &str, at: u64, text: &str) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let home = self
            .path("")
            .to_str()
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        fs::write(&path, text.replace('~', &home)).unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(at);
        File::open(path).unwrap().set_modified(at).unwrap();
    }

    fn claude(&self, name: &str, at: u64, cwd: &str) {
        let first = r#"{"type":"mode","message":{"cwd":"/not/this"}}"#;
        let text = format!("{first}\nnot json\n{{\"cwd\":\"{cwd}\"}}\n{{\"cwd\":\"/later\"}}\n");
        self.write(&format!(".claude/projects/{name}/{at}.jsonl"), at, &text);
    }

    fn codex(&self, account: &str, at: u64, cwd: &str) {
        let meta = format!(r#"{{"type":"session_meta","payload":{{"id":"{at}","cwd":"{cwd}"}}}}"#);
        let path = format!(".codex-profiles/{account}/sessions/2026/12/24/{at}.jsonl");
        self.write(&path, at, &meta);
    }

    fn repo(&self, path: &str, at: u64) {
        self.write(&format!("{path}/.git/logs/HEAD"), at, "");
    }

    fn chosen(&self) -> Homes {
        [
            ("claude", ".claude"),
            ("claude", ".claude-profiles/work"),
            ("codex", ".codex"),
            ("codex", ".codex-profiles/one"),
            ("codex", ".codex-profiles/two"),
            ("kimi", ".kimi-code"),
        ]
        .into_iter()
        .map(|(agent, path)| (agent.into(), self.path(path).display().to_string()))
        .collect()
    }

    /// Each with its last use in seconds, from the home folder on.
    fn recent(&self) -> Vec<(String, i64, bool)> {
        let home = format!("{}/", self.path("").to_str().unwrap().trim_end_matches('/'));
        let found = recent(&self.path(""), &self.chosen()).into_iter();
        found
            .map(|r| (r.path.replacen(&home, "", 1), r.last / 1000, r.repo))
            .collect()
    }
}

fn at(path: &str, last: i64) -> (String, i64, bool) {
    (path.into(), last, true)
}

#[test]
fn the_latest_use_by_any_agent_comes_first() {
    let me = Person::new();
    for name in ["old", "shop", "api", "notes"] {
        me.repo(&format!("work/{name}"), 1);
    }
    me.claude("a", 100, "~/work/shop");
    me.claude("a", 700, "~/work/shop");
    me.claude("b", 300, "~/work/api");
    me.codex("one", 900, "~/work/api/src");
    me.codex("two", 500, "~/work/notes");
    me.write(".kimi-code/sessions/x/file", 1, "");
    let index =
        r#"{"sessionId":"x","sessionDir":"~/.kimi-code/sessions/x","workDir":"~/work/old"}"#;
    me.write(".kimi-code/session_index.jsonl", 1, index);
    let session = File::open(me.path(".kimi-code/sessions/x")).unwrap();
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(50);
    session.set_modified(then).unwrap();
    assert_eq!(
        me.recent(),
        [
            at("work/api", 900),
            at("work/shop", 700),
            at("work/notes", 500),
            at("work/old", 50)
        ]
    );
}

#[test]
fn a_worktree_counts_for_its_repository_and_what_is_gone_is_left_out() {
    let me = Person::new();
    me.repo("work/shop", 1);
    me.write("work/shop/.git/worktrees/fix/HEAD", 1, "");
    me.write("wt/fix/.git", 1, "gitdir: ~/work/shop/.git/worktrees/fix\n");
    me.write("wt/lost/.git", 1, "gitdir: ~/gone/.git/worktrees/lost\n");
    me.write("work/bare.git/worktrees/own/HEAD", 1, "");
    me.write(
        "wt/own/.git",
        1,
        "gitdir: ../../work/bare.git/worktrees/own\n",
    );
    me.write("work/shop/part/.git", 1, "gitdir: ../.git/modules/part\n");
    me.codex("one", 10, "~/wt/fix/src");
    me.write("wt/fix/src/file", 1, "");
    me.codex("one", 20, "~/wt/lost");
    me.codex("one", 30, "~/wt/own");
    me.codex("one", 40, "~/work/shop/part");
    me.codex("one", 50, "~/work/removed");
    me.codex("one", 60, "relative");
    assert_eq!(
        me.recent(),
        [
            at("work/shop/part", 40),
            at("wt/own", 30),
            at("wt/lost", 20),
            at("work/shop", 10)
        ]
    );
}

#[test]
fn neighbours_come_by_their_last_commit() {
    let me = Person::new();
    me.repo("work/shop", 40);
    me.codex("one", 20, "~/work/shop");
    me.repo("work/quiet", 30);
    me.repo("work/.hidden", 90);
    me.write("work/unborn/.git/HEAD", 90, "");
    me.write("work/tree/.git", 90, "gitdir: ../shop/.git/worktrees/tree");
    me.write("work/plain/file", 90, "");
    me.repo("elsewhere/far", 90);
    std::os::unix::fs::symlink("quiet", me.path("work/link")).unwrap();
    assert_eq!(
        me.recent(),
        [
            at("work/shop", 40),
            at("work/quiet", 30),
            at("work/unborn", 0)
        ]
    );
}

#[test]
fn a_folder_that_is_no_repository_counts_unless_it_only_holds_some() {
    let me = Person::new();
    me.repo("work/shop", 1);
    me.write("ops/deep/file", 1, "");
    for (at, cwd) in [
        (10, "~"),
        (20, "/"),
        (30, "~/work"),
        (40, "~/ops"),
        (50, "~/work/shop"),
    ] {
        me.codex("one", at, cwd);
    }
    assert_eq!(
        me.recent(),
        [at("work/shop", 50), ("ops".into(), 40, false)]
    );
}

#[test]
fn a_person_without_agents_gets_nothing_and_odd_files_do_no_harm() {
    let me = Person::new();
    assert_eq!(me.recent(), []);
    me.repo("shop", 1);
    me.write(".claude/projects/file", 1, "");
    me.write(".claude/projects/empty/a.jsonl", 9, "");
    me.write(".claude/projects/odd/a.jsonl", 1, "{\"cwd\":\"~/shop\"}\n");
    me.write(
        ".claude/projects/odd/b.jsonl",
        9,
        "{\"cwd\":7}\n[]\n\u{0}\n{\"payload\":\"text\"}",
    );
    me.write(".claude/projects/odd/c.txt", 99, "{\"cwd\":\"/etc\"}");
    me.write(
        ".codex/sessions/2026/12/24/a.jsonl",
        5,
        "{\"payload\":{\"cwd\":null}}",
    );
    me.write(
        ".kimi-code/session_index.jsonl",
        5,
        "{\"workDir\":\"~/shop\"}\n",
    );
    assert_eq!(me.recent(), [at("shop", 9)]);
}

#[test]
fn profiles_that_share_their_sessions_are_read_once() {
    let me = Person::new();
    me.repo("shop", 1);
    me.claude("a", 5, "~/shop");
    fs::create_dir_all(me.path(".claude-profiles/work")).unwrap();
    let link = me.path(".claude-profiles/work/projects");
    std::os::unix::fs::symlink(me.path(".claude/projects"), link).unwrap();
    assert_eq!(homes(&me.chosen(), "claude", "projects").len(), 1);
    assert_eq!(me.recent(), [at("shop", 5)]);
}

#[test]
fn each_engine_looks_only_in_the_homes_it_was_given() {
    let me = Person::new();
    for path in ["one", "two", "three", "four"] {
        me.write(&format!("{path}/file"), 1, "");
    }
    me.claude("work", 2, "~/one");
    me.codex("one", 3, "~/two");
    me.codex("two", 4, "~/three");
    me.write(
        ".kimi-code/session_index.jsonl",
        5,
        r#"{"sessionDir":"~/four","workDir":"~/four"}"#,
    );
    assert!(recent(&me.path(""), &Homes::new()).is_empty());
    for (agent, dir, path) in [
        ("claude", ".claude", "one"),
        ("codex", ".codex-profiles/one", "two"),
        ("codex", ".codex-profiles/two", "three"),
        ("kimi", ".kimi-code", "four"),
    ] {
        let homes = Homes::from([(agent.into(), me.path(dir).display().to_string())]);
        let found = recent(&me.path(""), &homes);
        assert_eq!(found.len(), 1);
        assert_eq!(Path::new(&found[0].path), me.path(path));
    }
}
