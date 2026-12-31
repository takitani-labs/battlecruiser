#![cfg(test)]
#[path = "common/store.rs"]
mod store;
use rusqlite::Connection;
use serde_json::json;
use std::{fs, os::unix::fs::symlink, path::Path};
use store::{engine, sample};
use tempfile::tempdir;

fn contents(folder: &Path) -> std::collections::BTreeMap<std::ffi::OsString, Vec<u8>> {
    fs::read_dir(folder)
        .unwrap()
        .map(|f| {
            let f = f.unwrap();
            (f.file_name(), fs::read(f.path()).unwrap())
        })
        .collect()
}

#[test]
fn reads_the_log_without_changing_any_file() {
    if let Some(home) = std::env::var_os("TEST_WAL_HOME") {
        let list = engine("opencode").past(&[home.into()]).unwrap();
        assert!(list.errors.is_empty(), "{:?}", list.errors);
        assert_eq!(list.sessions.len(), 1);
        return;
    }
    let person = tempdir().unwrap();
    let home = sample(&person.path().join("a ?#% 中"), "opencode", "x");
    let path = home.join("opencode.db");
    let check = |n, failed| {
        let before = contents(&home);
        let list = engine("opencode")
            .past(std::slice::from_ref(&home))
            .unwrap();
        assert_eq!(list.sessions.len(), n, "{:?}", list.errors);
        assert_eq!(!list.errors.is_empty(), failed);
        let after = contents(&home);
        assert_eq!(
            after.keys().collect::<Vec<_>>(),
            before.keys().collect::<Vec<_>>()
        );
        for (k, v) in before {
            assert!(
                after[&k] == v,
                "{k:?} at {:?}",
                v.iter().zip(&after[&k]).position(|(a, b)| a != b)
            );
        }
    };
    check(2, false);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; UPDATE session_v2 SET parent_id='another' WHERE fork_session_id IS NOT NULL;").unwrap();
    // SQLite connections in the same process share the writer's writable mapping.
    let before = contents(&home);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("reads_the_log_without_changing_any_file")
        .env("TEST_WAL_HOME", &home)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(contents(&home) == before);
    let log = fs::read(home.join("opencode.db-wal")).unwrap();
    drop(db);
    check(1, false);
    fs::write(home.join("opencode.db-wal"), log).unwrap();
    check(0, true);
}

#[test]
fn a_link_uses_the_log_beside_the_database() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "opencode", "x");
    let path = home.join("opencode.db");
    let real = person.path().join("real.db");
    fs::rename(&path, &real).unwrap();
    symlink(&real, &path).unwrap();
    let db = Connection::open(real).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; UPDATE session_v2 SET title='In the log';")
        .unwrap();
    let list = engine("opencode").past(&[home]).unwrap();
    assert!(list.errors.is_empty(), "{:?}", list.errors);
    assert_eq!(list.sessions.len(), 2);
    assert!(list.sessions.iter().all(|s| s.title == "In the log"));
}

#[test]
fn a_writer_can_finish_before_the_list_is_read() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "opencode", "x");
    let db = Connection::open(home.join("opencode.db")).unwrap();
    db.execute_batch("BEGIN EXCLUSIVE; UPDATE session_v2 SET title='Written';")
        .unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        db.execute_batch("COMMIT").unwrap();
    });
    let list = engine("opencode").past(&[home]).unwrap();
    writer.join().unwrap();
    assert!(list.errors.is_empty(), "{:?}", list.errors);
    assert_eq!(list.sessions.len(), 2);
    assert!(list.sessions.iter().all(|s| s.title == "Written"));
}

#[test]
fn a_bad_first_message_only_loses_its_session_and_a_picture_needs_no_title() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "opencode", "x");
    let db = Connection::open(home.join("opencode.db")).unwrap();
    db.execute_batch(
        "INSERT INTO session_v2(id,project_id,slug,directory,version,time_created,time_updated)
         VALUES ('broken','p','s','/a','v',1,1), ('picture','p','s','/a','v',1,1), ('number','p','s','/a','v',1,1);
         INSERT INTO session_message VALUES ('a','broken','user',0,1,1,'{'),
         ('b','picture','user',0,1,1,'{}'), ('c','number','user',0,1,1,'{\"text\":3}');",
    ).unwrap();
    let list = engine("opencode").past(&[home]).unwrap();
    assert_eq!(list.errors.len(), 1);
    assert!(list.errors[0].contains("opencode.db"));
    assert_eq!(list.sessions.len(), 4);
    for id in ["picture", "number"] {
        assert!(
            list.sessions
                .iter()
                .any(|s| s.id == id && s.title.is_empty())
        );
    }
    assert!(list.sessions.iter().all(|s| s.id != "broken"));
}

#[test]
fn thousands_of_titles_and_only_the_first_prompt_of_an_untitled_session() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "opencode", "x");
    let db = Connection::open(home.join("opencode.db")).unwrap();
    db.execute_batch(
        "UPDATE session_v2 SET title='New session 123', time_archived=1;
      WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<4000)
      INSERT INTO session_v2(id,project_id,slug,directory,title,version,time_created,time_updated)
      SELECT x,'p','s','/a',CASE WHEN x=1 THEN NULL ELSE 'title' END,'v',1,x FROM n;",
    )
    .unwrap();
    let list = engine("opencode").past(&[home]).unwrap();
    assert!(list.errors.is_empty());
    assert_eq!(list.sessions.len(), 4001);
    assert_eq!(list.sessions[0].title, "SCENE RUN please");
    assert!(list.sessions.iter().all(|p| p.bytes == 0));
}

#[test]
fn antigravity_reads_only_top_level_sessions_with_a_file() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "antigravity", "other");
    let db = Connection::open(home.join("conversation_summaries.db")).unwrap();
    db.execute_batch(r#"INSERT INTO conversation_summaries(conversation_id,preview,step_count,last_modified_time,workspace_uris,last_user_input_time)
      VALUES('other','Revisão dos relatórios',7,'2026-01-02 03:04:05.678901234+00:00','["file:///foo%20%23%2f%C3%A9","file:///bar"]','');
      INSERT INTO conversation_summaries(conversation_id,step_count,last_modified_time,workspace_uris,last_user_input_time)
      VALUES('none',0,'','','');"#).unwrap();
    fs::write(home.join("conversations/none.db"), "x").unwrap();
    let list = engine("antigravity").past(&[home]).unwrap();
    assert_eq!(list.sessions.len(), 1);
    let s = &list.sessions[0];
    assert_eq!(s.title, "Revisão dos relatórios");
    assert_eq!(s.last, 1767323045678);
    assert_eq!(s.folder.as_deref(), Some(Path::new("/foo #/é")));
    assert_eq!(s.bytes, 3);
}

#[test]
fn muse_counts_root_turns_even_without_prompts() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "muse", "x");
    let db = Connection::open(home.join("../../.local/share/muse/session-index.db")).unwrap();
    let list = || {
        engine("muse")
            .past(std::slice::from_ref(&home))
            .unwrap()
            .sessions
    };
    db.execute_batch("UPDATE sessions SET title='New session', prompt_count=0, msp_turn_count=1,updated_at_us=1234567").unwrap();
    let s = list().pop().unwrap();
    assert_eq!(s.last, 1234);
    assert_eq!(s.title, "SCENE RUN please");
    db.execute_batch("UPDATE sessions SET msp_turn_count=NULL")
        .unwrap();
    assert!(list().is_empty());
    db.execute_batch("UPDATE sessions SET prompt_count=1")
        .unwrap();
    assert_eq!(list().len(), 1);
    db.execute_batch("UPDATE sessions SET msp_kind='child'")
        .unwrap();
    assert!(list().is_empty());
}

#[test]
fn shared_sessions_from_hundreds_of_folders_and_a_broken_state() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "kimi", "test");
    let profile = person.path().join("profile");
    fs::create_dir(&profile).unwrap();
    symlink(home.join("sessions"), profile.join("sessions")).unwrap();
    let old = json!({"workDir":"/work","updatedAt":"2022-01-01T00:00:00Z"});
    for n in 0..400 {
        let folder = home.join(format!("sessions/{n}/s{n}"));
        fs::create_dir_all(folder.join("agents/main")).unwrap();
        fs::write(folder.join("state.json"), old.to_string()).unwrap();
        fs::copy(
            "tests/stores/kimi-wire.jsonl",
            folder.join("agents/main/wire.jsonl"),
        )
        .unwrap();
    }
    for (id, state) in [
        ("bad", "{}"),
        ("empty", &old.to_string()),
        (
            "test",
            r#"{"cwd":"/a","lastPrompt":"latest\nnext","updatedAt":2000000000000,"archived":true}"#,
        ),
    ] {
        let folder = home.join("sessions/p").join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("state.json"), state).unwrap();
    }
    fs::create_dir_all(home.join("sessions/p/just-created")).unwrap();
    let homes = [profile, home];
    let list = engine("kimi").past(&homes).unwrap();
    assert_eq!(list.errors.len(), 1);
    assert!(list.errors[0].contains("bad/state.json"));
    assert_eq!(list.sessions.len(), 401);
    assert_eq!(list.sessions[0].title, "latest");
    assert!(list.sessions[0].person);
    for s in &list.sessions[1..] {
        assert!(!s.running && !s.person && s.bytes > 0);
        assert_eq!(s.title, "SCENE RUN please");
        assert_eq!(s.homes, homes);
    }
}

#[test]
fn grok_skips_its_own_prompts_and_subagents() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "grok", "s");
    let dir = home.join("sessions/project/s");
    let file = dir.join("summary.json");
    let mut state = json!({"info":{"id":"session","cwd":"/a"},"session_kind":"headless","updated_at":"2022-01-01T00:00:00Z"});
    let updates = fs::read_to_string(dir.join("updates.jsonl")).unwrap();
    let hidden = updates
        .replace("SCENE", "hidden")
        .replace("\"modelId\"", "\"hideFromScrollback\":true,\"modelId\"");
    fs::write(dir.join("updates.jsonl"), format!("{hidden}{updates}")).unwrap();
    let list = |state: &serde_json::Value| {
        fs::write(&file, state.to_string()).unwrap();
        engine("grok")
            .past(std::slice::from_ref(&home))
            .unwrap()
            .sessions
    };
    let s = list(&state).pop().unwrap();
    assert_eq!(s.id, "session");
    assert!(!s.person);
    assert_eq!(s.title, "SCENE RUN please");
    state["session_kind"] = "subagent".into();
    assert!(list(&state).is_empty());
}

#[test]
fn gemini_skips_what_nobody_wrote_and_its_subagents() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "gemini", "");
    let tmp = home.join("tmp");
    let chats = tmp.join("project/chats");
    let whole = fs::read_to_string(chats.join("session.jsonl")).unwrap();
    let start: String = whole.split_inclusive('\n').take(3).collect();
    let id = "47dcc1b5-4701-4ae2-a06c-6026516b6ac9";
    let put = |file: &str, id_: &str, text: &str| {
        let file = tmp.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text.replace(id, id_)).unwrap();
    };
    put("project/chats/silent.jsonl", "silent", &start);
    let agent = whole.replace(r#""kind":"main""#, r#""kind":"subagent""#);
    put("project/chats/agent.jsonl", "agent", &agent);
    put("project/chats/47dcc1b5/agent.jsonl", "agent", &agent);
    put("project/chats/old.json", "old", &whole);
    put("project/chats/empty.jsonl", "", "");
    put("project/logs/session.jsonl", "log", &whole);
    // It writes what is there already in one line when it goes on with a session.
    let set = r#"{"$set":{"messages":[{"type":"user","content":"[Function Response: x]"},{"type":"user","content":"Typed"}]}}"#;
    put("another/chats/set.jsonl", "set", &format!("{start}{set}\n"));
    put("another/chats/broken.jsonl", "broken", "{\n");

    let list = engine("gemini").past(std::slice::from_ref(&home)).unwrap();
    assert_eq!(list.errors.len(), 1);
    assert!(list.errors[0].contains("broken.jsonl"));
    let mut found: Vec<_> = list.sessions.iter().collect();
    found.sort_by_key(|s| &s.id);
    let [one, set] = found[..] else { panic!() };
    assert_eq!((&*one.id, &*one.title), (id, "SCENE RUN please"));
    assert_eq!(one.folder.as_deref(), Some(Path::new("/home/me/project")));
    assert!(one.person && one.last > 0 && one.bytes == whole.len() as u64);
    assert_eq!(
        (&*set.id, &*set.title, &set.folder),
        ("set", "Typed", &None)
    );
}

#[test]
fn broken_stores_do_not_hide_the_others() {
    let person = tempdir().unwrap();
    let a = sample(person.path(), "opencode", "x");
    let b = person.path().join("b");
    fs::create_dir_all(&b).unwrap();
    let db = Connection::open(b.join("opencode.db")).unwrap();
    db.execute_batch("CREATE TABLE session_v2(id)").unwrap();
    let list = engine("opencode").past(&[b, a]).unwrap();
    assert_eq!(list.sessions.len(), 2);
    assert!(list.errors[0].contains("opencode.db"));
}

#[test]
fn only_the_picked_session_counts_its_messages_and_parts() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "opencode", "x");
    let db = Connection::open(home.join("opencode.db")).unwrap();
    let id = "ses_d47f01661ffeSWRKIWXWBlyuPx";
    let env = [(
        "BATTLECRUISER_OPENCODE".into(),
        std::env::current_exe().unwrap().into(),
    )];
    let (past, _) = engine("opencode")
        .tell(std::slice::from_ref(&home), &env, id, None)
        .unwrap()
        .unwrap();
    // Three of the parts have no message in the sample.
    assert_eq!(past.bytes, 957 + 987);
    db.execute("DELETE FROM session_part WHERE session_id=?1", [id])
        .unwrap();
    let (past, _) = engine("opencode")
        .tell(&[home], &env, id, None)
        .unwrap()
        .unwrap();
    assert_eq!(past.bytes, 957);
}

#[test]
fn the_teller_prefers_a_signed_in_home_of_the_shared_store() {
    let person = tempdir().unwrap();
    let home = sample(person.path(), "kimi", "s");
    let profile = person.path().join("work");
    fs::create_dir_all(profile.join("credentials")).unwrap();
    fs::write(profile.join("credentials/me.json"), "{}").unwrap();
    symlink(home.join("sessions"), profile.join("sessions")).unwrap();
    let homes = [home, profile.clone()];
    let kimi = engine("kimi");
    let mut env = [("BATTLECRUISER_KIMI".into(), "/missing/kimi".into())];
    let err = kimi.tell(&homes, &env, "s", None).err().unwrap();
    assert_eq!(err.to_string(), "There is nothing to run at /missing/kimi.");
    env[0].1 = std::env::current_exe().unwrap().into();
    let (_, bc_engine::Telling::Agent(launch, _)) =
        kimi.tell(&homes, &env, "s", None).unwrap().unwrap()
    else {
        panic!()
    };
    assert_eq!(
        bc_engine::var(&launch.env, "KIMI_CODE_HOME"),
        Some(profile.as_os_str())
    );
    assert!(kimi.tell(&homes, &env, "../s", None).unwrap().is_none());
}

#[test]
fn relocating_agents_run_tell_in_the_moved_folder() {
    for (name, can) in [
        ("antigravity", true),
        ("kimi", true),
        ("grok", true),
        ("muse", true),
        ("opencode", false),
        ("gemini", false),
    ] {
        assert_eq!(engine(name).relocates(), can, "{name}");
    }
    let person = tempdir().unwrap();
    let moved = person.path().join("lighthouse");
    fs::create_dir(&moved).unwrap();
    for (name, id) in [
        ("antigravity", "0bc9598d-dce7-426a-8234-f99709b6eb47"),
        ("kimi", "session_8366444f-e37e-4696-a2d4-62ed16cafc43"),
        ("grok", "01a2b80f-eaaf-7a22-a2bd-fc2eb68cd18f"),
        ("muse", "01a2b812-9dc5-7be1-8bb4-5bdcdef6e55d"),
    ] {
        let home = sample(person.path(), name, id);
        let env = [
            ("HOME".into(), person.path().into()),
            (
                format!("BATTLECRUISER_{}", name.to_uppercase()).into(),
                std::env::current_exe().unwrap().into(),
            ),
        ];
        let (_, bc_engine::Telling::Agent(launch, _)) = engine(name)
            .tell(&[home], &env, id, Some(&moved))
            .unwrap()
            .unwrap()
        else {
            panic!("{name}")
        };
        assert_eq!(launch.cwd, moved, "{name}");
    }
}
