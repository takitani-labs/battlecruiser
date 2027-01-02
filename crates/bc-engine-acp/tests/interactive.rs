#![cfg(test)]

use bc_engine::{Event, Launch, Spec, var};
use bc_engine_acp::{Journal, interactive};
use bc_proto::{Content, Outcome, RequestId, Status};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::tempdir;

const ID: &str = "0bc9598d-dce7-426a-8234-f99709b6eb47";
const OTHER: &str = "562fe3e0-68b2-4936-8962-f168804827fe";
const MUSE: &str = "01a2b812-9dc5-7be1-8bb4-5bdcdef6e55d";
const OPEN: &str = "ses_d47f01661ffeSWRKIWXWBlyuPx";

fn spec(person: &Path, name: &str, resume: Option<&str>) -> Spec {
    let home = person.join(match name {
        "kimi" => ".kimi-code-profiles/second",
        "grok" => ".grok",
        "gemini" => ".gemini",
        "antigravity" => ".gemini/antigravity-cli",
        "muse" => ".config/muse",
        "opencode" => ".local/share/opencode",
        _ => panic!(),
    });
    let cwd = person.join("linked tree");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&cwd).unwrap();
    Spec {
        home,
        cwd,
        resume: resume.map(str::to_owned),
        copy_of: None,
        mode: None,
        model: Some("provider/choice".into()),
        effort: Some("high".into()),
        ultracode: false,
        first_model: None,
        own_effort: None,
        env: vec![
            ("HOME".into(), person.into()),
            (
                format!("BATTLECRUISER_{}", name.to_ascii_uppercase()).into(),
                std::env::current_exe().unwrap().into(),
            ),
            ("NODE_OPTIONS".into(), "discard".into()),
            ("XDG_DATA_HOME".into(), "discard".into()),
            ("KIMI_CODE_HOME".into(), "discard".into()),
            ("GROK_HOME".into(), "discard".into()),
            ("GEMINI_CLI_HOME".into(), "discard".into()),
            ("AGY_HOME".into(), "discard".into()),
            ("MUSE_HOME".into(), "discard".into()),
            ("OPENCODE_CONFIG_CONTENT".into(), "discard".into()),
        ],
    }
}

fn arg<'a>(launch: &'a Launch, flag: &str) -> &'a str {
    launch.args.windows(2).find(|a| a[0] == flag).unwrap()[1]
        .to_str()
        .unwrap()
}

fn put(path: &Path, data: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn append(path: &Path, data: impl AsRef<[u8]>) {
    OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(data.as_ref())
        .unwrap();
}

fn hold(path: &Path) -> File {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    file.try_lock().unwrap();
    file
}

fn pid() -> i32 {
    std::process::id() as i32
}

#[track_caller]
fn poll(journal: &mut Journal, last: bool) -> Vec<Event> {
    let mut events = vec![];
    while journal
        .drain(pid(), last, |batch| events.extend(batch))
        .unwrap()
    {}
    events
}

fn reload(journal: &Journal) -> Journal {
    serde_json::from_value(serde_json::to_value(journal).unwrap()).unwrap()
}

fn check(events: &[Event], id: &str, prompt: &str, reply: &str) {
    assert!(matches!(events.first(), Some(Event::Session(s)) if s == id));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Session(_)))
            .count(),
        1
    );
    assert!(matches!(events[1], Event::TurnStarted { by_agent: false }));
    let users: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Item {
                content: Content::User(p),
                ..
            } => Some(p.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(users, [prompt]);
    assert_eq!(events.iter().filter(|e| matches!(e,Event::Item{content:Content::Text(s),status:Status::Done,..} if s==reply)).count(),1);
    assert!(matches!(
        events.last(),
        Some(Event::TurnEnded(Outcome::Completed))
    ));
}

#[test]
fn each_tui_gets_its_account_and_workspace_only() {
    for (engine, key, access) in [
        ("kimi", "KIMI_CODE_HOME", "--auto"),
        ("grok", "GROK_HOME", "--always-approve"),
        ("gemini", "GEMINI_CLI_HOME", "--skip-trust"),
        ("antigravity", "AGY_HOME", "--dangerously-skip-permissions"),
        ("opencode", "OPENCODE_CONFIG_CONTENT", "--auto"),
        ("muse", "MUSE_HOME", "--yolo"),
    ] {
        let person = tempdir().unwrap();
        let new = || spec(person.path(), engine, None);
        let home = new().home;
        let (launch, _) = interactive(engine, new()).unwrap();
        assert_eq!(launch.program, std::env::current_exe().unwrap());
        assert_eq!(launch.cwd, new().cwd);
        assert!(launch.args.iter().any(|s| s == access));
        for a in [
            "acp",
            "--acp",
            "agent",
            "stdio",
            "--continue",
            "--prompt",
            "--print",
            "--last",
            "latest",
        ] {
            assert!(!launch.args.iter().any(|s| s == a));
        }
        assert!(var(&launch.env, "NODE_OPTIONS").is_none());
        assert_ne!(var(&launch.env, key), Some("discard".as_ref()));
        if engine != "opencode" {
            assert_eq!(arg(&launch, "--model"), "provider/choice")
        }
        match engine {
            "kimi" => {
                assert_eq!(var(&launch.env, key), Some(home.as_os_str()));
                assert_eq!(
                    var(&launch.env, "KIMI_CODE_TRUST_WORKSPACE"),
                    Some("1".as_ref())
                );
                assert_eq!(
                    var(&launch.env, "KIMI_MODEL_THINKING_EFFORT"),
                    Some("high".as_ref())
                );
            }
            "grok" | "gemini" => {
                let id = arg(&launch, "--session-id");
                assert!(RequestId::parse_str(id).is_ok());
                assert_ne!(
                    arg(&interactive(engine, new()).unwrap().0, "--session-id"),
                    id
                );
                if engine == "grok" {
                    assert!(launch.args.iter().any(|a| a == "--trust"));
                    assert_eq!(arg(&launch, "--reasoning-effort"), "high");
                } else {
                    assert_eq!(arg(&launch, "--approval-mode"), "yolo")
                }
            }
            "antigravity" => {
                assert!(launch.args.iter().any(|a| a == "--no-server"));
                assert_eq!(arg(&launch, "--effort"), "high");
                assert_eq!(
                    serde_json::from_str::<Value>(arg(&launch, "--settings")).unwrap(),
                    json!({"trustedWorkspaces":[launch.cwd.canonicalize().unwrap()]})
                );
            }
            "muse" => {
                assert_eq!(arg(&launch, "--reasoning-effort"), "high");
                assert!(var(&launch.env, "XDG_DATA_HOME").is_none());
            }
            "opencode" => {
                assert!(launch.args.iter().any(|a| a == "--standalone"));
                assert!(arg(&launch, "--session").starts_with("ses_"));
                let settings: Value =
                    serde_json::from_str(var(&launch.env, key).unwrap().to_str().unwrap()).unwrap();
                assert_eq!(settings["permission"], "allow");
                assert_eq!(settings["model"], "provider/choice");
                assert_eq!(settings["agent"]["build"]["variant"], "high");
                assert!(var(&launch.env, "XDG_DATA_HOME").is_none());
            }
            _ => unreachable!(),
        }
        assert_eq!(fs::read_dir(home).unwrap().count(), 0);
        let mut copy = new();
        copy.copy_of = Some(ID.into());
        assert!(interactive(engine, copy).is_err());
        let mut bad = new();
        bad.effort = Some("--continue".into());
        assert!(interactive(engine, bad).is_err());
        for invalid in ["latest", "1", "", "--continue", "../../bad", ID, OPEN] {
            assert!(interactive(engine, spec(person.path(), engine, Some(invalid))).is_err());
        }
    }
}

fn grok(home: &Path, cwd: &Path, id: &str) -> PathBuf {
    let folder = home
        .join("sessions")
        .join(
            cwd.to_str()
                .unwrap()
                .replace('/', "%2F")
                .replace(' ', "%20"),
        )
        .join(id);
    put(
        &folder.join("summary.json"),
        json!({"info":{"id":id,"cwd":cwd}}).to_string(),
    );
    let path = folder.join("updates.jsonl");
    put(&path, "");
    path
}

#[test]
fn grok_pins_the_uuid_across_batches_partial_lines_and_reload() {
    let person = tempdir().unwrap();
    let spec = |id| spec(person.path(), "grok", id);
    let (launch, mut journal) = interactive("grok", spec(None)).unwrap();
    let id = arg(&launch, "--session-id");
    let store = spec(None);
    let unrelated = grok(&store.home, &store.cwd, OTHER);
    put(&unrelated, "not our file");
    assert!(poll(&mut journal, false).is_empty());
    let path = grok(&store.home, &store.cwd, id);
    let records = include_str!("stores/grok-updates.jsonl")
        .replace("01a2b80f-eaaf-7a22-a2bd-fc2eb68cd18f", id);
    put(&path, records.as_bytes().split_at(20).0);
    let mut events = poll(&mut journal, false);
    journal = reload(&journal);
    append(&path, &records.as_bytes()[20..]);
    events.extend(poll(&mut journal, false));
    journal = reload(&journal);
    let end=json!({"method":"_x.ai/session/update","params":{"sessionId":id,"update":{"sessionUpdate":"turn_completed","stop_reason":"end_turn"}}}).to_string();
    append(&path, &end);
    events.extend(poll(&mut journal, true));
    check(&events, id, "SCENE RUN please", "I count the lines first.");
    append(&path, "\n");
    let (resume, mut journal) = interactive("grok", spec(Some(id))).unwrap();
    assert_eq!(arg(&resume, "--resume"), id);
    assert!(poll(&mut journal, false).is_empty());
    append(&path, format!("{end}\n").repeat(260));
    assert!(journal.drain(pid(), false, |_| {}).unwrap());
    assert!(!journal.drain(pid(), false, |_| {}).unwrap());
    append(&path, records.replace(id, OTHER));
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
}

#[test]
fn gemini_uses_only_main_and_updates_repeated_tool_snapshots_in_place() {
    let person = tempdir().unwrap();
    let spec = |id| spec(person.path(), "gemini", id);
    let (launch, mut journal) = interactive("gemini", spec(None)).unwrap();
    let id = arg(&launch, "--session-id");
    let project = spec(None).home.join("tmp/linked-tree");
    put(&project.join(".project_root"), launch.cwd.to_str().unwrap());
    let path = project.join(format!("chats/session-2026-12-31T11-00-{}.jsonl", &id[..8]));
    let chat = include_str!("stores/gemini-chat.jsonl")
        .replace("47dcc1b5-4701-4ae2-a06c-6026516b6ac9", id);
    put(&path, chat.replace("\"main\"", "\"subagent\""));
    assert!(poll(&mut journal, false).is_empty());
    assert!(interactive("gemini", spec(Some(id))).is_err());
    fs::remove_file(&path).unwrap();
    let boundary = chat.match_indices('\n').nth(6).unwrap().0 + 1;
    put(&path, &chat[..boundary]);
    journal = reload(&journal);
    let mut events = poll(&mut journal, false);
    assert!(journal.unfinished());
    assert!(poll(&mut journal, false).is_empty());
    // Native requests another read immediately before relinquishing the PTY.
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    append(&path, &chat[boundary..]);
    events.extend(poll(&mut journal, false));
    assert!(journal.unfinished());
    assert!(!events.iter().any(|e| matches!(e, Event::TurnEnded(_))));
    events.extend(poll(&mut journal, true));
    check(&events, id, "SCENE RUN please", "It has 3 lines.");
    let tools: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Item {
                key,
                content: Content::Tool(_),
                status,
                ..
            } => Some((key, status)),
            _ => None,
        })
        .collect();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].0, tools[1].0);
    assert_eq!(*tools[1].1, Status::Done);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                Event::Item {
                    content: Content::Text(_),
                    ..
                }
            ))
            .count(),
        2
    );
    let (resume, mut journal) = interactive("gemini", spec(Some(id))).unwrap();
    assert_eq!(arg(&resume, "--resume"), id);
    assert!(poll(&mut journal, false).is_empty());
    append(&path, "{\"$set\":{\"messages\":[]}}\n");
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
}

fn kimi(home: &Path, cwd: &Path, id: &str, holder: i32) -> PathBuf {
    let folder = home.join("sessions/wd_project_225df3094012").join(id);
    let mut state: Value = serde_json::from_str(include_str!("stores/kimi-state.json")).unwrap();
    state["id"] = id.into();
    state["cwd"] = json!(cwd);
    let now = chrono::Utc::now().timestamp_millis();
    state["createdAt"] = now.into();
    put(&folder.join("state.json"), state.to_string());
    put(
        &home.join(format!("locks/sessions/{id}.lock")),
        json!({"pid":holder,"startedAt":now,"clientIdentity":"kimi_code_cli"}).to_string(),
    );
    let file = folder.join("agents/main/wire.jsonl");
    put(&file, include_str!("stores/kimi-wire.jsonl"));
    file
}

#[test]
fn kimi_requires_the_selected_profiles_own_lock_and_ignores_children() {
    let person = tempdir().unwrap();
    let spec = |id| spec(person.path(), "kimi", id);
    let store = spec(None);
    let id = format!("session_{ID}");
    let other = format!("session_{OTHER}");
    let (_, mut journal) = interactive("kimi", spec(None)).unwrap();
    kimi(&person.path().join(".kimi-code"), &store.cwd, &other, pid());
    let unrelated = kimi(&store.home, &store.cwd, &other, pid() + 1000);
    let _preview = File::open(&unrelated).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let file = kimi(&store.home, &store.cwd, &id, pid());
    append(
        &file,
        concat!(
            "{\"type\":\"context.append_loop_event\",\"agentId\":\"agent-0\",\"event\":{\"type\":\"content.part\",\"part\":{\"type\":\"text\",\"text\":\"child\"}}}\n",
            "{\"type\":\"context.append_loop_event\",\"agentId\":\"main\",\"event\":{\"type\":\"tool.call\",\"toolCallId\":\"c\",\"name\":\"Bash\",\"args\":{\"command\":\"pwd\"}}}\n"
        ),
    );
    let mut events = poll(&mut journal, false);
    assert!(interactive("kimi", spec(Some(&id))).is_err());
    journal = reload(&journal);
    append(
        &file,
        concat!(
            "{\"type\":\"context.append_loop_event\",\"agentId\":\"main\",\"event\":{\"type\":\"tool.result\",\"toolCallId\":\"c\",\"result\":{\"output\":\"done\",\"isError\":false}}}\n",
            "{\"type\":\"context.append_loop_event\",\"agentId\":\"main\",\"event\":{\"type\":\"content.part\",\"part\":{\"type\":\"text\",\"text\":\"answer\"}}}\n",
            "{\"type\":\"turn.ended\",\"agentId\":\"main\",\"reason\":\"completed\"}\n"
        ),
    );
    events.extend(poll(&mut journal, false));
    check(&events, &id, "SCENE RUN please", "answer");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e,Event::Item{content:Content::Text(t),..} if t=="child"))
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Item {
            content: Content::Tool(_),
            status: Status::Done,
            ..
        }
    )));
    fs::remove_file(store.home.join(format!("locks/sessions/{id}.lock"))).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert_eq!(journal.switched(pid()), None);
    kimi(&store.home, &store.cwd, &other, pid());
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
    assert_eq!(
        reload(&journal).switched(pid()).as_deref(),
        Some(other.as_str())
    );
    assert_eq!(journal.switched(pid() + 1), None);
    fs::remove_file(store.home.join(format!("locks/sessions/{other}.lock"))).unwrap();
    let (resume, mut journal) = interactive("kimi", spec(Some(&id))).unwrap();
    assert_eq!(arg(&resume, "--session"), id);
    assert!(poll(&mut journal, false).is_empty());
    fs::rename(&file, file.with_extension("old")).unwrap();
    put(&file, "{}\n");
    assert!(journal.drain(pid(), true, |_| panic!()).is_err());
}

#[test]
fn resumed_kimi_releases_the_lock_while_idle_and_reacquires_it_for_each_turn() {
    let person = tempdir().unwrap();
    let id = format!("session_{ID}");
    let store = spec(person.path(), "kimi", Some(&id));
    let log = kimi(&store.home, &store.cwd, &id, pid());
    let lock = store.home.join(format!("locks/sessions/{id}.lock"));
    fs::remove_file(&lock).unwrap();
    let (_, mut journal) = interactive("kimi", store).unwrap();
    let take = |holder| {
        put(
            &lock,
            json!({
                "pid":holder,"startedAt":chrono::Utc::now().timestamp_millis()
            })
            .to_string(),
        )
    };
    assert_eq!(journal.reconnect_kimi(pid()), None);
    take(pid());
    assert!(poll(&mut journal, false).is_empty());
    fs::remove_file(&lock).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let mut journal = reload(&journal);
    assert_eq!(journal.reconnect_kimi(pid() + 1), None);
    assert_eq!(journal.reconnect_kimi(pid()), Some(id.as_str()));
    let mut replaced = reload(&journal);
    for _ in 0..2 {
        put(&lock, "{");
        append(
            &log,
            "{\"type\":\"turn.prompt\",\"origin\":{\"kind\":\"user\"},\"input\":\"next\"}\n",
        );
        assert!(poll(&mut journal, false).is_empty());
        take(pid());
        let events = poll(&mut journal, false);
        assert!(
            events.iter().any(
                |e| matches!(e, Event::Item {content:Content::User(p), ..} if p.text == "next")
            )
        );
        append(&log, "{\"type\":\"turn.ended\",\"reason\":\"completed\"}\n");
        fs::remove_file(&lock).unwrap();
        assert!(matches!(
            &poll(&mut journal, false)[..],
            [Event::TurnEnded(Outcome::Completed)]
        ));
        assert!(poll(&mut journal, false).is_empty());
    }
    take(pid() + 1);
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
    assert_eq!(replaced.reconnect_kimi(pid()), None);
    take(pid());
    put(&log, "{}\n");
    assert_eq!(replaced.reconnect_kimi(pid()), None);
}

#[test]
fn muse_follows_only_the_process_owned_root_log() {
    let person = tempdir().unwrap();
    let spec = |id| spec(person.path(), "muse", id);
    let (launch, mut journal) = interactive("muse", spec(None)).unwrap();
    let root = person.path().join(".local/share/muse");
    let log = root.join(format!("sessions/2026/12/31/{MUSE}/session.jsonl"));
    let row = |kind: &str, payload: Value| {
        format!(
            "{}\n",
            json!({"stream":{"kind":"session","id":MUSE},"payload_type":kind,"payload":payload})
        )
    };
    let run = |event| row("runtime.session", json!({"kind":"run","event":event}));
    put(
        &log,
        row(
            "runtime.user_intent.accepted",
            json!({"source_session_id":MUSE,"semantic_kind":{"kind":"chat"},"refill_blocks":[{"kind":"text","text":"hello"}]}),
        ),
    );
    let db = Connection::open(root.join("session-index.db")).unwrap();
    db.execute_batch(include_str!("stores/muse.sql")).unwrap();
    db.execute(
        "UPDATE sessions SET session_log_path=?1,workspace_root=?2,created_at_us=?3",
        (
            log.to_str().unwrap(),
            launch.cwd.to_str().unwrap(),
            chrono::Utc::now().timestamp_micros(),
        ),
    )
    .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let lock = root.join(format!("session-admission-locks/session-v1-{MUSE}.lock"));
    put(&lock, "");
    let _read = File::open(&lock).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let other_log = root.join(format!("sessions/2026/12/31/{OTHER}/session.jsonl"));
    put(&other_log, "unrelated conversation\n");
    let insert = include_str!("stores/muse.sql")
        .split_once("INSERT INTO")
        .unwrap()
        .1;
    db.execute_batch(&format!("INSERT INTO {}", insert.replace(MUSE, OTHER)))
        .unwrap();
    db.execute(
        "UPDATE sessions SET session_log_path=?1,workspace_root=?2,created_at_us=?3 WHERE session_id=?4",
        (other_log.to_str().unwrap(),launch.cwd.to_str().unwrap(),chrono::Utc::now().timestamp_micros(),OTHER),
    ).unwrap();
    let _preview = File::open(&other_log).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let holder = hold(&lock);
    let mut events = poll(&mut journal, false);
    append(&log, run(json!({"kind":"started","prompt":"duplicate"})));
    append(
        &log,
        run(json!({"kind":"assistant_message_committed","text":"reply"})),
    );
    append(&log, run(json!({"kind":"terminal","terminal":"completed"})));
    drop(holder);
    let other_holder = OpenOptions::new().append(true).open(&other_log).unwrap();
    let mut detached = reload(&journal);
    assert!(detached.drain(pid(), false, |_| {}).is_err());
    assert_eq!(detached.switched(pid()).as_deref(), Some(OTHER));
    drop(other_holder);
    events.extend(poll(&mut reload(&journal), true));
    check(&events, MUSE, "hello", "reply");
    let (resume, mut journal) = interactive("muse", spec(Some(MUSE))).unwrap();
    assert_eq!(arg(&resume, "resume"), MUSE);
    assert!(poll(&mut journal, false).is_empty());
    db.execute("UPDATE sessions SET msp_kind='child'", [])
        .unwrap();
    assert!(interactive("muse", spec(Some(MUSE))).is_err());
}

#[test]
fn opencode_checks_the_parent_and_resumes_after_the_last_sequence() {
    let person = tempdir().unwrap();
    let spec = |id| spec(person.path(), "opencode", id);
    let (launch, mut journal) = interactive("opencode", spec(None)).unwrap();
    let id = arg(&launch, "--session");
    let store = spec(None);
    let db = Connection::open(store.home.join("opencode.db")).unwrap();
    db.execute_batch(&include_str!("stores/opencode.sql").replace(OPEN, id))
        .unwrap();
    db.execute(
        "UPDATE session_v2 SET directory=?1",
        [store.cwd.to_str().unwrap()],
    )
    .unwrap();
    assert!(interactive("opencode", spec(Some("ses_d47f009a3ffeiauCrI02zSiMQZ"))).is_err());
    let events = poll(&mut journal, false);
    assert!(matches!(events.first(),Some(Event::Session(s)) if s == id));
    assert!(events.iter().any(
        |e| matches!(e,Event::Item{content:Content::Text(s),..} if s=="I count the lines first.")
    ));
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Item {
            content: Content::Tool(_),
            status: Status::Done,
            ..
        }
    )));
    assert!(!events.iter().any(
        |e| matches!(e,Event::Item{content:Content::User(p),..} if p.text.contains("subagent"))
    ));
    assert!(matches!(
        events.last(),
        Some(Event::TurnEnded(Outcome::Completed))
    ));
    assert!(!journal.unfinished());
    let (resume, mut journal) = interactive("opencode", spec(Some(id))).unwrap();
    assert_eq!(arg(&resume, "--session"), id);
    assert!(poll(&mut journal, false).is_empty());
    let message = |key: &str, seq: i64, kind: &str, data: Value| {
        db.execute(
            "INSERT INTO session_message VALUES(?1,?2,?3,?4,0,0,?5)",
            (key, id, kind, seq, data.to_string()),
        )
        .unwrap();
    };
    db.execute(
        "UPDATE session_v2 SET time_busy=time_idle+1 WHERE id=?1",
        [id],
    )
    .unwrap();
    message("user", 301, "user", json!({"text":"again"}));
    message("assistant", 302, "assistant", json!({"text":""}));
    let mut events = poll(&mut journal, false);
    assert!(journal.unfinished());
    let (_, mut resumed) = interactive("opencode", spec(Some(id))).unwrap();
    assert!(resumed.unfinished());
    assert!(poll(&mut resumed, false).is_empty());
    journal = reload(&journal);
    assert!(journal.unfinished());
    db.execute(
        "UPDATE session_message SET data=?1 WHERE id='assistant'",
        [json!({"content":[{"type":"text","text":"yes"}],"finish":"stop"}).to_string()],
    )
    .unwrap();
    events.extend(poll(&mut journal, false));
    assert!(journal.unfinished());
    assert!(!events.iter().any(|e| matches!(e, Event::TurnEnded(_))));
    db.execute(
        "UPDATE session_v2 SET time_idle=time_busy+1,time_compacting=time_busy WHERE id=?1",
        [id],
    )
    .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    db.execute(
        "UPDATE session_v2 SET time_compacting=NULL WHERE id=?1",
        [id],
    )
    .unwrap();
    events.extend(poll(&mut journal, false));
    assert!(!journal.unfinished());
    check(&events, id, "again", "yes");
    assert!(poll(&mut journal, false).is_empty());
    db.execute("DELETE FROM session_v2 WHERE id=?1", [id])
        .unwrap();
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
    assert!(interactive("opencode", spec(Some(id))).is_err());
}

#[test]
fn antigravity_can_retry_an_unclaimed_start_on_the_same_process_after_reload() {
    let person = tempdir().unwrap();
    let spec = spec(person.path(), "antigravity", None);
    let history = spec.home.join(format!("conversations/{OTHER}.db"));
    let lock = spec.home.join(format!("presence/{ID}.lock"));
    put(&history, "");
    put(&lock, "");
    let _open = hold(&history);
    let (_, mut journal) = interactive("antigravity", spec).unwrap();
    assert!(journal.starting_antigravity());
    assert!(!journal.empty_antigravity_start(pid()));
    assert!(!journal.retry_antigravity_start(pid()));
    assert!(poll(&mut journal, false).is_empty());
    let mut taken = reload(&journal);
    assert!(!taken.empty_antigravity_start(pid() + 1));
    assert!(taken.empty_antigravity_start(pid()));
    assert!(!taken.retry_antigravity_start(pid() + 1));
    assert!(taken.retry_antigravity_start(pid()));
    // An older reader could have selected a database from the history scan.
    let mut saved = serde_json::to_value(&journal).unwrap();
    saved["id"] = json!(OTHER);
    saved["started"] = json!(i64::MAX);
    let mut old: Journal = serde_json::from_value(saved).unwrap();
    assert!(!old.empty_antigravity_start(pid()));
    assert!(old.retry_antigravity_start(pid()));
    let _holder = hold(&lock);
    assert!(!taken.empty_antigravity_start(pid()));
    assert!(!taken.retry_antigravity_start(pid()));
    assert!(poll(&mut old, false).is_empty());
    assert!(!old.starting_antigravity());
    assert_eq!(serde_json::to_value(&old).unwrap()["id"], ID);
}

#[test]
fn antigravity_waits_for_the_owned_conversation_and_completed_steps() {
    let person = tempdir().unwrap();
    let spec = |id| spec(person.path(), "antigravity", id);
    let (launch, mut journal) = interactive("antigravity", spec(None)).unwrap();
    let home = spec(None).home;
    let index = Connection::open(home.join("conversation_summaries.db")).unwrap();
    index
        .execute_batch(include_str!("stores/antigravity.sql"))
        .unwrap();
    index
        .execute(
            "UPDATE conversation_summaries SET workspace_uris=?1",
            [json!([format!(
                "file://{}",
                launch.cwd.to_str().unwrap().replace(' ', "%20")
            )])
            .to_string()],
        )
        .unwrap();
    fs::create_dir_all(home.join("conversations")).unwrap();
    let path = home.join(format!("conversations/{ID}.db"));
    let open = || Connection::open(&path).unwrap();
    let db = open();
    db.execute_batch("CREATE TABLE trajectory_meta (cascade_id TEXT);
        CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, status INTEGER, step_format INTEGER DEFAULT 0, step_payload BLOB);").unwrap();
    db.execute("INSERT INTO trajectory_meta VALUES(?1)", [ID])
        .unwrap();
    db.execute(
        "INSERT INTO steps VALUES(0,14,3,0,?1)",
        [b"\x08\x0e\x20\x03\x9a\x01\x07\x12\x05hello".as_slice()],
    )
    .unwrap();
    // PlannerResponse.tool_calls, then the generic tool step and its result.
    db.execute(
        "INSERT INTO steps VALUES(1,15,3,0,?1)",
        [b"\xa2\x01\x0f\x3a\x0d\x0a\x01c\x12\x04read\x1a\x02{}".as_slice()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO steps VALUES(2,132,3,0,?1)",
        [b"\x2a\x05\x22\x03\x0a\x01c\xe2\x08\x06\x12\x04\x0a\x02ok".as_slice()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO steps VALUES(3,15,2,0,?1)",
        [b"\x08\x0f\x20\x03\xa2\x01\x07\x0a\x05reply".as_slice()],
    )
    .unwrap();
    drop(db);
    // ListConversations opens writable databases even before the first prompt.
    let _history = open();
    assert!(poll(&mut journal, false).is_empty());
    assert!(!journal.unfinished());
    let _other = Connection::open(home.join(format!("conversations/{OTHER}.db"))).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let lock = home.join(format!("presence/{ID}.lock"));
    put(&lock, "");
    let _read = File::open(&lock).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let holder = hold(&lock);
    // A tmpfs timestamp can lag the wall clock. Test both sides of the cutoff explicitly.
    let created = path
        .metadata()
        .unwrap()
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut saved = serde_json::to_value(&journal).unwrap();
    saved["started"] = json!(created + 1);
    let mut stale: Journal = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(
        stale.drain(pid(), false, |_| panic!()).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    saved["started"] = json!(created);
    journal = serde_json::from_value(saved).unwrap();
    let mut events = poll(&mut journal, false);
    assert!(!journal.retry_antigravity_start(pid()));
    assert!(journal.unfinished());
    journal = reload(&journal);
    assert!(journal.unfinished());
    assert!(journal.reconnect_antigravity(pid() + 1).is_none());
    assert_eq!(journal.reconnect_antigravity(pid()), Some(ID));
    // The index can disappear briefly while the CLI still owns an active conversation.
    index
        .execute(
            "UPDATE conversation_summaries SET non_top_level=1 WHERE conversation_id=?1",
            [ID],
        )
        .unwrap();
    let mut lost = reload(&journal);
    assert!(lost.reconnect_antigravity(pid()).is_none());
    for _ in 0..3 {
        assert!(poll(&mut journal, false).is_empty());
        assert!(journal.unfinished());
    }
    journal = reload(&journal);
    assert!(journal.retrying_read());
    let mut stalled = reload(&journal);
    assert!((0..12).any(|_| stalled.drain(pid(), false, |_| {}).is_err()));
    assert!(lost.drain(pid(), true, |_| {}).is_err());
    index
        .execute(
            "UPDATE conversation_summaries SET non_top_level=0 WHERE conversation_id=?1",
            [ID],
        )
        .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(!journal.retrying_read());
    let (_, mut resumed) = interactive("antigravity", spec(Some(ID))).unwrap();
    assert!(resumed.unfinished());
    assert!(poll(&mut resumed, false).is_empty());
    assert!(resumed.unfinished());
    open()
        .execute("UPDATE steps SET status=3 WHERE idx=3", [])
        .unwrap();
    events.extend(poll(&mut journal, false));
    assert!(!journal.unfinished());
    check(&events, ID, "hello", "reply");
    assert!(events.iter().any(|event| matches!(event, Event::Item {
        content: Content::Tool(tool), status:Status::Done, parts:Some(parts), ..
    } if tool.name=="read" && parts.iter().any(|p| p.text=="ok"))));
    drop(holder);
    assert!(journal.reconnect_antigravity(pid()).is_none());
    assert!(journal.drain(pid(), false, |_| {}).is_err());
    let (resume, mut journal) = interactive("antigravity", spec(Some(ID))).unwrap();
    assert_eq!(arg(&resume, "--conversation"), ID);
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    let _holder = hold(&lock);
    index
        .execute(
            "UPDATE conversation_summaries SET not_fully_idle=1 WHERE conversation_id=?1",
            [ID],
        )
        .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    index
        .execute(
            "UPDATE conversation_summaries SET not_fully_idle=0 WHERE conversation_id=?1",
            [ID],
        )
        .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(!journal.unfinished());
    let mut rewound = reload(&journal);
    open()
        .execute("UPDATE steps SET step_payload=x'ff' WHERE idx=3", [])
        .unwrap();
    assert!(rewound.reconnect_antigravity(pid()).is_none());
    assert!(rewound.drain(pid(), false, |_| panic!()).is_err());
    open()
        .execute(
            "UPDATE steps SET step_payload=?1 WHERE idx=3",
            [b"\x08\x0f\x20\x03\xa2\x01\x07\x0a\x05reply".as_slice()],
        )
        .unwrap();
    open()
        .execute("INSERT INTO steps VALUES(4,15,3,0,x'ff')", [])
        .unwrap();
    assert!(journal.drain(pid(), true, |_| panic!()).is_err());
    fs::copy(path, home.join(format!("conversations/{OTHER}.db"))).unwrap();
    assert!(interactive("antigravity", spec(Some(OTHER))).is_err());
}

#[test]
fn a_verified_summary_can_precede_the_log_without_naming_the_session_twice() {
    let person = tempdir().unwrap();
    let spec = spec(person.path(), "grok", None);
    let home = spec.home.clone();
    let (launch, mut journal) = interactive("grok", spec).unwrap();
    let id = arg(&launch, "--session-id");
    let path = grok(&home, &launch.cwd, id);
    fs::remove_file(&path).unwrap();
    assert_eq!(poll(&mut journal, false), [Event::Session(id.into())]);
    journal = reload(&journal);
    put(
        &path,
        include_str!("stores/grok-updates.jsonl")
            .replace("01a2b80f-eaaf-7a22-a2bd-fc2eb68cd18f", id),
    );
    let events = poll(&mut journal, true);
    assert!(matches!(
        events.first(),
        Some(Event::TurnStarted { by_agent: false })
    ));
    assert!(!events.iter().any(|e| matches!(e, Event::Session(_))));
}

#[test]
fn an_initial_gemini_snapshot_is_distinct_from_a_rewind() {
    let person = tempdir().unwrap();
    let spec = spec(person.path(), "gemini", None);
    let home = spec.home.clone();
    let (launch, mut journal) = interactive("gemini", spec).unwrap();
    let id = arg(&launch, "--session-id");
    let project = home.join("tmp/tree");
    put(
        &home.join("projects.json"),
        json!({"projects":{(launch.cwd.to_str().unwrap()):"tree"}}).to_string(),
    );
    let path = project.join(format!("chats/session-{}.jsonl", &id[..8]));
    put(
        &path,
        format!("{}\n", json!({"sessionId":id,"kind":"main"})),
    );
    assert!(poll(&mut journal, false).is_empty());
    journal = reload(&journal);
    let set = format!(
        "{}\n",
        json!({"$set":{"messages":[{"id":"u","type":"user","content":"check"},{"type":"gemini","id":"a","content":"done"}]}})
    );
    append(&path, &set);
    let mut events = poll(&mut journal, false);
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    std::thread::sleep(Duration::from_secs(1));
    events.extend(poll(&mut journal, false));
    assert!(!journal.unfinished());
    check(&events, id, "check", "done");
    append(&path, set);
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
}

#[test]
fn ambiguous_or_unowned_locks_never_select_a_conversation() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "kimi", None);
    let (_, mut journal) = interactive("kimi", spec(person.path(), "kimi", None)).unwrap();
    let (_, mut unknown) = interactive("kimi", spec(person.path(), "kimi", None)).unwrap();
    kimi(&store.home, &store.cwd, &format!("session_{ID}"), pid());
    kimi(&store.home, &store.cwd, &format!("session_{OTHER}"), pid());
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
    assert!(unknown.drain(-1, true, |_| panic!()).is_err());
}

#[test]
fn an_in_place_rewrite_cannot_cross_the_handoff_offset() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "grok", Some(ID));
    let path = grok(&store.home, &store.cwd, ID);
    let records = include_str!("stores/grok-updates.jsonl")
        .replace("01a2b80f-eaaf-7a22-a2bd-fc2eb68cd18f", ID);
    put(&path, &records);
    let (_, journal) = interactive("grok", store).unwrap();
    let mut journal = reload(&journal);
    let mut equal = reload(&journal);
    put(&path, records.replace("SCENE RUN", "SCENE NEW"));
    assert!(equal.drain(pid(), false, |_| panic!()).is_err());
    put(
        &path,
        format!(
            "{}{}",
            records.replace("AgentMessageChunk", "OtherMessageChunk"),
            records
        ),
    );
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
}

#[test]
fn grok_keeps_background_work_until_the_explicit_notification() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "grok", None);
    let home = store.home.clone();
    let (launch, mut journal) = interactive("grok", store).unwrap();
    let id = arg(&launch, "--session-id");
    let path = grok(&home, &launch.cwd, id);
    let rows: Vec<_> = include_str!("fixtures/grok_woken.ndjson")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["out"].take())
        .filter(|row| row["params"]["sessionId"].is_string())
        .map(|mut row| {
            row["params"]["sessionId"] = id.into();
            row
        })
        .collect();
    let end = rows
        .iter()
        .position(|r| r["params"]["update"]["sessionUpdate"] == "turn_completed")
        .unwrap();
    let task = rows
        .iter()
        .position(|r| r["params"]["update"]["sessionUpdate"] == "task_completed")
        .unwrap();
    for row in &rows[..=end] {
        append(&path, format!("{row}\n"));
    }
    let events = poll(&mut journal, false);
    assert!(
        events
            .iter()
            .any(|e| matches!(e,Event::Background(v) if v.len()==1))
    );
    assert!(matches!(
        events.last(),
        Some(Event::TurnEnded(Outcome::Completed))
    ));
    journal = reload(&journal);
    append(
        &path,
        format!(
            "{}\n",
            json!({"method":"session/update","params":{"sessionId":id,"update":{"sessionUpdate":"user_message_chunk","content":{"text":"another"}}}})
        ),
    );
    let events = poll(&mut journal, false);
    assert!(!events.iter().any(|e| matches!(e, Event::Background(_))));
    for row in &rows[end + 1..=task] {
        append(&path, format!("{row}\n"));
    }
    let events = poll(&mut journal, false);
    assert!(events.contains(&Event::Background(vec![])));
    assert!(poll(&mut journal, false).is_empty());
}

#[test]
fn a_corrupt_tail_stops_the_partial_answer() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "grok", None);
    let home = store.home.clone();
    let (launch, mut journal) = interactive("grok", store).unwrap();
    let id = arg(&launch, "--session-id");
    let path = grok(&home, &launch.cwd, id);
    put(
        &path,
        include_str!("stores/grok-updates.jsonl")
            .replace("01a2b80f-eaaf-7a22-a2bd-fc2eb68cd18f", id),
    );
    let mut events = poll(&mut journal, false);
    append(&path, b"{broken\n");
    assert!(
        journal
            .drain(pid(), true, |batch| events.extend(batch))
            .is_err()
    );
    assert!(matches!(
        events.last(),
        Some(Event::TurnEnded(Outcome::Stopped))
    ));
    assert!(!events.contains(&Event::TurnEnded(Outcome::Completed)));
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Item {
            content: Content::Text(_),
            status: Status::Stopped,
            ..
        }
    )));
}

#[test]
fn opencode_retains_the_assistant_and_tracks_each_part_revision() {
    let person = tempdir().unwrap();
    let spec = || spec(person.path(), "opencode", Some(OPEN));
    let store = spec();
    let db = Connection::open(store.home.join("opencode.db")).unwrap();
    db.execute_batch(include_str!("stores/opencode.sql"))
        .unwrap();
    db.execute(
        "UPDATE session_v2 SET directory=?1",
        [store.cwd.to_str().unwrap()],
    )
    .unwrap();
    let (_, mut journal) = interactive("opencode", spec()).unwrap();
    db.execute(
        "UPDATE session_v2 SET time_busy=time_idle+1 WHERE id=?1",
        [OPEN],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES('assistant',?1,'assistant',301,0,0,?2)",
        (OPEN, r#"{"text":""}"#),
    )
    .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    let part = |ordinal: i64, t: i64, p: Value| {
        db.execute(
            "INSERT OR REPLACE INTO session_part VALUES('assistant',?1,?2,?3,NULL,0,?4,?5)",
            (OPEN, ordinal, p["type"].as_str().unwrap(), t, p.to_string()),
        )
        .unwrap();
    };
    part(0, 1, json!({"type":"text","text":"first"}));
    part(
        1,
        1,
        json!({"type":"tool","name":"read","id":"c","state":{"input":{},"status":"running"}}),
    );
    let events = poll(&mut journal, false);
    let key = events
        .iter()
        .find_map(|e| match e {
            Event::Item {
                key,
                content: Content::Text(t),
                ..
            } if t == "first" => Some(*key),
            _ => None,
        })
        .unwrap();
    let tool = events
        .iter()
        .find_map(|e| match e {
            Event::Item {
                key,
                content: Content::Tool(_),
                status: Status::Running,
                ..
            } => Some(*key),
            _ => None,
        })
        .unwrap();
    journal = reload(&journal);
    assert!(poll(&mut journal, false).is_empty());
    part(0, 1, json!({"type":"text","text":"final"}));
    let events = poll(&mut journal, false);
    assert!(
        matches!(events.as_slice(),[Event::Item{key:k,content:Content::Text(t),..}] if *k==key && t=="final")
    );
    db.execute(
        "UPDATE session_v2 SET time_idle=time_busy+1 WHERE id=?1",
        [OPEN],
    )
    .unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    part(
        1,
        2,
        json!({"type":"tool","name":"read","id":"c","state":{"input":{},"status":"completed","content":[{"text":"done"}]}}),
    );
    let events = poll(&mut journal, false);
    assert!(events.iter().any(|e|matches!(e,Event::Item{key:k,content:Content::Tool(_),status:Status::Done,..} if *k==tool)));
    assert_eq!(events.last(), Some(&Event::TurnEnded(Outcome::Completed)));
    assert!(!journal.unfinished());
    assert!(poll(&mut journal, false).is_empty());
    db.execute(
        "INSERT INTO session_message VALUES('u',?1,'user',302,0,0,?2)",
        (OPEN, r#"{"text":"hello"}"#),
    )
    .unwrap();
    db.execute(
        "UPDATE session_v2 SET idle_outcome='failed',time_idle=time_idle+1 WHERE id=?1",
        [OPEN],
    )
    .unwrap();
    assert_eq!(
        poll(&mut journal, false).last(),
        Some(&Event::TurnEnded(Outcome::Stopped))
    );
}

#[test]
fn opencode_rejects_a_replacement_between_preflight_and_first_poll() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "opencode", Some(OPEN));
    let db = Connection::open(store.home.join("opencode.db")).unwrap();
    db.execute_batch(include_str!("stores/opencode.sql"))
        .unwrap();
    db.execute(
        "UPDATE session_v2 SET directory=?1",
        [store.cwd.to_str().unwrap()],
    )
    .unwrap();
    let (_, mut journal) = interactive("opencode", store).unwrap();
    db.execute("DELETE FROM session_v2 WHERE id=?1", [OPEN])
        .unwrap();
    db.execute("INSERT INTO session_v2(id,project_id,slug,directory,version,time_created,time_updated)
        SELECT ?1,project_id,'replacement',directory,version,1798384380321,1798384380321 FROM session_v2 LIMIT 1",[OPEN]).unwrap();
    assert!(journal.drain(pid(), false, |_| panic!()).is_err());
}

#[test]
fn native_and_interactive_use_the_same_selected_xdg_account_on_resume() {
    for (engine, id) in [("muse", MUSE), ("opencode", OPEN)] {
        let person = tempdir().unwrap();
        let config = person.path().join("my config");
        let data = person.path().join("my data");
        let state = person.path().join("my state");
        let home = if engine == "muse" {
            config.join(engine)
        } else {
            data.join(engine)
        };
        let root = data.join(engine);
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&root).unwrap();
        let build = |resume| {
            let mut spec = spec(person.path(), engine, resume);
            spec.home.clone_from(&home);
            spec.env.retain(|(key, _)| key != "XDG_DATA_HOME");
            spec.env.extend([
                ("XDG_CONFIG_HOME".into(), config.clone().into()),
                ("XDG_DATA_HOME".into(), data.clone().into()),
                ("XDG_STATE_HOME".into(), state.clone().into()),
            ]);
            spec
        };
        let cwd = build(None).cwd;
        if engine == "muse" {
            let log = root.join(format!("sessions/2026/12/31/{id}/session.jsonl"));
            put(&log, "{}\n");
            let db = Connection::open(root.join("session-index.db")).unwrap();
            db.execute_batch(include_str!("stores/muse.sql")).unwrap();
            db.execute(
                "UPDATE sessions SET session_log_path=?1, workspace_root=?2",
                (log.to_str().unwrap(), cwd.to_str().unwrap()),
            )
            .unwrap();
        } else {
            let db = Connection::open(root.join("opencode.db")).unwrap();
            db.execute_batch(include_str!("stores/opencode.sql"))
                .unwrap();
            db.execute(
                "UPDATE session_v2 SET directory=?1",
                [cwd.to_str().unwrap()],
            )
            .unwrap();
        }
        let acp = bc_engine_acp::engines()
            .into_iter()
            .find(|a| a.name() == engine)
            .unwrap();
        for resume in [None, Some(id)] {
            let native = acp.session(build(resume)).unwrap().launch;
            let (tui, mut journal) = interactive(engine, build(resume)).unwrap();
            let back = acp.session(build(resume)).unwrap().launch;
            for (key, dir) in [
                ("XDG_DATA_HOME", &data),
                ("XDG_CONFIG_HOME", &config),
                ("XDG_STATE_HOME", &state),
            ] {
                for launch in [&native, &tui, &back] {
                    assert_eq!(var(&launch.env, key), Some(dir.as_os_str()));
                }
            }
            assert!(poll(&mut journal, false).is_empty());
        }
        let mut other = build(Some(id));
        other.home = spec(person.path(), engine, None).home;
        let native = acp.session(other).unwrap().launch;
        let key = if engine == "muse" {
            "XDG_CONFIG_HOME"
        } else {
            "XDG_DATA_HOME"
        };
        assert!(var(&native.env, key).is_none());
    }
}

#[test]
fn kimi_retries_a_lock_that_was_only_partly_written() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "kimi", None);
    let id = format!("session_{ID}");
    let (_, mut journal) = interactive("kimi", spec(person.path(), "kimi", None)).unwrap();
    kimi(&store.home, &store.cwd, &id, pid());
    let lock = store.home.join(format!("locks/sessions/{id}.lock"));
    let good = fs::read(&lock).unwrap();
    put(&lock, "{");
    assert!(poll(&mut journal, false).is_empty());
    put(&lock, good);
    assert!(matches!(poll(&mut journal,false).first(),Some(Event::Session(s)) if s==&id));
}

#[test]
fn kimi_retries_missing_directories_without_scanning_each_poll_and_drains_on_exit() {
    let person = tempdir().unwrap();
    let store = spec(person.path(), "kimi", None);
    let id = format!("session_{ID}");
    let (_, mut journal) = interactive("kimi", spec(person.path(), "kimi", None)).unwrap();
    let path = kimi(&store.home, &store.cwd, &id, pid());
    let folder = path.ancestors().nth(3).unwrap();
    let delayed = store.home.join("delayed");
    fs::rename(folder, &delayed).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    fs::rename(&delayed, folder).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(matches!(poll(&mut journal,true).first(),Some(Event::Session(s)) if s==&id));
}
