use super::{ID, Rows};
use bc_engine::{Engine, Past, system};
use bc_engine_claude::Claude;
use serde_json::json;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use tempfile::TempDir;

struct Person(TempDir);

impl Person {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    /// The last ones are the older ones.
    fn write(&self, folder: &str, n: usize, file: &[u8]) -> PathBuf {
        let folder = self.path(folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{}.jsonl", id(n)));
        fs::write(&path, file).unwrap();
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000 - n as u64);
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(at).unwrap();
        path
    }

    fn homes(&self) -> Vec<PathBuf> {
        let mut homes = vec![self.path(".claude")];
        if let Ok(profiles) = fs::read_dir(self.path(".claude-profiles")) {
            homes.extend(profiles.map(|entry| entry.unwrap().path()));
        }
        homes
    }

    fn list(&self) -> Vec<Past> {
        Claude.past(&self.homes()).unwrap().sessions
    }
}

fn id(n: usize) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

const DEMO: &str = ".claude/projects/-home-dev-demo";

fn talk() -> Rows {
    let mut rows = Rows::default();
    rows.user("u1", "", "first words\nand more")
        .agent("a1", "u1", "ONE");
    rows
}

#[test]
fn a_missing_session_is_skipped_but_a_link_loop_is_reported() {
    let person = Person::new();
    let folder = person.path(DEMO);
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{}.jsonl", id(1)));
    symlink(&path, &path).unwrap();
    symlink("gone", folder.join(format!("{}.jsonl", id(2)))).unwrap();
    let list = Claude.past(&person.homes()).unwrap();
    assert!(list.sessions.is_empty());
    assert_eq!(list.errors.len(), 1);
    assert!(list.errors[0].contains(&id(1)));
}

#[test]
fn every_session_is_there_once_and_its_accounts_are_known() {
    let person = Person::new();
    person.write(DEMO, 1, &talk().bytes());
    person.write(
        ".claude-profiles/alone/projects/-home-dev-demo",
        2,
        &talk().bytes(),
    );
    for name in ["personal", "work"] {
        fs::create_dir_all(person.path(&format!(".claude-profiles/{name}"))).unwrap();
        symlink(
            person.path(".claude/projects"),
            person.path(&format!(".claude-profiles/{name}/projects")),
        )
        .unwrap();
    }
    // What subagents did lies deeper, and other files are no sessions.
    person.write(&format!("{DEMO}/{}/subagents", id(1)), 3, &talk().bytes());
    fs::write(person.path(DEMO).join("notes.jsonl"), talk().bytes()).unwrap();
    fs::write(
        person
            .path(DEMO)
            .join(format!("{}.jsonl", ID.replace('-', ""))),
        talk().bytes(),
    )
    .unwrap();
    fs::create_dir(person.path(DEMO).join(format!("{}.jsonl", id(4)))).unwrap();
    symlink(
        "/nowhere",
        person.path(DEMO).join(format!("{}.jsonl", id(5))),
    )
    .unwrap();

    let list = person.list();
    let homes = |past: &Past| -> Vec<String> {
        let names = past
            .homes
            .iter()
            .map(|h| h.file_name().unwrap().to_str().unwrap().to_owned());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    };
    assert_eq!(list.len(), 2);
    assert_eq!(
        (&list[0].id, homes(&list[0])),
        (
            &id(1),
            vec![".claude".into(), "personal".into(), "work".into()]
        )
    );
    assert_eq!(
        (&list[1].id, homes(&list[1])),
        (&id(2), vec!["alone".into()])
    );
    assert_eq!(list[0].last, 1_699_999_999_000);
}

#[test]
fn a_folder_that_two_accounts_share_is_there_once_and_both_have_it() {
    let person = Person::new();
    person.write(DEMO, 1, &talk().bytes());
    let other = person.path(".claude-profiles/work/projects");
    fs::create_dir_all(&other).unwrap();
    symlink(person.path(DEMO), other.join("-home-dev-demo")).unwrap();
    let list = person.list();
    assert_eq!(list.len(), 1);
    let homes: HashSet<_> = list[0].homes.iter().cloned().collect();
    assert_eq!(homes, person.homes().into_iter().collect());
}

#[test]
fn of_two_files_with_one_id_the_newest_is_the_session() {
    let person = Person::new();
    let folders = [DEMO, ".claude/projects/-moved"];
    for newest in 0..2 {
        for (n, folder) in folders.iter().enumerate() {
            let title = json!({"type": "custom-title", "customTitle": folder});
            let path = person.write(folder, 1, &talk().line(title).bytes());
            let file = fs::File::options().write(true).open(path).unwrap();
            let at = UNIX_EPOCH + Duration::from_secs(if n == newest { 9 } else { 5 });
            file.set_modified(at).unwrap();
        }
        let list = person.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, folders[newest]);
        let told = Claude.tell(&person.homes(), &[], &id(1), None).unwrap();
        assert_eq!(told.unwrap().0, list[0]);
    }
}

#[test]
fn only_the_homes_that_were_named_are_read() {
    let person = Person::new();
    person.write(".claude-profiles/work/projects/-p", 1, &talk().bytes());
    person.write(".claude-profiles/other/projects/-p", 2, &talk().bytes());
    let work = [person.path(".claude-profiles/work")];
    let ids = |homes: &[PathBuf]| -> Vec<_> {
        let past = Claude.past(homes).unwrap().sessions.into_iter();
        past.map(|p| (p.id, p.homes)).collect()
    };
    assert_eq!(ids(&work), [(id(1), work.to_vec())]);
    assert_eq!(ids(&[]), []);
    let tell = |n| Claude.tell(&work, &[], &id(n), None).unwrap();
    assert!(tell(1).is_some() && tell(2).is_none());
}

#[test]
fn a_title_is_the_best_that_the_file_has() {
    let person = Person::new();
    let last = json!({"type": "last-prompt", "lastPrompt": "last words", "leafUuid": null});
    let own = json!({"type": "ai-title", "aiTitle": "From Claude"});
    let given = json!({"type": "custom-title", "customTitle": "From me"});
    let command = json!({"type": "last-prompt", "lastPrompt": "<local-command-stdout>x</local-command-stdout>"});
    let mut titles = vec![];
    for (n, (lines, title)) in [
        (vec![], "first words"),
        (vec![&last], "last words"),
        (vec![&last, &own], "From Claude"),
        (vec![&given, &last, &own], "From me"),
        (vec![&command], "first words"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut rows = talk();
        for line in lines {
            rows.line(line.clone());
        }
        person.write(DEMO, n, &rows.bytes());
        titles.push(title);
    }
    // The beginning is read as well, to see whether a person wrote there.
    let mut program = talk();
    for row in &mut program.0 {
        row["entrypoint"] = json!("sdk-cli");
    }
    person.write(DEMO, titles.len(), &program.line(last).bytes());
    titles.push("last words");
    // Another session began this one.
    let mut other = Rows::default();
    let asked = "Another Claude session sent a message:\nhello";
    other.user("u0", "", asked).user("u1", "u0", "mine");
    person.write(DEMO, titles.len(), &other.bytes());
    titles.push("mine");
    let list = person.list();
    assert_eq!(
        list.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
        titles
    );
}

#[test]
fn the_folder_is_the_one_of_the_session_and_not_where_the_agent_went() {
    let person = Person::new();
    let mut went = talk();
    went.user("u2", "a1", "two").agent("a2", "u2", "TWO");
    for row in &mut went.0[1..] {
        row["cwd"] = json!("/home/dev/demo/deeper");
    }
    person.write(DEMO, 1, &went.bytes());
    let moved = json!({"type": "relocated", "relocatedCwd": "/home/dev/moved"});
    person.write(DEMO, 2, &talk().line(moved).bytes());
    // Of a long name Claude Code keeps only the beginning.
    person.write(
        ".claude/projects/-home-dev-very-long-and-cut",
        3,
        &went.bytes(),
    );
    let mut nowhere = talk();
    for row in &mut nowhere.0 {
        row["cwd"] = json!(null);
    }
    person.write(DEMO, 4, &nowhere.bytes());
    // With a title nobody looks at the beginning.
    let title = json!({"type": "custom-title", "customTitle": "From me"});
    person.write(DEMO, 5, &went.line(title).bytes());
    let folders: Vec<_> = person.list().into_iter().map(|p| p.folder).collect();
    let folder = |path| Some(PathBuf::from(path));
    assert_eq!(
        folders,
        [
            folder("/home/dev/demo"),
            folder("/home/dev/moved"),
            folder("/home/dev/demo"),
            None,
            folder("/home/dev/demo"),
        ]
    );
}

#[test]
fn a_session_says_whether_a_person_wrote_and_whether_it_runs() {
    let person = Person::new();
    let mut program = talk();
    for row in &mut program.0 {
        row["entrypoint"] = json!("sdk-cli");
    }
    let mut both = talk();
    both.0[0]["entrypoint"] = json!("sdk-cli");
    let mut old = talk();
    for row in &mut old.0 {
        row.as_object_mut().unwrap().remove("entrypoint");
    }
    person.write(DEMO, 1, &talk().bytes());
    person.write(DEMO, 2, &program.bytes());
    person.write(DEMO, 3, &both.bytes());
    person.write(DEMO, 4, &old.bytes());

    let pid = std::process::id();
    let start = &system::started(pid as i32).unwrap().to_string();
    let open = person.path(".claude/sessions");
    fs::create_dir_all(&open).unwrap();
    let file =
        |n, start: &str| json!({"pid": pid, "sessionId": id(n), "procStart": start}).to_string();
    fs::write(open.join(format!("{pid}.json")), file(3, start)).unwrap();
    // Another process has its number now, or none has.
    fs::write(open.join("1.json"), file(1, "7")).unwrap();
    let old = fs::File::options().write(true).open(open.join("1.json"));
    old.unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    fs::write(open.join("4194999.json"), file(1, start)).unwrap();
    fs::write(open.join(format!("{pid}.key")), "secret").unwrap();
    let found: Vec<_> = person
        .list()
        .iter()
        .map(|p| (p.person, p.running))
        .collect();
    let expected = [(true, false), (false, false), (true, true), (true, false)];
    assert_eq!(found, expected);
}

#[test]
fn what_nobody_wrote_in_is_no_session() {
    let person = Person::new();
    let mut silent = Rows::default();
    silent
        .leaf("x")
        .user("c", "", "<command-name>/exit</command-name>");
    let mut meta = Rows::default();
    meta.row(
        "m",
        "",
        json!({"type": "user", "isMeta": true, "message": {"content": "caveat"}}),
    );
    for (n, file) in [
        silent.bytes(),
        meta.bytes(),
        vec![],
        b"{}\nnot json".to_vec(),
        vec![0; 300_000],
    ]
    .iter()
    .enumerate()
    {
        person.write(DEMO, n, file);
    }
    assert_eq!(person.list(), []);
    // Never answered.
    let mut asked = Rows::default();
    asked.user("u1", "", "hello?");
    person.write(DEMO, 9, &asked.bytes());
    assert_eq!(person.list().len(), 1);
}

#[test]
fn a_large_file_is_read_only_at_its_ends() {
    let person = Person::new();
    let mut rows = talk();
    let picture = json!([{"type": "image", "source": {"data": "x".repeat(400_000)}}, {"type": "text", "text": "look"}]);
    rows.0[0]["message"]["content"] = picture;
    for n in 0..60 {
        rows.row("r", "a1", json!({"type": "user", "toolUseResult": "y".repeat(100_000), "message": {"content": [{"type": "tool_result", "content": ""}]}}));
        rows.0[n]["cwd"] = json!("/home/dev/demo");
    }
    let path = person.write(DEMO, 1, &rows.bytes());
    let list = person.list();
    assert_eq!(
        (list[0].title.as_str(), list[0].folder.as_deref()),
        ("look", Some(Path::new("/home/dev/demo")))
    );
    // The middle can be anything.
    let mut file = fs::read(&path).unwrap();
    let ends = 2 << 20;
    let middle = file.len() - ends;
    file[ends..middle].fill(0xff);
    person.write(DEMO, 1, &file);
    assert_eq!(person.list(), list);
}

#[test]
fn a_session_is_found_by_its_id_and_nothing_else_is() {
    let person = Person::new();
    person.write(DEMO, 1, &talk().bytes());
    person.write(".claude/projects", 2, &talk().bytes());
    let tell = |id: &str| Claude.tell(&person.homes(), &[], id, None).unwrap();
    let (past, told) = tell(&id(1)).unwrap();
    assert_eq!(past, person.list()[0]);
    let bc_engine::Telling::File(told) = told else {
        panic!()
    };
    assert_eq!(told.count(), 5);
    let path = format!("../-home-dev-demo/{}", id(1));
    for id in [
        &id(2),
        &id(3),
        &path,
        "",
        "x",
        ".",
        "*",
        &id(1).replace('-', ""),
    ] {
        assert!(tell(id).is_none(), "{id}");
    }
}

#[test]
fn thousands_of_sessions_are_all_there() {
    let person = Person::new();
    for n in 0..5000 {
        person.write(
            &format!(".claude/projects/-p{}", n % 300),
            n,
            &talk().bytes(),
        );
    }
    let list = person.list();
    let ids: Vec<_> = list.into_iter().map(|p| p.id).collect();
    assert_eq!(ids, (0..5000).map(id).collect::<Vec<_>>());
}
