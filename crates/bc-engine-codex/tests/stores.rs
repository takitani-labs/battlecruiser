#![cfg(test)]

#[path = "common/store.rs"]
mod store;

use bc_engine::{Engine as _, Past, Telling, var};
use bc_engine_codex::Codex;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use std::{fs, slice};
use store::{PARTS, WHOLE, file, index, list, put, read, sample};
use tempfile::tempdir;

fn short(past: &Past) -> (&str, &str, bool) {
    (&past.id, &past.title, past.person)
}

fn one(home: &PathBuf) -> Past {
    let mut list = list(slice::from_ref(home));
    assert!(list.errors.is_empty(), "{:?}", list.errors);
    assert_eq!(list.sessions.len(), 1);
    list.sessions.remove(0)
}

#[test]
fn all_files_are_listed_with_and_without_an_index() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "work");
    let homes = slice::from_ref(&home);
    let time = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
    for (id, at) in [(PARTS, 2_000_000_000), (WHOLE, 1_000_000_000)] {
        let file = fs::File::options().write(true).open(file(&home, id));
        file.unwrap().set_modified(time(at)).unwrap();
    }
    let both = [
        (PARTS, "Count the lines", true),
        (WHOLE, "What does it say?", true),
    ];
    let before = list(homes);
    assert!(before.errors.is_empty(), "{:?}", before.errors);
    assert_eq!(before.sessions.iter().map(short).collect::<Vec<_>>(), both);
    let [first, second] = &before.sessions[..] else {
        panic!()
    };
    assert_eq!(
        (first.last, second.last),
        (2_000_000_000_000, 1_000_000_000_000)
    );
    assert_eq!(first.folder.as_deref(), Some(Path::new("/home/me/demo")));
    assert_eq!(first.bytes, read("parts.jsonl").len() as u64);
    assert_eq!(first.homes, homes);

    let index = index(&home);
    index
        .execute("DELETE FROM threads WHERE id=?", [PARTS])
        .unwrap();
    drop(index);
    let after = list(homes);
    assert!(after.errors.is_empty(), "{:?}", after.errors);
    assert_eq!(after.sessions.iter().map(short).collect::<Vec<_>>(), both);
    // The index says when something was said last.
    assert_eq!(after.sessions[1].last, 1_798_412_839_032);
}

#[test]
fn the_index_saves_reading_the_file_unless_it_says_too_little() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "work");
    fs::remove_file(file(&home, WHOLE)).unwrap();
    put(&file(&home, PARTS), "not a session\n");
    let homes = slice::from_ref(&home);
    let failed = list(homes);
    assert!(failed.sessions.is_empty() && failed.errors[0].contains(PARTS));
    let index = index(&home);
    let set = |what: &str| {
        let sql = format!("UPDATE threads SET {what} WHERE id='{PARTS}'");
        index.execute(&sql, []).unwrap();
    };
    assert_eq!(short(&one(&home)), (PARTS, "Count the lines", true));
    set("name='A name'");
    assert_eq!(one(&home).title, "A name");
    let names = format!(
        "{{\"id\":\"{PARTS}\",\"thread_name\":\"Old\"}}\n{{\"id\":\"{PARTS}\",\"thread_name\":\"New\"}}\n"
    );
    put(&home.join("session_index.jsonl"), &names);
    assert_eq!(one(&home).title, "New");
    // An older index does not say who began it.
    put(&file(&home, PARTS), &read("parts.jsonl"));
    set("originator=NULL, source='unknown'");
    assert!(one(&home).person);
    let text = read("parts.jsonl");
    let plugin = text.replace(
        r#""originator":"battlecruiser""#,
        r#""originator":"Claude Code""#,
    );
    assert_ne!(text, plugin);
    put(&file(&home, PARTS), &plugin);
    assert!(!one(&home).person);
    set("originator='codex_exec', source='exec'");
    assert!(!one(&home).person);
    for agent in [
        r#"source='{"subagent":{"thread_spawn":{}}}'"#,
        "source='vscode', thread_source='subagent'",
    ] {
        set(agent);
        assert!(list(homes).sessions.is_empty());
    }
    // One that cannot be read hides nothing.
    drop(index);
    fs::remove_file(home.join("session_index.jsonl")).unwrap();
    fs::write(home.join("state_10.sqlite"), "nothing of the kind").unwrap();
    let list = list(homes);
    assert_eq!(
        list.sessions.iter().map(short).collect::<Vec<_>>(),
        [(PARTS, "Count the lines", false)]
    );
    assert!(list.errors[0].contains("state_10.sqlite"));
}

#[test]
fn what_is_no_conversation_is_left_out() {
    let person = tempdir().unwrap();
    let home = person.path().join(".codex");
    assert!(list(slice::from_ref(&home)).sessions.is_empty());
    let text = read("parts.jsonl");
    let silent: String = text.split_inclusive('\n').take(9).collect();
    let agent = text.replacen(
        r#""source":"vscode""#,
        r#""source":{"subagent":"review"}"#,
        1,
    );
    assert_ne!(text, agent);
    let picture = text.replace(
        r#""type":"text","text":"Count the lines""#,
        r#""type":"local_image","path":"/a.png""#,
    );
    assert_ne!(text, picture);
    let id = |n| format!("00000000-0000-4000-8000-00000000000{n}");
    for (n, text) in [(1, &*silent), (2, &agent), (3, ""), (4, &picture)] {
        put(&file(&home, &id(n)), text);
    }
    put(&home.join("sessions/2026/12/27/notes.jsonl"), "x");
    put(&home.join("sessions/2026/12/27/rollout-é.jsonl"), "x");
    put(&home.join("sessions/2026/notes.txt"), "x");
    let one = one(&home);
    assert_eq!(short(&one), (&*id(4), "", true));
}

#[test]
fn the_home_where_it_went_on_last_tells_it() {
    let person = tempdir().unwrap();
    let homes = ["old", "new", "never"].map(|name| sample(person.path(), name));
    let [old, new, never] = &homes;
    index(old);
    let newer = index(new);
    newer
        .execute("UPDATE threads SET updated_at_ms=updated_at_ms+1", [])
        .unwrap();
    let list = list(&homes);
    assert_eq!(list.sessions.len(), 2);
    let env = [
        ("HOME".into(), person.path().into()),
        (
            "BATTLECRUISER_CODEX".into(),
            std::env::current_exe().unwrap().into(),
        ),
        ("OPENAI_API_KEY".into(), "another account".into()),
    ];
    let told_by = |homes: &[PathBuf], id: &str| {
        let (past, telling) = Codex.tell(homes, &env, id, None).unwrap()?;
        let Telling::Agent(launch, _) = telling else {
            panic!()
        };
        assert_eq!(past.homes, [var(&launch.env, "CODEX_HOME").unwrap()]);
        assert_eq!(launch.cwd, Path::new("/home/me/demo"));
        assert!(var(&launch.env, "OPENAI_API_KEY").is_none());
        past.homes.into_iter().next()
    };
    for id in [PARTS, WHOLE] {
        assert_eq!(told_by(&homes, id).as_ref(), Some(new));
        let without = [never.clone(), old.clone()];
        assert_eq!(told_by(&without, id).as_ref(), Some(old));
        assert_eq!(told_by(slice::from_ref(never), id).as_ref(), Some(never));
    }
    assert_eq!(told_by(&homes, "../x"), None);
}

#[test]
fn one_in_the_archive_says_how_it_comes_back() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "work");
    let from = file(&home, PARTS);
    let to = home
        .join("archived_sessions")
        .join(from.file_name().unwrap());
    fs::create_dir(to.parent().unwrap()).unwrap();
    fs::rename(from, to).unwrap();
    let homes = slice::from_ref(&home);
    assert_eq!(list(homes).sessions.len(), 2);
    let env = [("HOME".into(), person.path().into())];
    let error = Codex
        .tell(homes, &env, PARTS, None)
        .err()
        .unwrap()
        .to_string();
    let command = format!("CODEX_HOME=~/.codex-profiles/work codex unarchive {PARTS}");
    assert!(error.ends_with(&command), "{error}");
}

#[test]
fn git_metadata_and_relocated_cwd_are_supported() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "work");
    let sha = "edda6fccf8369a80aa30701558c640bd4cba2584";
    let origin = "https://github.com/exatodigital-legacy/datajud.git";
    let text = read("whole.jsonl").replace(
        r#""cwd":"/home/me/demo""#,
        &format!(
            r#""cwd":"/home/me/demo","git":{{"commit_hash":"{sha}","repository_url":"{origin}"}}"#
        ),
    );
    put(&file(&home, WHOLE), &text);
    let idx = index(&home);
    idx.execute(
        "UPDATE threads SET git_sha=?1, git_origin_url=?2 WHERE id=?3",
        [sha, origin, PARTS],
    )
    .unwrap();
    // Remove WHOLE from the index so it exercises the rollout session_meta fallback path.
    idx.execute("DELETE FROM threads WHERE id=?1", [WHOLE])
        .unwrap();
    drop(idx);

    let listed = list(slice::from_ref(&home)).sessions;
    for id in [PARTS, WHOLE] {
        let s = listed.iter().find(|s| s.id == id).unwrap();
        assert_eq!(s.git_commit.as_deref(), Some(sha));
        assert_eq!(s.git_origin.as_deref(), Some(origin));
        assert!(s.file.as_ref().is_some_and(|p| p.is_file()));
    }

    let moved = person.path().join("lexradar");
    fs::create_dir(&moved).unwrap();
    let env = [
        ("HOME".into(), person.path().into()),
        (
            "BATTLECRUISER_CODEX".into(),
            std::env::current_exe().unwrap().into(),
        ),
    ];
    let (_, Telling::Agent(launch, _)) = Codex
        .tell(slice::from_ref(&home), &env, PARTS, Some(&moved))
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(launch.cwd, moved);
    assert!(Codex.relocates());
}
