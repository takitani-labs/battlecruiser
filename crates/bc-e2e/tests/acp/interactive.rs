use super::*;
use bc_proto::terminal::{Call as Pty, Input, Key, Size};
use rusqlite::Connection;
use serde_json::json;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const AGY: &str = "0bc9598d-dce7-426a-8234-f99709b6eb47";
const MUSE: &str = "01a2b812-9dc5-7be1-8bb4-5bdcdef6e55d";

fn file(path: PathBuf, data: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    path
}

fn append(path: PathBuf, answer: String) -> Box<dyn FnOnce()> {
    Box::new(move || {
        let mut log = fs::OpenOptions::new().append(true).open(path).unwrap();
        writeln!(log, "{answer}").unwrap();
    })
}

/// Write the prompt, let the actual PTY process hold the session, and return the action that saves the answer.
fn session(home: &Home, program: &str) -> (String, Box<dyn FnOnce()>) {
    let args = home.read(&format!("args-{program}"));
    let arg = |flag| {
        args.lines()
            .skip_while(|a| *a != flag)
            .nth(1)
            .unwrap()
            .to_owned()
    };
    let cwd = home.path("project");
    let folder = cwd.to_str().unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let hold = |path| symlink(path, home.path("writer")).unwrap();
    match program {
        "kimi" => {
            let id = format!("session_{AGY}");
            let dir = home.path(&format!(".kimi-code/sessions/wd_project/{id}"));
            file(dir.join("state.json"), &json!({"id":id,"cwd":cwd,"createdAt":now.as_millis(),"agents":{"main":{"type":"main"}}}).to_string());
            let log = file(
                dir.join("agents/main/wire.jsonl"),
                "{\"type\":\"turn.prompt\",\"origin\":{\"kind\":\"user\"},\"input\":\"hello\"}\n",
            );
            hold(log.clone());
            (id, append(log, r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"reply"}}}
{"type":"turn.ended","reason":"completed"}"#.into()))
        }
        "muse" => {
            let root = home.path(".local/share/muse");
            let row = |kind, payload: Value| json!({"stream":{"kind":"session","id":MUSE},"payload_type":kind,"payload":payload});
            let user = row(
                "runtime.user_intent.accepted",
                json!({"source_session_id":MUSE,"semantic_kind":{"kind":"chat"},"refill_blocks":[{"kind":"text","text":"hello"}]}),
            );
            let log = file(
                root.join(format!("sessions/2026/12/31/{MUSE}/session.jsonl")),
                &format!("{user}\n"),
            );
            let db = Connection::open(root.join("session-index.db")).unwrap();
            db.execute_batch(include_str!("../../../bc-engine-acp/tests/stores/muse.sql"))
                .unwrap();
            db.execute(
                "UPDATE sessions SET session_log_path=?1,workspace_root=?2,created_at_us=?3",
                (log.to_str().unwrap(), folder, now.as_micros() as i64),
            )
            .unwrap();
            hold(log.clone());
            let run = |event| row("runtime.session", json!({"kind":"run","event":event}));
            let text = run(json!({"kind":"assistant_message_committed","text":"reply"}));
            let end = run(json!({"kind":"terminal","terminal":"completed"}));
            (MUSE.into(), append(log, format!("{text}\n{end}")))
        }
        "gemini" => {
            let id = arg("--session-id");
            let project = home.path(".gemini/tmp/test");
            file(project.join(".project_root"), folder);
            let header = json!({"sessionId":id,"kind":"main"});
            let user = json!({"type":"user","content":"hello"});
            let log = file(
                project.join(format!("chats/session-{}.jsonl", &id[..8])),
                &format!("{header}\n{user}\n"),
            );
            hold(log.clone());
            (
                id,
                append(
                    log,
                    json!({"type":"gemini","id":"answer","content":"reply"}).to_string(),
                ),
            )
        }
        "agy" => {
            let root = home.path(".gemini/antigravity-cli");
            let index = Connection::open(root.join("conversation_summaries.db")).unwrap();
            index
                .execute_batch(include_str!(
                    "../../../bc-engine-acp/tests/stores/antigravity.sql"
                ))
                .unwrap();
            index
                .execute(
                    "UPDATE conversation_summaries SET workspace_uris=?1",
                    [json!([format!("file://{folder}")]).to_string()],
                )
                .unwrap();
            fs::create_dir_all(root.join("conversations")).unwrap();
            let db = Connection::open(root.join(format!("conversations/{AGY}.db"))).unwrap();
            db.execute_batch("CREATE TABLE trajectory_meta(cascade_id TEXT);
                CREATE TABLE steps(idx INTEGER PRIMARY KEY,step_type INTEGER,status INTEGER,step_format INTEGER,step_payload BLOB);
                INSERT INTO steps VALUES(0,14,3,0,x'080e20039a0107120568656c6c6f')").unwrap();
            db.execute("INSERT INTO trajectory_meta VALUES(?1)", [AGY])
                .unwrap();
            hold(file(root.join(format!("presence/{AGY}.lock")), ""));
            (
                AGY.into(),
                Box::new(move || {
                    db.execute(
                        "INSERT INTO steps VALUES(1,15,3,0,x'080f2003a201070a057265706c79')",
                        [],
                    )
                    .unwrap();
                }),
            )
        }
        "opencode" => {
            let id = arg("--session");
            let tmp = home.path("initial.db");
            let db = Connection::open(&tmp).unwrap();
            db.execute_batch(
                &include_str!("../../../bc-engine-acp/tests/stores/opencode.sql")
                    .replace("ses_d47f01661ffeSWRKIWXWBlyuPx", &id),
            )
            .unwrap();
            db.execute(
                "UPDATE session_v2 SET directory=?1,time_busy=time_idle+1",
                [folder],
            )
            .unwrap();
            db.execute("DELETE FROM session_message", []).unwrap();
            db.execute(
                r#"INSERT INTO session_message VALUES('u',?1,'user',1,0,0,'{"text":"hello"}')"#,
                [&id],
            )
            .unwrap();
            drop(db);
            let path = home.path(".local/share/opencode/opencode.db");
            fs::rename(tmp, &path).unwrap();
            home.write("writer", "");
            (
                id.clone(),
                Box::new(move || {
                    let db = Connection::open(path).unwrap();
                    db.execute(r#"INSERT INTO session_message VALUES('a',?1,'assistant',2,0,0,'{"content":[{"type":"text","text":"reply"}],"finish":"stop"}')"#,[id]).unwrap();
                    db.execute("UPDATE session_v2 SET time_idle=time_busy+1", [])
                        .unwrap();
                }),
            )
        }
        _ => unreachable!(),
    }
}

#[test]
fn hybrid_waits_for_antigravity_to_finish_starting_after_it_enables_paste() {
    let mut home = home("work");
    let mut w = terminals(&mut home);
    let project = w.project(&home);
    home.write(
        "terminal antigravity",
        r#"#!/bin/sh
set -eu
printf '%s\n' "$@" > "$HOME/args-agy"
stty raw -echo min 0 time 5
printf '\033[?2004hsigning in'
dd bs=18 count=1 > "$HOME/early" 2>/dev/null
stty min 1 time 0
printf 'ready'
head -c18 > "$HOME/typed"
while ! test -f "$HOME/writer"; do sleep 0.02; done
exec 3>>"$HOME/writer"
exec sleep 60
"#,
    );
    let call = Call::StartInteractive {
        project,
        request: RequestId::new_v4(),
        config: config(3),
        was: Prompt::default(),
        prompt: "hello".into(),
        worktree: false,
        approach: None,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    until(WAIT, || home.path("typed").exists().then_some(()));
    assert_eq!(home.read("early"), "");
    until(WAIT, || (home.read("typed").len() == 18).then_some(()));
    assert_eq!(home.read("typed"), "\x1b[200~hello\x1b[201~\r");
    let (_, finish) = session(&home, "agy");
    finish();
    let t = ended(&mut w, T, 1);
    assert!(t.live.pending.is_empty());
    assert!(t.live.interactive.is_some_and(|o| o.recorded));
    assert_eq!(crate::text(&t), "reply");
    assert_eq!(
        w.call(Call::CloseThread {
            thread: T,
            stop: false
        }),
        Reply::Done
    );
    home.stop(true);
}

#[test]
fn switching_acp_to_native_preserves_the_terminal_session_for_the_next_prompt() {
    for (account, (_, program, _)) in (1..)
        .zip(AGENTS)
        .filter(|(_, (_, program, _))| *program != "grok")
    {
        let mut home = home("resume");
        home.write("prompt", "");
        let mut w = terminals(&mut home);
        let project = w.project(&home);
        assert_eq!(
            w.call(Call::Interact {
                place: Place::NewIn(project),
                config: config(account),
                worktree: false
            }),
            Reply::Thread(T)
        );
        let mut t = w.open(T);
        w.fold(&mut t, |t| t.live.interactive.is_some_and(|o| o.ready));
        let instance = t.live.interactive.unwrap().instance;
        let pty = |call| Call::AgentTerminal { instance, call };
        w.call(pty(Pty::Show(Size {
            columns: 80,
            rows: 24,
        })));
        w.call(pty(Pty::Input(Input::Text("hello".into()))));
        w.call(pty(Pty::Input(Input::Key {
            key: Key::Enter,
            mods: Default::default(),
        })));
        until(WAIT, || home.path("typed").exists().then_some(()));
        let (id, finish) = session(&home, program);
        w.fold(&mut t, |t| {
            !t.page.turns.is_empty() || t.live.interactive.is_none_or(|o| o.detached)
        });
        assert!(
            t.page
                .items
                .iter()
                .any(|i| matches!(&i.content,Content::User(p) if p.text=="hello")),
            "{program}: {t:?}"
        );
        let back = || Call::ReturnToNative { instance };
        assert_eq!(
            w.result(back()).unwrap_err().code,
            ErrorCode::Busy,
            "{program}"
        );
        finish();
        let t = ended(&mut w, T, 1);
        assert_eq!(crate::text(&t), "reply", "{program}");
        if program == "gemini" {
            assert!(w.result(back()).unwrap_err().message.contains("Gemini"));
        }
        assert_eq!(w.call(back()), Reply::Done, "{program}");
        assert_eq!(w.call(send(2, account)), Reply::Done);
        assert_eq!(
            outcome(&ended(&mut w, T, 2)),
            &Outcome::Completed,
            "{program}"
        );
        let calls = told(&home, program);
        let prompt = calls
            .iter()
            .find(|c| c["method"] == "session/prompt")
            .unwrap();
        assert_eq!(prompt["params"]["sessionId"], id, "{program}");
        home.stop(true);
    }
}
