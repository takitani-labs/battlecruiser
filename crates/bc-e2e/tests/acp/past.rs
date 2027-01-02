use super::*;
use rusqlite::Connection;
use std::path::Path;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../bc-engine-acp/tests");

fn original(name: &str) -> String {
    let lines = fs::read_to_string(format!("{ROOT}/told/{name}.ndjson")).unwrap();
    let open: Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    open["open"]["tell"].as_str().unwrap().into()
}

fn store(home: &Home, name: &str, program: &str) -> String {
    let id = original(name);
    let folder = home.path("project");
    let project = if name == "grok" {
        let alias = home.path("alias");
        symlink(folder, &alias).unwrap();
        alias
    } else {
        folder
    }
    .display()
    .to_string();
    let sample = |file: &str| {
        fs::read_to_string(format!("{ROOT}/stores/{file}"))
            .unwrap()
            .replace("/home/me/project", &project)
    };
    let put = |at: &str, contents: &str| {
        let path = home.path(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    };
    let db = |at: &str| {
        let path = home.path(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        Connection::open(path)
            .unwrap()
            .execute_batch(&sample(&format!("{name}.sql")))
            .unwrap();
    };
    match name {
        "antigravity" => {
            db(".gemini/antigravity-cli/conversation_summaries.db");
            put(
                &format!(".gemini/antigravity-cli/conversations/{id}.db"),
                "data",
            );
        }
        "kimi" => put(
            &format!(".kimi-code/sessions/p/{id}/state.json"),
            &sample("kimi-state.json"),
        ),
        "grok" => put(
            &format!(".grok/sessions/p/{id}/summary.json"),
            &sample("grok-summary.json"),
        ),
        "gemini" => {
            put(".gemini/tmp/p/.project_root", &project);
            put(
                ".gemini/tmp/p/chats/session.jsonl",
                &sample("gemini-chat.jsonl"),
            );
        }
        "opencode" => db(".local/share/opencode/opencode.db"),
        "muse" => db(".local/share/muse/session-index.db"),
        _ => panic!(),
    }
    home.write(
        &format!("bin/{program}.fixture"),
        &format!("../told/{name}"),
    );
    id
}

fn list(w: &mut Window) -> Sessions {
    let Reply::Sessions(list) = w.call(Call::Sessions) else {
        panic!()
    };
    list
}

fn pick(name: &str, id: &str) -> Call {
    Call::Continue {
        engine: name.into(),
        session: id.into(),
        folder: None,
        title: None,
    }
}

#[test]
fn each_session_is_read_once_and_only_the_copy_gets_a_prompt_if_there_can_be_one() {
    let mut home = home("work");
    let mut w = launch(&mut home);
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    for (name, program, _) in AGENTS {
        let copies = !matches!(name, "gemini" | "muse");
        let account = shell.accounts.iter().find(|a| a.engine == name).unwrap();
        let id = store(&home, name, program);
        let list_before = list(&mut w);
        assert!(list_before.failed.is_empty(), "{:?}", list_before.failed);
        let row = list_before
            .sessions
            .iter()
            .find(|s| s.engine == name && s.id == id)
            .unwrap();
        assert_eq!(row.agent, account.agent);
        assert_eq!(row.copies, copies);
        assert_eq!(
            row.title,
            if matches!(name, "gemini" | "kimi" | "muse") {
                "SCENE RUN please"
            } else {
                "Title"
            }
        );
        assert!(row.blocked.is_none());
        assert!(w.result(pick("codex", &id)).is_err());
        let Reply::Thread(thread) = w.call(pick(name, &id)) else {
            panic!()
        };
        assert_eq!(w.call(pick(name, &id)), Reply::Thread(thread));
        assert!(!list(&mut w).sessions.iter().any(|s| s.id == id));
        let before = told(&home, program);
        assert_eq!(before.len(), 2);
        assert_eq!(before[0]["method"], "initialize");
        assert_eq!(before[1]["method"], "session/load");
        assert_eq!(before[1]["params"]["sessionId"], id);
        assert_eq!(before[1]["params"]["cwd"], row.folder);
        let mut t = w.open(thread);
        let n = match name {
            "grok" => 11,
            "antigravity" => 10,
            "gemini" => 6,
            _ => 9,
        };
        assert_eq!(t.page.turns.len(), n, "{name}");
        assert!(
            t.page
                .turns
                .iter()
                .all(|t| t.end.is_some() && t.account.is_none())
        );
        assert!(t.page.items.iter().all(|i| i.status != Status::Running));
        assert!(
            matches!(&t.page.items.last().unwrap().content, Content::Notice(Notice::Said{text,..}) if text.contains(&row.agent))
        );
        assert!(
            t.page
                .items
                .iter()
                .any(|i| matches!(&i.content,Content::Text(text) if text=="That failed."))
        );
        if name == "muse" {
            let edit = t
                .page
                .items
                .iter()
                .find(|i| matches!(&i.content,Content::Tool(t) if t.label=="Edit notes.txt"))
                .unwrap();
            assert!(edit.parts.iter().any(|p| p.format == Format::Diff));
        }
        let scene = if !copies {
            // The resume recording is from a different conversation.
            let scene = format!("{ROOT}/fixtures/{name}_resume.ndjson");
            let scene = fs::read_to_string(scene).unwrap();
            let open: Value = serde_json::from_str(scene.lines().next().unwrap()).unwrap();
            let resume = open["open"]["resume"].as_str().unwrap();
            home.write("resume.ndjson", &scene.replace(resume, &id));
            home.path("resume").display().to_string()
        } else {
            format!("{name}_copy")
        };
        home.write(&format!("bin/{program}.fixture"), &scene);
        w.call(Call::Send {
            by: None,
            thread,
            account: account.id,
            request: RequestId::new_v4(),
            was: Prompt::default(),
            prompt: "SCENE RUN again".into(),
        });
        w.fold(&mut t, |t| {
            t.page.turns.len() == n + 1 && t.page.turns[n].end.is_some()
        });
        assert_eq!(outcome(&t), &Outcome::Completed, "{name}");
        assert!(
            t.page.items.iter().any(|i| {
                i.turn == Some(t.page.turns[n].id)
                    && matches!(&i.content, Content::Text(text) if text == "It has 3 lines.")
            }),
            "{name}"
        );
        let all = told(&home, program);
        let prompt = all.last().unwrap();
        assert_eq!(prompt["method"], "session/prompt");
        let target = prompt["params"]["sessionId"].as_str().unwrap();
        let db = Connection::open(home.path("state/state.db")).unwrap();
        let saved: (String, Option<String>) = db
            .query_row(
                "SELECT session,copy_of FROM sessions WHERE thread=?",
                [thread.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(saved, (target.to_owned(), None));
        assert_eq!(target == id, !copies);
        if !copies {
            let opens = if name == "muse" {
                "session/resume"
            } else {
                "session/load"
            };
            assert_eq!(all[3]["method"], opens);
            assert_eq!(all[3]["params"]["sessionId"], id);
            assert_eq!(w.call(pick(name, &id)), Reply::Thread(thread));
        } else {
            assert_eq!(
                all[3]["method"],
                if name == "grok" {
                    "_x.ai/session/fork"
                } else {
                    "session/fork"
                }
            );
            if name == "grok" {
                let fork = &all[3]["params"];
                assert_eq!(fork["sourceCwd"], home.path("alias").to_str().unwrap());
                assert_eq!(fork["newCwd"], home.path("project").to_str().unwrap());
            }
            // The stand-in does not write the new conversation itself.
            match name {
                "antigravity" => home.write(
                    &format!(".gemini/antigravity-cli/conversations/{target}.db"),
                    "copy",
                ),
                "kimi" | "grok" => {
                    let (store, file) = if name == "kimi" {
                        (".kimi-code", "state.json")
                    } else {
                        (".grok", "summary.json")
                    };
                    let state = home
                        .read(&format!("{store}/sessions/p/{id}/{file}"))
                        .replace(&id, target);
                    fs::create_dir_all(home.path(&format!("{store}/sessions/p/{target}"))).unwrap();
                    home.write(&format!("{store}/sessions/p/{target}/{file}"), &state);
                }
                _ => {}
            }
        }
        let after = list(&mut w);
        assert_eq!(after.sessions.iter().any(|s| s.id == id), copies);
        assert!(!after.sessions.iter().any(|s| s.id == target));
    }
    home.stop(true);
}

fn silent(reload: bool) {
    let mut home = home("work");
    let id = store(&home, "grok", "grok");
    home.write("bin/grok.fixture", "silent");
    let mut w = launch(&mut home);
    w.request(pick("grok", &id));
    let pid = home.agent_pid("silent.pid");
    if reload {
        let daemon = Path::new(DAEMON);
        let mut after = home.hand_over(daemon, daemon);
        assert!(gone(pid));
        assert_eq!(list(&mut after).sessions.len(), 1);
        home.stop(true);
    } else {
        home.stop(false);
        assert!(gone(pid));
    }
    let db = Connection::open(home.path("state/state.db")).unwrap();
    let threads: i64 = db
        .query_row("SELECT count(*) FROM threads", [], |r| r.get(0))
        .unwrap();
    assert_eq!(threads, 0);
}

#[test]
fn a_handover_reaps_a_silent_reader() {
    silent(true);
}
#[test]
fn stopping_reaps_a_silent_reader() {
    silent(false);
}

#[test]
fn a_store_is_read_only_after_choosing_its_account_and_errors_leave_the_others_visible() {
    let mut home = home("work");
    let kimi = store(&home, "kimi", "kimi");
    let muse = store(&home, "muse", "muse");
    home.write(&format!(".kimi-code/sessions/p/{kimi}/state.json"), "{");
    fs::create_dir(home.path(".kimi-code/sessions/p/broken")).unwrap();
    home.write(".kimi-code/sessions/p/broken/state.json", "{");
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", "none")
        .env("PATH", home.path("bin"));
    let mut w = home.unconfigured(cmd);
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let before = list(&mut w);
    assert_eq!(before.unused, 6);
    assert!(before.sessions.is_empty() && before.failed.is_empty());
    let accounts = shell
        .accounts
        .iter()
        .map(|a| (a.id, matches!(a.engine.as_str(), "kimi" | "muse")))
        .collect();
    w.call(Call::Choose {
        accounts,
        search: true,
    });
    let after = list(&mut w);
    assert_eq!(after.unused, 4);
    assert_eq!(after.failed.len(), 1);
    assert_eq!(after.failed[0].0, "Kimi");
    let error = &after.failed[0].1;
    assert_eq!(error.matches("state.json").count(), 1);
    assert!(error.ends_with(", and 1 more"), "{error}");
    assert_eq!(after.sessions.len(), 1);
    assert_eq!(after.sessions[0].id, muse);
    home.stop(true);
}

#[test]
fn a_large_antigravity_session_is_read_in_parts() {
    use std::io::Write;

    let mut home = home("work");
    let id = store(&home, "antigravity", "agy");
    let folder = home.path(".gemini/antigravity-cli");
    fs::File::create(folder.join(format!("conversations/{id}.db")))
        .unwrap()
        .set_len(200_000_000)
        .unwrap();
    let title = "Revisão dos relatórios";
    Connection::open(folder.join("conversation_summaries.db"))
        .unwrap()
        .execute(
            "UPDATE conversation_summaries SET title=?1 WHERE conversation_id=?2",
            [title, &id],
        )
        .unwrap();
    let mut recording = fs::File::create(home.path("large.ndjson")).unwrap();
    let sample = fs::read_to_string(format!("{ROOT}/told/antigravity.ndjson")).unwrap();
    for line in sample.lines().take(4) {
        writeln!(recording, "{line}").unwrap();
    }
    for i in 0..1200 {
        for (kind, text) in [
            ("user", format!("question {i}")),
            ("agent", format!("answer {i} {}", "word ".repeat(2400))),
        ] {
            let update = serde_json::json!({"sessionUpdate":format!("{kind}_message_chunk"),"content":{"type":"text","text":text}});
            let frame = serde_json::json!({"out":{"method":"session/update","jsonrpc":"2.0","params":{"sessionId":id,"update":update}}});
            writeln!(recording, "{frame}").unwrap();
        }
    }
    writeln!(
        recording,
        "{}",
        serde_json::json!({"out":{"id":2,"result":{}}})
    )
    .unwrap();
    writeln!(recording, "{}", serde_json::json!({"exit":0})).unwrap();
    home.write("bin/agy.fixture", home.path("large").to_str().unwrap());
    let mut w = launch(&mut home);
    let sessions = list(&mut w).sessions;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].title, title);
    let Reply::Thread(thread) = w.call(pick("antigravity", &id)) else {
        panic!()
    };
    let t = w.open(thread);
    assert!(t.page.more.is_some());
    assert!(t.page.items.iter().any(
        |item| matches!(&item.content, Content::Text(text) if text.starts_with("answer 1199 "))
    ));
    let db = Connection::open(home.path("state/state.db")).unwrap();
    let turns: i64 = db
        .query_row("SELECT count(*) FROM turns", [], |row| row.get(0))
        .unwrap();
    assert_eq!(turns, 1200);
    home.stop(true);
}
