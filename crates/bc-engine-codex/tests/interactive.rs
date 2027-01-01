#![cfg(test)]

mod common;
#[path = "common/store.rs"]
mod store;

use bc_engine::{Event, Key, Spec};
use bc_engine_codex::{Codex, Journal};
use bc_proto::{Content, Outcome, Status, ToolKind};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use store::{PARTS, WHOLE, file, put, sample};
use tempfile::tempdir;

const OTHER: &str = "01a2b9c2-3c0c-7c62-b601-a6a4a4f3e61e";

fn spec(person: &Path) -> Spec {
    let mut spec = common::spec(person);
    fs::create_dir_all(&spec.home).unwrap();
    spec.cwd = person.join("work.tree with \"quotes\"");
    fs::create_dir_all(&spec.cwd).unwrap();
    spec
}

fn meta(id: &str, cwd: &Path) -> Value {
    let timestamp: String = rusqlite::Connection::open_in_memory()
        .unwrap()
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now')", [], |r| {
            r.get(0)
        })
        .unwrap();
    json!({"ordinal":0,"type":"session_meta","payload":{
        "id":id,"session_id":id,"source":"cli","thread_source":"user","timestamp":timestamp,
        "cwd":cwd,"history_mode":"paginated","cli_version":"0.180.0"
    }})
}

fn create(home: &Path, id: &str, row: Value) -> File {
    let path = file(home, id);
    put(&path, &format!("{row}\n"));
    File::options().append(true).open(path).unwrap()
}

fn event(payload: Value) -> Value {
    json!({"type":"event_msg","payload":payload})
}

fn item(id: &str, item: Value) -> Value {
    event(json!({"type":"item_completed","thread_id":id,"item":item}))
}

fn reload(journal: &Journal) -> Journal {
    serde_json::from_slice(&serde_json::to_vec(journal).unwrap()).unwrap()
}

#[test]
fn terminal_dialogs_survive_reload_and_clear_independently() {
    use bc_proto::terminal::PromptKind::*;
    let person = tempdir().unwrap();
    let (_, mut journal) = Codex::interactive(spec(person.path())).unwrap();
    let mut old = serde_json::to_value(&journal).unwrap();
    old.as_object_mut().unwrap().remove("dialogs");
    journal = serde_json::from_value(old).unwrap();
    assert_eq!(journal.prompt(), None);
    journal.program_status(b"state=blocked:app=codex:kind=question");
    journal.program_status(b"state=blocked:app=codex:kind=permission:id=startup/hooks");
    let mut journal = reload(&journal);
    assert_eq!(journal.prompt(), Some(Permission));
    journal.program_status(b"state=clear:id=startup/hooks");
    assert_eq!(journal.prompt(), Some(Question));
    journal.program_status(b"state=working:app=codex");
    assert_eq!(journal.prompt(), None);
    journal.program_status(b"state=blocked:app=codex:kind=auth");
    journal.program_status(b"state=idle:app=other");
    assert_eq!(journal.prompt(), Some(Auth));
    journal.program_status(b"state=clear");
    assert_eq!(journal.prompt(), None);
}

fn poll(journal: &mut Journal, last: bool) -> Vec<Event> {
    let mut events = Vec::new();
    let pid = if last { -1 } else { std::process::id() as i32 };
    assert!(
        !journal
            .drain(pid, last, |batch| events.extend(batch))
            .unwrap()
    );
    events
}

#[test]
fn interactive_uses_one_clean_account_and_an_invocation_scoped_toml_table() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    let home = spec.home.clone();
    let cwd = spec.cwd.clone();
    fs::write(cwd.join(".git"), "gitdir: ../common/worktrees/topic").unwrap();
    let original = "[projects.'/another']\ntrust_level = 'untrusted'\n";
    fs::write(home.join("config.toml"), original).unwrap();
    for k in [
        "OPENAI_API_KEY",
        "CODEX_HOME",
        "CODEX_THREAD_ID",
        "BATTLECRUISER_HOME",
        "NODE_OPTIONS",
    ] {
        spec.env.push((k.into(), "wrong".into()));
    }
    spec.model = Some("gpt-6".into());
    spec.effort = Some("xhigh".into());
    let (launch, _) = Codex::interactive(spec).unwrap();
    assert_eq!(launch.program, std::env::current_exe().unwrap());
    assert_eq!(launch.cwd, cwd);
    assert_eq!(
        launch.env,
        [
            ("HOME".into(), person.path().into()),
            ("CODEX_HOME".into(), home.clone().into())
        ]
    );
    let args: Vec<_> = launch.args.iter().map(|s| s.to_str().unwrap()).collect();
    assert_eq!(
        &args[..6],
        [
            "--no-daemon",
            "--cd",
            cwd.to_str().unwrap(),
            "--sandbox",
            "danger-full-access",
            "-c"
        ]
    );
    let config: toml::Table = toml::from_str(args[6]).unwrap();
    let approvals = &config["approval_policy"]["granular"];
    assert_eq!(approvals["mcp_elicitations"].as_bool(), Some(true));
    for key in [
        "sandbox_approval",
        "rules",
        "skill_approval",
        "request_permissions",
    ] {
        assert_eq!(approvals[key].as_bool(), Some(false));
    }
    assert_eq!(args[7], "-c");
    let trust: toml::Table = toml::from_str(args[8]).unwrap();
    let projects = trust["projects"].as_table().unwrap();
    assert_eq!(projects.len(), 1);
    let real = cwd.canonicalize().unwrap();
    assert_eq!(
        projects[real.to_str().unwrap()]["trust_level"].as_str(),
        Some("trusted")
    );
    assert_eq!(
        &args[9..],
        [
            "--model",
            "gpt-6",
            "-c",
            r#"model_reasoning_effort="xhigh""#
        ]
    );
    assert_eq!(
        fs::read_to_string(home.join("config.toml")).unwrap(),
        original
    );
}

#[test]
fn invalid_choices_copies_and_unavailable_sessions_cannot_start_a_new_session() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    let other = sample(person.path(), "elsewhere");
    let bad = |spec: &Spec| assert!(Codex::interactive(common::copy(spec)).is_err());
    for id in ["--last", "latest", "", "not-an-id", "../other", PARTS] {
        spec.resume = Some(id.into());
        bad(&spec);
    }
    let path = file(&spec.home, PARTS);
    put(&path, &store::read("whole.jsonl"));
    bad(&spec);
    let mut child = meta(PARTS, &spec.cwd);
    child["payload"]["source"] = json!({"subagent":{"thread_spawn":{}}});
    put(&path, &child.to_string());
    bad(&spec);
    fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(file(&other, PARTS), &path).unwrap();
        bad(&spec);
        fs::remove_file(&path).unwrap();
    }
    let packed = path.with_extension("jsonl.zst");
    put(&packed, "packed");
    bad(&spec);
    let mut original = common::copy(&spec);
    original.home = other;
    assert!(Codex::interactive(common::copy(&original)).is_ok());
    original.copy_of = Some(PARTS.into());
    assert!(Codex::interactive(original).is_err());
    spec.resume = None;
    spec.model = Some("--last".into());
    bad(&spec);
    spec.model = None;
    spec.effort = Some("low\0".into());
    bad(&spec);
    spec.effort = None;
    spec.mode = Some("plan".into());
    assert!(Codex::interactive(spec).is_err());
}

#[test]
fn resume_refuses_to_skip_a_partial_record() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.home = sample(person.path(), "chosen");
    spec.resume = Some(WHOLE.into());
    let mut file = File::options()
        .append(true)
        .open(file(&spec.home, WHOLE))
        .unwrap();
    file.write_all(br#"{"type":"event_msg""#).unwrap();
    assert!(Codex::interactive(spec).is_err());
}

#[test]
fn background_work_stays_visible_until_each_call_or_agent_finishes() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let mut file = create(&spec.home, WHOLE, meta(WHOLE, &spec.cwd));
    let mut emit = |value: Value| writeln!(file, "{value}").unwrap();
    emit(event(json!({"type":"task_started"})));
    emit(
        json!({"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"slow","arguments":r#"{"cmd":"sleep 5"}"#}}),
    );
    let child = |kind| {
        item(
            WHOLE,
            json!({"type":"SubAgentActivity","id":"s","kind":kind,"agent_thread_id":"other","agent_path":"/root/worker"}),
        )
    };
    emit(child("started"));
    emit(event(json!({"type":"task_complete"})));
    let events = poll(&mut journal, false);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Background(tasks) if tasks.len()==2))
    );
    let mut journal = reload(&journal);
    emit(child("completed"));
    let events = poll(&mut journal, false);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Background(tasks) if tasks == &["sleep 5"]))
    );
    emit(
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"slow","output":"ok"}}),
    );
    assert!(poll(&mut journal, false).contains(&Event::Background(vec![])));
}

#[test]
fn resume_pins_the_exact_session_at_eof_and_reads_legacy_output_in_place() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.home = sample(person.path(), "chosen");
    let path = file(&spec.home, WHOLE);
    spec.resume = Some(WHOLE.into());
    let (launch, mut journal) = Codex::interactive(spec).unwrap();
    let args = launch.args;
    assert!(args.ends_with(&["resume".into(), WHOLE.into()]));
    assert!(!args.iter().any(|arg| arg == "--model" || arg == "--last"));
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    let mut output = File::options().append(true).open(path).unwrap();
    assert_eq!(poll(&mut journal, false), [Event::Session(WHOLE.into())]);
    assert!(!journal.unfinished());
    for payload in [
        json!({"type":"task_started"}),
        json!({"type":"user_message","message":"Run it"}),
    ] {
        writeln!(output, "{}", event(payload)).unwrap();
    }
    writeln!(output, "{}", json!({"type":"response_item","payload":{"type":"function_call","name":"exec_command","call_id":"call","arguments":r#"{"cmd":"ls"}"#}})).unwrap();
    let first = poll(&mut journal, false);
    assert!(matches!(&first[..], [
        Event::TurnStarted { by_agent: false },
        Event::Item { content: Content::User(u), .. },
        Event::Item { key: Key(2), status: Status::Running, content: Content::Tool(tool), .. }
    ] if u.text == "Run it" && tool.detail == "ls"));
    journal = reload(&journal);
    writeln!(output, "{}", json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"call","output":"one"}})).unwrap();
    writeln!(
        output,
        "{}",
        event(json!({"type":"agent_message","message":"Done"}))
    )
    .unwrap();
    write!(
        output,
        "{}",
        event(json!({"type":"task_complete","last_agent_message":"Done"}))
    )
    .unwrap();
    drop(output);
    let last = poll(&mut journal, true);
    assert!(matches!(&last[..], [
        Event::Item { key: Key(2), status: Status::Done, parts: Some(parts), .. },
        Event::Item { content: Content::Text(t), .. },
        Event::TurnEnded(Outcome::Completed)
    ] if parts[0].text == "one" && t == "Done"));
    assert!(poll(&mut journal, true).is_empty());
}

#[cfg(unix)]
#[test]
fn resume_ignores_an_unrelated_writer_when_the_tui_only_reads_the_rollout() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    if let Some(path) = std::env::var_os("TEST_CODEX_PICKER") {
        let _picker = File::open(path).unwrap();
        println!("picker ready");
        std::io::stdin().read_line(&mut String::new()).unwrap();
        return;
    }
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.home = sample(person.path(), "chosen");
    spec.resume = Some(WHOLE.into());
    let path = file(&spec.home, WHOLE);
    let (_, mut journal) = Codex::interactive(spec).unwrap();
    let mut output = File::options().append(true).open(&path).unwrap();
    let mut tui = Command::new(std::env::current_exe().unwrap())
        .args([
            "--nocapture",
            "--exact",
            "resume_ignores_an_unrelated_writer_when_the_tui_only_reads_the_rollout",
        ])
        .env("TEST_CODEX_PICKER", &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = tui.id() as i32;
    let mut ready = BufReader::new(tui.stdout.take().unwrap());
    assert!(
        (&mut ready)
            .lines()
            .any(|line| line.unwrap().ends_with("picker ready"))
    );
    assert!(!journal.drain(pid, false, |_| panic!()).unwrap());
    writeln!(
        output,
        "{}",
        event(json!({"type":"user_message","message":"Elsewhere"}))
    )
    .unwrap();
    let mut journal = reload(&journal);
    let changed = journal.drain(pid, false, |_| panic!());
    assert_eq!(journal.switched(pid), None);
    drop(tui.stdin.take());
    assert!(tui.wait().unwrap().success());
    assert!(changed.is_err());
    assert!(journal.drain(pid, true, |_| panic!()).is_err());
}

#[test]
fn an_older_handoff_needs_live_proof_and_establishes_a_new_cursor_anchor() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.resume = Some(WHOLE.into());
    let mut output = create(&spec.home, WHOLE, meta(WHOLE, &spec.cwd));
    writeln!(output, "{}", event(json!({"type":"task_complete"}))).unwrap();
    let (_, mut journal) = Codex::interactive(spec).unwrap();
    assert_eq!(poll(&mut journal, false), [Event::Session(WHOLE.into())]);
    let mut old = serde_json::to_value(&journal).unwrap();
    old.as_object_mut().unwrap().remove("owned");
    old["session"].as_object_mut().unwrap().remove("anchor");
    let mut journal: Journal = serde_json::from_value(old).unwrap();
    assert!(reload(&journal).drain(-1, true, |_| panic!()).is_err());
    assert!(poll(&mut journal, false).is_empty());
    output
        .set_len(output.metadata().unwrap().len() - 1)
        .unwrap();
    write!(output, " ").unwrap();
    assert!(journal.drain(-1, true, |_| panic!()).is_err());
}

#[test]
fn a_verified_resume_cannot_lose_its_writer_and_keep_following() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.home = sample(person.path(), "chosen");
    spec.resume = Some(WHOLE.into());
    let path = file(&spec.home, WHOLE);
    let (_, mut journal) = Codex::interactive(spec).unwrap();
    let output = File::options().append(true).open(&path).unwrap();
    assert_eq!(poll(&mut journal, false), [Event::Session(WHOLE.into())]);
    drop(output);
    let _picker = File::open(path).unwrap();
    let mut journal = reload(&journal);
    assert!(
        journal
            .drain(std::process::id() as i32, false, |_| panic!())
            .is_err()
    );
}

#[test]
fn a_rewrite_at_the_resume_or_live_cursor_detaches_even_if_the_file_grows() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.resume = Some(WHOLE.into());
    let path = file(&spec.home, WHOLE);
    let header = meta(WHOLE, &spec.cwd);
    let record = item(
        WHOLE,
        json!({"type":"AgentMessage","id":"a","content":[{"text":"first"}]}),
    );
    let history = format!("{header}\n");
    let original = format!("{history}{record}\n");
    for resume in [true, false] {
        for grow in [true, false] {
            put(&path, if resume { &original } else { &history });
            let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
            let mut output = File::options().append(true).open(&path).unwrap();
            if !resume {
                writeln!(output, "{record}").unwrap();
                assert!(matches!(
                    &poll(&mut journal, false)[..],
                    [Event::Session(_), Event::Item { .. }]
                ));
            }
            let mut journal = reload(&journal);
            output.set_len(0).unwrap();
            write!(output, "{}", original.replace("first", "other")).unwrap();
            if grow {
                writeln!(output, "{}", event(json!({"type":"task_started"}))).unwrap();
            }
            assert!(
                journal
                    .drain(std::process::id() as i32, false, |_| panic!())
                    .is_err()
            );
        }
    }
}

#[test]
fn the_tui_owns_its_rollout_even_with_a_subagent_and_a_concurrent_cli() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let home = spec.home.clone();
    let cwd = spec.cwd.clone();
    let (_, mut journal) = Codex::interactive(spec).unwrap();
    let mut child = meta(PARTS, &cwd);
    child["payload"]["thread_source"] = "subagent".into();
    child["payload"]["source"] = json!({"subagent":{"thread_spawn":{"parent_thread_id":WHOLE}}});
    child["payload"]["session_id"] = WHOLE.into();
    let _child = create(&home, PARTS, child);
    let _other_account = create(&person.path().join("elsewhere"), WHOLE, meta(WHOLE, &cwd));
    drop(create(&home, OTHER, meta(OTHER, &cwd)));
    let _picker = File::open(file(&home, OTHER)).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let mut output = create(&home, WHOLE, meta(WHOLE, &cwd));
    assert_eq!(poll(&mut journal, false), [Event::Session(WHOLE.into())]);
    writeln!(output, "{}", event(json!({"type":"task_started"}))).unwrap();
    writeln!(
        output,
        "{}",
        item(
            WHOLE,
            json!({"type":"UserMessage","id":"u","content":[{"type":"text","text":"Check it"}]})
        )
    )
    .unwrap();
    let response = item(
        WHOLE,
        json!({"type":"AgentMessage","id":"a","content":[{"type":"Text","text":"All done"}]}),
    )
    .to_string();
    write!(output, "{}", &response[..37]).unwrap();
    let first = poll(&mut journal, false);
    assert!(matches!(&first[..], [
        Event::TurnStarted { by_agent: false },
        Event::Item { key: Key(1), content: Content::User(u), .. }
    ] if u.text == "Check it"));
    let mut journal = reload(&journal);
    assert!(poll(&mut journal, false).is_empty());
    writeln!(output, "{}", &response[37..]).unwrap();
    writeln!(output, "{}", item(WHOLE, json!({"type":"CommandExecution","id":"cmd","command":["ls"],"exit_code":0,"status":"completed"}))).unwrap();
    drop(output);
    let last = poll(&mut journal, true);
    assert!(matches!(&last[..], [
        Event::Item { key: Key(2), content: Content::Text(t), .. },
        Event::Item { key: Key(3), content: Content::Tool(tool), .. },
        Event::TurnEnded(Outcome::Stopped)
    ] if t == "All done" && tool.kind == ToolKind::Command));
}

#[test]
fn two_main_sessions_or_a_switched_thread_stop_the_reader() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let (_, mut other) = Codex::interactive(common::copy(&spec)).unwrap();
    let (_, mut wrong_thread) = Codex::interactive(common::copy(&spec)).unwrap();
    let pid = std::process::id() as i32;
    let mut main = create(&spec.home, WHOLE, meta(WHOLE, &spec.cwd));
    poll(&mut journal, false);
    let second = create(&spec.home, PARTS, meta(PARTS, &spec.cwd));
    for reader in [&mut other, &mut journal] {
        assert!(reader.drain(pid, false, |_| panic!()).is_err());
    }
    assert_eq!(other.switched(pid), None);
    assert_eq!(journal.switched(pid).as_deref(), Some(PARTS));
    drop(second);
    assert_eq!(journal.switched(pid), None);
    poll(&mut wrong_thread, false);
    writeln!(
        main,
        "{}",
        item(
            PARTS,
            json!({"type":"UserMessage","content":[{"text":"Elsewhere"}]})
        )
    )
    .unwrap();
    assert!(wrong_thread.drain(pid, false, |_| panic!()).is_err());
    assert_eq!(wrong_thread.switched(pid), None);
}

#[test]
fn after_detach_only_a_unique_writable_main_rollout_identifies_a_switch() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let pid = std::process::id() as i32;
    let main = create(&spec.home, WHOLE, meta(WHOLE, &spec.cwd));
    assert_eq!(poll(&mut journal, false), [Event::Session(WHOLE.into())]);
    drop(main);
    let mut child = meta(PARTS, &spec.cwd);
    child["payload"]["source"] = json!({"subagent":{"thread_spawn":{"parent_thread_id":WHOLE}}});
    let _child = create(&spec.home, PARTS, child);
    let _foreign = create(&person.path().join("other"), OTHER, meta(OTHER, &spec.cwd));
    drop(create(&spec.home, OTHER, meta(OTHER, &spec.cwd)));
    let _picker = File::open(file(&spec.home, OTHER)).unwrap();
    assert!(journal.drain(pid, false, |_| panic!()).is_err());
    assert_eq!(journal.switched(pid), None);
    let next = File::options()
        .append(true)
        .open(file(&spec.home, OTHER))
        .unwrap();
    let journal = reload(&journal);
    assert_eq!(journal.switched(pid).as_deref(), Some(OTHER));
    assert_eq!(journal.switched(-1), None);
    drop(next);
    assert_eq!(journal.switched(pid), None);
}

#[test]
fn an_abandoned_partial_header_cannot_be_completed_by_another_writer() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let path = file(&spec.home, WHOLE);
    let header = meta(WHOLE, &spec.cwd).to_string();
    put(&path, &header[..20]);
    let writer = File::options().append(true).open(&path).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    assert!(journal.unfinished());
    drop(writer);
    put(&path, &format!("{header}\n"));
    for last in [false, true] {
        let pid = if last { -1 } else { std::process::id() as i32 };
        assert!(reload(&journal).drain(pid, last, |_| panic!()).is_err());
    }
}

#[test]
fn reload_finishes_a_partial_header_then_exit_drains_multiple_batches_once() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let path = file(&spec.home, WHOLE);
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let header = meta(WHOLE, &spec.cwd).to_string();
    put(&path, &header[..20]);
    let mut output = File::options().append(true).open(&path).unwrap();
    assert!(poll(&mut journal, false).is_empty());
    let mut journal = reload(&journal);
    writeln!(output, "{}", &header[20..]).unwrap();
    assert_eq!(poll(&mut journal, false), [Event::Session(WHOLE.into())]);
    for n in 0..300 {
        writeln!(
            output,
            "{}",
            item(
                WHOLE,
                json!({"type":"AgentMessage","id":n.to_string(),"content":[{"text":n.to_string()}]})
            )
        )
        .unwrap();
    }
    drop(output);
    let mut events = vec![];
    // A timer can fire after the PTY process exits but before the exit is delivered.
    let mut saved = serde_json::to_value(&journal).unwrap();
    saved["process"][0] = json!(i32::MAX);
    let mut journal: Journal = serde_json::from_value(saved).unwrap();
    assert!(
        journal
            .drain(i32::MAX, false, |batch| events.extend(batch))
            .unwrap()
    );
    let mut journal = reload(&journal);
    events.extend(poll(&mut journal, true));
    assert_eq!(events.len(), 300);
    for (n, event) in events.iter().enumerate() {
        assert!(
            matches!(event, Event::Item { content: Content::Text(text), .. } if *text == n.to_string())
        );
    }
}

#[test]
fn a_missing_or_replaced_rollout_never_becomes_another_conversation() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    assert!(journal.drain(-1, true, |_| panic!()).is_err());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let output = create(&spec.home, PARTS, meta(PARTS, &spec.cwd));
    assert_eq!(poll(&mut journal, false), [Event::Session(PARTS.into())]);
    fs::remove_file(file(&spec.home, PARTS)).unwrap();
    drop(create(&spec.home, PARTS, meta(PARTS, &spec.cwd)));
    drop(output);
    assert!(journal.drain(-1, true, |_| panic!()).is_err());
}

#[cfg(unix)]
#[test]
fn node_wraps_codex() {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    // Use this test executable for both processes. Only the child has the rollout open.
    let mut process = Command::new(std::env::current_exe().unwrap());
    let args = ["--exact", "node_wraps_codex"];
    if let Some(rollout) = std::env::var_os("TEST_CODEX_ROLLOUT") {
        if std::env::var_os("TEST_CODEX_CHILD").is_some() {
            let _writer = File::options().append(true).open(rollout).unwrap();
            std::io::stdin().read_line(&mut String::new()).unwrap();
        } else {
            let status = process
                .arg0("codex")
                .args(args)
                .env("TEST_CODEX_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success());
        }
        return;
    }
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let path = file(&spec.home, WHOLE);
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let header = meta(WHOLE, &spec.cwd);
    put(&path, &format!("{header}\n"));
    let mut node = process
        .arg0("node")
        .arg("/bin/codex.js")
        .args(args)
        .env("TEST_CODEX_ROLLOUT", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = vec![];
    while events.is_empty() && Instant::now() < deadline {
        journal
            .drain(node.id() as i32, false, |batch| events.extend(batch))
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(node.stdin.take());
    assert!(node.wait().unwrap().success());
    assert_eq!(events, [Event::Session(WHOLE.into())]);
}

#[test]
fn the_cli_index_must_agree_with_the_selected_account_even_when_both_have_the_id() {
    let person = tempdir().unwrap();
    let mut spec = spec(person.path());
    spec.home = sample(person.path(), "selected");
    spec.resume = Some(PARTS.into());
    let other = sample(person.path(), "other");
    let index = store::index(&spec.home);
    let target = |home: &Path, archived: bool| {
        index
            .execute(
                "UPDATE threads SET rollout_path=?1, archived=?2 WHERE id=?3",
                rusqlite::params![file(home, PARTS).to_str().unwrap(), archived, PARTS],
            )
            .unwrap();
        Codex::interactive(common::copy(&spec))
    };
    assert!(target(&other, false).is_err());
    assert!(target(&spec.home, true).is_err());
    let (_, mut journal) = target(&spec.home, false).unwrap();
    let mut output = File::options()
        .append(true)
        .open(file(&spec.home, PARTS))
        .unwrap();
    assert_eq!(poll(&mut journal, false), [Event::Session(PARTS.into())]);
    writeln!(
        output,
        "{}",
        item(
            PARTS,
            json!({"type":"AgentMessage","id":"a","content":[{"text":"new"}]})
        )
    )
    .unwrap();
    assert!(
        matches!(&poll(&mut journal, false)[..], [Event::Item { content: Content::Text(text), .. }] if text == "new")
    );
    output.set_len(0).unwrap();
    assert!(journal.drain(-1, true, |_| panic!()).is_err());
}

#[test]
fn unknown_storage_keeps_only_a_verified_id_and_detaches() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
    let mut header = meta(PARTS, &spec.cwd);
    header["payload"]["history_mode"] = "future".into();
    let mut output = create(&spec.home, PARTS, header);
    writeln!(output, "{}", event(json!({"type":"task_started"}))).unwrap();
    let mut events = vec![];
    let result = journal.drain(std::process::id() as i32, false, |batch| {
        events.extend(batch)
    });
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(events, [Event::Session(PARTS.into())]);
}

#[test]
fn only_a_main_cli_header_for_the_chosen_workspace_can_identify_a_new_session() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    for (field, value) in [
        ("cwd", json!(person.path())),
        ("id", json!(WHOLE)),
        ("session_id", json!(WHOLE)),
        ("thread_source", json!("tui_side_chat")),
        ("source", json!("exec")),
        ("forked_from_id", json!(WHOLE)),
        ("timestamp", json!("2001-01-01T10:00:00.000Z")),
        ("timestamp", json!("2100-01-01T10:00:00.000Z")),
        ("timestamp", json!("invalid")),
        ("timestamp", Value::Null),
    ] {
        let (_, mut journal) = Codex::interactive(common::copy(&spec)).unwrap();
        let mut header = meta(PARTS, &spec.cwd);
        header["payload"][field] = value;
        let _output = create(&spec.home, PARTS, header);
        assert!(
            journal
                .drain(std::process::id() as i32, false, |_| panic!())
                .is_err()
        );
    }
}

#[test]
fn resume_before_the_first_prompt_cannot_replay_undated_history() {
    let person = tempdir().unwrap();
    let spec = spec(person.path());
    let mut old = meta(PARTS, &spec.cwd);
    old["payload"].as_object_mut().unwrap().remove("timestamp");
    let path = file(&spec.home, PARTS);
    put(
        &path,
        &format!("{old}\n{}\n", event(json!({"type":"task_started"}))),
    );
    let (_, mut journal) = Codex::interactive(spec).unwrap();
    let _writer = File::options().append(true).open(path).unwrap();
    let pid = std::process::id() as i32;
    assert!(journal.drain(pid, false, |_| panic!()).is_err());
    assert_eq!(journal.switched(pid).as_deref(), Some(PARTS));
}
