use super::*;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use std::path::PathBuf;

pub const ID: &str = "00000000-0000-4000-8000-000000000001";
const RECORDED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../bc-engine-claude/tests/fixtures/past"
);

/// Where Claude Code keeps the sessions that ran in this folder.
fn sessions(home: &Home, account: &str, folder: &str) -> PathBuf {
    let folder = home.path(folder).display().to_string();
    let name = folder.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    home.path(account).join("projects").join(name)
}

/// The recorded session, as if it had run in `folder`.
pub fn put(home: &Home, account: &str, folder: &str, id: &str) -> PathBuf {
    put_one(home, account, folder, id, "tools")
}

fn put_one(home: &Home, account: &str, folder: &str, id: &str, name: &str) -> PathBuf {
    let recorded = fs::read_to_string(format!("{RECORDED}/{name}.jsonl")).unwrap();
    let folder_name = home.path(folder).display().to_string();
    let file = recorded.replace("/home/dev/demo", &folder_name);
    let dir = sessions(home, account, folder);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}.jsonl"));
    fs::write(&path, file).unwrap();
    path
}

fn list(w: &mut Window) -> Vec<Session> {
    let Reply::Sessions(sessions) = w.call(Call::Sessions) else {
        panic!()
    };
    sessions.sessions
}

pub fn continues(w: &mut Window, id: &str) -> ThreadId {
    let session = id.into();
    let Reply::Thread(thread) = w.call(Call::Continue {
        engine: "claude".into(),
        session,
        folder: None,
        title: None,
    }) else {
        panic!()
    };
    thread
}

pub fn message(thread: ThreadId, n: u128) -> Call {
    let Call::Send {
        request,
        account,
        was,
        prompt,
        ..
    } = send(n, 1)
    else {
        panic!()
    };
    Call::Send {
        by: None,
        request,
        thread,
        account,
        was,
        prompt,
    }
}

pub fn arguments(home: &Home) -> Vec<String> {
    let launch: Value = serde_json::from_str(&home.read(&format!("{WORK}/launch.json"))).unwrap();
    let args = launch["args"].as_array().unwrap().iter();
    let args = args.map(|arg| arg.as_str().unwrap().to_owned());
    let is_about = |arg: &String| !arg.starts_with("--resume") && !arg.starts_with("--fork");
    let from = args.clone().take_while(is_about).count();
    args.skip(from).collect()
}

#[test]
fn a_session_goes_on_in_a_thread_and_stays_as_it_was() {
    let mut home = accounts("resume_other_account", "resume_other_account");
    let file = put(&home, WORK, "project", ID);
    let before = (
        fs::read(&file).unwrap(),
        file.metadata().unwrap().modified(),
    );
    let mut w = launch(&mut home);
    let mut other = home.window();
    shell(&mut other);
    let found = list(&mut w);
    let [session] = &found[..] else {
        panic!("{found:?}")
    };
    assert_eq!(session.id, ID);
    assert_eq!(session.folder, home.path("project").display().to_string());
    assert!(session.person && !session.running && session.blocked.is_none());
    assert!(!session.title.is_empty());

    let thread = continues(&mut w, ID);
    // Everybody else hears of it as well.
    let news = until(WAIT, || match other.message() {
        ServerMsg::Thread(news) => Some(news),
        _ => None,
    });
    assert_eq!((news.id, news.title), (thread, session.title.clone()));
    assert_eq!(list(&mut w), []);
    let t = w.open(thread);
    let turns = t.page.turns.len();
    assert!(turns > 1 && t.page.turns.iter().all(|turn| turn.account.is_none()));
    let first = Content::User("Remember the word KIWI and reply with exactly: ok".into());
    assert_eq!(t.page.items[0].content, first);
    let calls = t.page.items.iter().filter(|i| !i.parts.is_empty());
    for call in calls {
        for part in 0..call.parts.len() as u32 {
            let item = call.id;
            assert!(matches!(w.call(Call::Body { item, part }), Reply::Body(_)));
        }
    }

    // Nothing of it is lost between two daemons.
    home.stop(true);
    let mut w = launch(&mut home);
    assert_eq!(continues(&mut w, ID), thread);
    let mut now = w.open(thread);
    assert_eq!(now, t);
    for (n, resumes) in [
        (
            1,
            vec!["--resume", ID, "--allow-account-switch", "--fork-session"],
        ),
        (
            2,
            vec![
                "--resume",
                "12a530d5-0056-4587-adad-c716ae14d3e9",
                "--allow-account-switch",
            ],
        ),
    ] {
        w.call(message(thread, n));
        w.fold(&mut now, |t| {
            t.page.turns.len() == turns + n as usize && t.page.turns.last().unwrap().end.is_some()
        });
        assert_eq!(outcome(&now), &Outcome::Completed);
        assert_eq!(arguments(&home), resumes);
        let force = true;
        w.call(Call::Stop { thread, force });
    }
    assert_eq!(now.page.turns.last().unwrap().account, Some(AccountId(1)));
    let after = (
        fs::read(&file).unwrap(),
        file.metadata().unwrap().modified(),
    );
    assert!(after.0 == before.0 && after.1.unwrap() == before.1.unwrap());
    assert_eq!(list(&mut w), found);
    let again = continues(&mut w, ID);
    assert_ne!(again, thread);
    assert_eq!(w.open(again).page.turns.len(), turns);
    home.stop(true);
}

#[test]
fn the_pictures_of_a_session_are_kept_when_it_goes_on() {
    let mut home = accounts("resume_other_account", "resume_other_account");
    let file = put_one(&home, WORK, "project", ID, "tool_shapes");
    let mut w = launch(&mut home);
    let thread = continues(&mut w, ID);
    let t = w.open(thread);
    let [album] = &t.albums[..] else {
        panic!("{:?}", t.albums)
    };
    let kept = album.looks[0].kept.clone().unwrap();
    assert_eq!((kept.width, kept.height), (40, 30));
    // The daemon has it, whatever becomes of the session.
    fs::remove_file(file).unwrap();
    let Reply::Data(data) = w.call(Call::Picture {
        id: kept.id,
        small: false,
    }) else {
        panic!()
    };
    let file = BASE64_STANDARD.decode(data).unwrap();
    assert_eq!(file.len() as u64, kept.bytes);
    home.stop(true);
}

#[test]
fn a_session_that_cannot_be_continued_says_why() {
    let mut home = accounts("tools", "tools");
    let id = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    fs::create_dir(home.path("gone")).unwrap();
    put(&home, WORK, "gone", &id(1));
    fs::remove_dir(home.path("gone")).unwrap();
    put(&home, SECOND, "project", &id(2));
    fs::create_dir(home.path("app")).unwrap();
    let file = put(&home, WORK, "app", &id(3));
    fs::write(
        file,
        r#"{"type":"last-prompt","leafUuid":null,"lastPrompt":"look"}"#,
    )
    .unwrap();
    let mut w = launch(&mut home);
    let accounts = shell(&mut w).accounts;
    // One is new and nobody chose it, and in one nobody is signed in any more.
    let new = ".claude-profiles/new";
    put(&home, new, "project", &id(5));
    home.write(&format!("{new}/settings.json"), "{}");
    fs::remove_file(home.path(SECOND).join("settings.json")).unwrap();
    w.call(Call::LookForAccounts);
    until(WAIT, || match w.message() {
        // It can also come for something else, from before.
        ServerMsg::Account(account) if account.id == accounts[1].id => {
            (!account.present).then_some(())
        }
        _ => None,
    });
    assert_eq!(shell(&mut w).accounts.len(), 3);
    let mut found = list(&mut w);
    found.sort_by(|a, b| a.id.cmp(&b.id));
    let blocked: Vec<_> = found.iter().map(|s| (s.id.clone(), s.blocked)).collect();
    let expected = [
        (id(1), Some(Blocked::NoFolder)),
        (id(2), Some(Blocked::NoAccount)),
    ];
    assert_eq!(blocked, expected);
    let gone = home.path("gone").display().to_string();
    let not_there = "This session is not there any more.";
    let file = sessions(&home, WORK, "gone").join(id(1));
    for (session, why) in [
        (id(1), format!("The folder of this session is gone: {gone}")),
        (id(2), "None of your accounts can open this session.".into()),
        (id(3), not_there.into()),
        (id(4), not_there.into()),
        (id(5), not_there.into()),
        (String::new(), not_there.into()),
        ("../../x".into(), not_there.into()),
        (file.display().to_string(), not_there.into()),
    ] {
        let error = w
            .result(Call::Continue {
                engine: "claude".into(),
                session,
                folder: None,
                title: None,
            })
            .unwrap_err();
        assert_eq!((error.code, error.message), (ErrorCode::NotFound, why));
    }
    let now = shell(&mut w);
    assert!(now.threads.is_empty());
    assert!(!home.path("gone").exists());
    // From here on it is in use.
    let new = now.accounts.iter().find(|a| a.used.is_none()).unwrap();
    w.call(Call::Choose {
        accounts: vec![(new.id, true)],
        search: true,
    });
    let found = list(&mut w).into_iter().find(|s| s.id == id(5));
    assert_eq!(found.unwrap().blocked, None);
    home.stop(true);
}

/// `turns` turns with a call and an answer of some length.
pub fn long(home: &Home, id: &str, turns: usize) -> PathBuf {
    let cwd = home.path("project").display().to_string();
    let mut parent = Value::Null;
    let mut n = 0;
    let mut file = String::new();
    let mut row = |kind: &str, message: Value| {
        n += 1;
        let uuid = format!("00000000-0000-4000-9000-{n:012}");
        let row = json!({"type": kind, "uuid": uuid, "parentUuid": parent, "isSidechain": false,
            "timestamp": "2026-12-26T13:41:02.628Z", "sessionId": id, "cwd": cwd,
            "entrypoint": "cli", "message": message});
        parent = uuid.into();
        file += &row.to_string();
        file.push('\n');
    };
    for turn in 0..turns {
        let call = format!("toolu_{turn}");
        row(
            "user",
            json!({"role": "user", "content": format!("question {turn}")}),
        );
        row(
            "assistant",
            json!({"id": format!("a{turn}"), "role": "assistant", "model": "claude-x",
            "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": call, "name": "Bash",
            "input": {"command": "cat log", "description": "Read the log"}}]}),
        );
        row(
            "user",
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": call,
            "content": "a line of the log\n".repeat(400)}]}),
        );
        row(
            "assistant",
            json!({"id": format!("b{turn}"), "role": "assistant", "model": "claude-x",
            "stop_reason": "end_turn", "content": [{"type": "text",
            "text": format!("answer {turn} {}", "word ".repeat(200))}]}),
        );
    }
    let dir = sessions(home, WORK, "project");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}.jsonl"));
    fs::write(&path, file).unwrap();
    path
}

pub fn count(home: &Home, table: &str) -> i64 {
    let db = rusqlite::Connection::open(home.path("state/state.db")).unwrap();
    let count = format!("SELECT count(*) FROM {table}");
    db.query_row(&count, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_daemon_that_is_killed_while_it_reads_leaves_no_half_thread() {
    const TURNS: usize = 4000;
    let session = || Call::Continue {
        engine: "claude".into(),
        session: ID.into(),
        folder: None,
        title: None,
    };
    let killed = || {
        let mut home = accounts("tools", "tools");
        long(&home, ID, TURNS);
        let mut w = launch(&mut home);
        let mut other = home.window();
        shell(&mut other);
        w.request(session());
        until(WAIT, || {
            matches!(other.message(), ServerMsg::Project(_)).then_some(())
        });
        home.kill();
        // A machine that holds this test up for long lets the daemon come to the end.
        (count(&home, "sessions") == 0).then_some(home)
    };
    let mut home = (0..9).find_map(|_| killed()).unwrap();
    assert_eq!(count(&home, "threads"), 1);

    let mut w = launch(&mut home);
    assert!(shell(&mut w).threads.is_empty());
    for table in ["threads", "turns", "items", "bodies"] {
        assert_eq!(count(&home, table), 0, "{table}");
    }
    assert_eq!(list(&mut w).len(), 1);
    // Now it can finish, also if who asked has gone.
    let mut other = home.window();
    shell(&mut other);
    w.request(session());
    drop(w);
    let news = until(WAIT, || match other.message() {
        ServerMsg::Thread(news) => Some(news),
        _ => None,
    });
    assert_eq!(count(&home, "turns"), TURNS as i64);
    assert_eq!(count(&home, "items"), 3 * TURNS as i64 + 1);
    let t = other.open(news.id);
    let last = format!("question {}", TURNS - 1);
    assert_eq!(users(&t).last(), Some(&last.as_str()));
    home.stop(true);
}

#[test]
fn a_session_in_a_worktree_goes_on_in_the_project_of_its_repository() {
    let mut home = accounts("resume_other_account", "resume_other_account");
    crate::worktree::commit(&home);
    let path = home.path("project-wt/fix");
    let add = ["worktree", "add", "--quiet", "-b", "fix"];
    let add = [&add[..], &[path.to_str().unwrap()]].concat();
    crate::worktree::git(&home, "project", &add);
    put(&home, WORK, "project-wt/fix", ID);
    let mut w = launch(&mut home);
    let project = w.project(&home);
    let thread = continues(&mut w, ID);
    let shell = shell(&mut w);
    let [row] = &shell.threads[..] else { panic!() };
    assert_eq!((row.id, row.project), (thread, project));
    assert_eq!(shell.projects.len(), 1);
    let worktree = bc_proto::Worktree {
        branch: Some("fix".into()),
        base: Some("master".into()),
        folder: path.display().to_string(),
        removed: false,
    };
    assert_eq!(row.worktree, Some(worktree));
    // The agent goes on where it was.
    w.call(message(thread, 1));
    w.ended();
    let launch: Value = serde_json::from_str(&home.read(&format!("{WORK}/launch.json"))).unwrap();
    assert_eq!(launch["cwd"], path.display().to_string());
    home.stop(true);
}
