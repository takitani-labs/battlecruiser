mod commands;
mod interactive;

use super::support::*;
use bc_proto::*;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt as _;
use std::{fs, process::Command};

pub const CLAUDE: &str = env!("CARGO_BIN_EXE_fake-claude");
pub const WORK: &str = ".claude-profiles/work";
const SECOND: &str = ".claude-profiles/zebra";

pub fn accounts(first: &str, second: &str) -> Home {
    let home = Home::new("");
    for (path, fixture) in [(WORK, first), (SECOND, second)] {
        fs::create_dir_all(home.path(path)).unwrap();
        home.write(&format!("{path}/settings.json"), "{}");
        home.write(&format!("{path}/fixture"), fixture);
    }
    home
}

pub fn launch(home: &mut Home) -> Window {
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", CLAUDE);
    home.spawn(cmd)
}

fn start(fixture: &str) -> (Home, Window) {
    let mut home = accounts(fixture, "resume_other_account");
    let mut w = launch(&mut home);
    w.start(&home);
    (home, w)
}

pub fn outcome(t: &Transcript) -> &Outcome {
    &t.page.turns.last().unwrap().end.as_ref().unwrap().outcome
}

fn users(t: &Transcript) -> Vec<&str> {
    t.page
        .items
        .iter()
        .filter_map(|i| match &i.content {
            Content::User(prompt) => Some(prompt.text.as_str()),
            _ => None,
        })
        .collect()
}

/// What Claude was told, its greeting aside.
fn told(home: &Home, account: &str) -> Vec<Value> {
    let all = home.read(&format!("{account}/told.ndjson"));
    let lines = all.lines().map(|l| serde_json::from_str(l).unwrap());
    lines
        .filter(|l: &Value| l["request"]["subtype"] != "initialize")
        .collect()
}

fn prompt(n: u128) -> Value {
    let mut content = vec![];
    if n == 1 {
        content.push(json!({"type":"text","text":DEFAULT_AGENT_HINT}));
    }
    content.push(json!({"type":"text","text":format!("m{n}")}));
    json!({"type": "user", "uuid": RequestId::from_u128(n), "parent_tool_use_id": null,
        "message": {"role": "user", "content": content}})
}

fn enable_checks(home: &Home) {
    let project = home.path("project").canonicalize().unwrap();
    let machines = json!({"auto_checks":true, "hosts":[
        {"name":"builder","ssh":"build","projects":{(project.to_str().unwrap()):"/repo"}}
    ]});
    home.write("state/machines.json", &machines.to_string());
}

#[test]
fn an_open_native_session_gets_the_new_auto_checks_preference_in_context() {
    let (mut home, mut w) = start("tools");
    w.ended();
    enable_checks(&home);
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let t = w.ended();
    assert_eq!(users(&t), ["m1", "m2"]);
    let messages = told(&home, WORK);
    assert_eq!(messages[0], prompt(1));
    assert_eq!(
        messages[1]["message"]["content"],
        json!([
            {"type":"text","text":machines::CHECK_HINT},
            {"type":"text","text":"m2"}
        ])
    );
    home.stop(true);
}

fn tool_started(w: &mut Window) {
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page
            .items
            .iter()
            .any(|item| matches!(&item.content, Content::Tool(tool) if !tool.detail.is_empty()))
    });
}

pub fn shell(w: &mut Window) -> Shell {
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    shell
}

#[test]
fn replay_matches_input_kinds_remaps_ids_and_preserves_exit_and_stderr() {
    use std::io::Write as _;
    use std::process::Stdio;
    let home = accounts("signed_out", "bad_flag");
    let run = |account: &str, inputs: &[Value]| {
        let mut child = Command::new(CLAUDE)
            .env_clear()
            .env("CLAUDE_CONFIG_DIR", home.path(account))
            .current_dir(home.path("project"))
            .arg("--verbose")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for line in inputs {
            writeln!(stdin, "{line}").unwrap();
        }
        drop(stdin);
        child.wait_with_output().unwrap()
    };
    let id = RequestId::new_v4();
    let init =
        json!({"type":"control_request","request_id":"new","request":{"subtype":"initialize"}});
    let user = json!({"type":"user","uuid":id});
    let output = run(WORK, &[init.clone(), user.clone()]);
    let frames = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(frames[0]["response"]["request_id"], "new");
    assert!(
        frames
            .iter()
            .any(|frame| frame["command_uuid"] == id.to_string())
    );
    assert_eq!(output.status.code(), Some(1));
    let bad = run(SECOND, &[init.clone(), user.clone()]);
    assert_eq!(bad.stderr, b"error: unknown option '--no-such-flag'\n");
    assert_eq!(bad.status.code(), Some(1));
    let wrong = run(WORK, std::slice::from_ref(&user));
    assert!(wrong.stdout.is_empty() && !wrong.status.success());

    home.write(&format!("{WORK}/fixture"), "background_command");
    let output = run(WORK, &[init, user]);
    assert!(output.status.success());
    let frames = String::from_utf8(output.stdout).unwrap();
    assert!(frames.contains(r#""total_cost_usd":0.0024000000000000002"#));
}

#[test]
fn calls_have_the_recorded_parts_in_reading_order() {
    let (mut home, mut w) = start("tools");
    let first = w.ended();
    assert_eq!(super::text(&first), "pong");
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let t = w.ended();
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(users(&t), ["m1", "m2"]);
    let mut parts = vec![];
    for item in &t.page.items {
        let Content::Tool(tool) = &item.content else {
            continue;
        };
        assert_eq!(item.status, Status::Done);
        for (index, part) in item.parts.iter().enumerate() {
            let Reply::Body(text) = w.call(Call::Body {
                item: item.id,
                part: index as u32,
            }) else {
                panic!()
            };
            assert_eq!(part.bytes, text.len() as u64);
            parts.push((tool.name.as_str(), part.format, text));
        }
    }
    assert_eq!(
        parts,
        [
            (
                "Read",
                Format::Source { from: 1 },
                "alpha\nbeta\ngamma\n".into()
            ),
            ("Bash", Format::Command, "wc -l notes.txt".into()),
            ("Bash", Format::Output, "3 notes.txt".into()),
            (
                "Edit",
                Format::Diff,
                "@@ -1,3 +1,3 @@\n alpha\n-beta\n+BETA\n gamma\n".into()
            ),
        ]
    );
    home.stop(true);
}

#[test]
fn a_question_reaches_the_window_and_the_choice_reaches_claude() {
    let (mut home, mut w) = start("question");
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.live.asks.is_empty());
    let ask = &t.live.asks[0];
    let Ask::Questions(q) = &ask.ask else {
        panic!()
    };
    assert_eq!(q[0].text, "Do you prefer tabs or spaces?");
    let answer = Answer::Choices(vec![vec![q[0].choices[1].label.clone()]]);
    assert_eq!(
        w.call(Call::Answer {
            thread: T,
            ask: ask.id,
            answer
        }),
        Reply::Done
    );
    let done = w.ended();
    assert!(done.live.asks.is_empty());
    assert_eq!(super::text(&done), "Spaces");
    let told = told(&home, WORK);
    assert_eq!(told[0], prompt(1));
    assert_eq!(
        told[1]["response"]["response"]["updatedInput"]["answers"][&q[0].text],
        "Spaces"
    );
    home.stop(true);
}

#[test]
fn interrupt_stops_the_tool_and_the_session_can_continue() {
    let (mut home, mut w) = start("interrupt");
    tool_started(&mut w);
    assert_eq!(
        w.call(Call::Stop {
            thread: T,
            force: false
        }),
        Reply::Done
    );
    let stopped = w.ended();
    assert_eq!(outcome(&stopped), &Outcome::Stopped);
    assert_eq!(stopped.page.items.last().unwrap().status, Status::Stopped);
    w.call(send(2, 1));
    assert_eq!(super::text(&w.ended()), "still here");
    home.stop(true);
}

#[test]
fn messages_join_the_turn_in_which_the_agent_reads_them() {
    let (mut home, mut w) = start("messages_while_tool");
    tool_started(&mut w);
    for n in 2..=4 {
        assert_eq!(w.call(send(n, 1)), Reply::Done);
    }
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.len() == 2 && t.page.turns[1].end.is_some()
    });
    assert_eq!(users(&t), ["m1", "m2", "m3", "m4"]);
    assert_eq!(told(&home, WORK), [1, 2, 3, 4].map(prompt));
    assert!(t.live.pending.is_empty());
    let turns = &t.page.turns;
    let ids = t
        .page
        .items
        .iter()
        .filter(|i| matches!(i.content, Content::User(_)))
        .map(|i| i.turn.unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids, [turns[0].id, turns[0].id, turns[0].id, turns[1].id]);
    home.stop(true);
}

#[test]
fn a_cancelled_message_never_becomes_a_user_item() {
    let (mut home, mut w) = start("take_back");
    tool_started(&mut w);
    w.call(send(2, 1));
    let pending = w.open(T).live.pending;
    assert_eq!(pending.len(), 1);
    let back = Call::TakeBack {
        thread: T,
        request: pending[0].request,
    };
    assert_eq!(w.call(back.clone()), Reply::Done);
    assert_eq!(w.result(back).unwrap_err().code, ErrorCode::Gone);
    let t = w.open(T);
    assert!(t.live.pending.is_empty());
    assert_eq!(users(&t), ["m1"]);
    assert!(t.page.turns[0].end.is_none());
    let told = told(&home, WORK);
    assert_eq!(told[..2], [1, 2].map(prompt));
    let cancel = json!({"subtype": "cancel_async_message", "message_uuid": pending[0].request});
    assert_eq!(told[2]["request"], cancel);
    home.stop(false);
}

#[test]
fn background_completion_starts_an_agent_turn() {
    let (mut home, mut w) = start("background_command_wakes");
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.len() == 2 && t.page.turns[1].end.is_some()
    });
    assert_eq!(users(&t), ["m1"]);
    assert!(!t.page.turns[0].by_agent && t.page.turns[1].by_agent);
    assert!(t.live.background.is_empty());
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert!(super::text(&t).starts_with("The background command finished"));
    home.stop(true);
}

#[test]
fn missing_login_names_the_right_account() {
    let (mut home, mut w) = start("signed_out");
    assert_eq!(
        outcome(&w.ended()),
        &Outcome::Failed(Failure::SignedOut {
            command: "CLAUDE_CONFIG_DIR=~/.claude-profiles/work claude auth login".into()
        })
    );
    assert_eq!(shell(&mut w).threads[0].state, State::Failed);
    home.stop(true);
}

#[test]
fn an_account_is_signed_in_to_by_its_own_agent() {
    let mut home = accounts("signed_out", "signed_out");
    // It ends without the program that it started.
    let launcher = home.path("launcher");
    fs::write(
        &launcher,
        format!("#!/bin/sh\n'{CLAUDE}' \"$@\"\nexit $?\n"),
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", launcher);
    let mut w = home.spawn(cmd);
    let accounts = shell(&mut w).accounts;
    let [work, other] = [WORK, SECOND].map(|path| {
        let at = home.path(path);
        let found = accounts.iter().find(|a| at == *a.home).unwrap();
        assert!(found.signs_in);
        found.id
    });
    let sign_in = |account| Call::SignIn { account };
    let message = |answer: Result<Reply, CallError>| answer.unwrap_err().message;

    home.write(&format!("{WORK}/login"), "");
    assert_eq!(w.result(sign_in(work)), Ok(Reply::Done));
    assert!(!home.path(SECOND).join("login.pid").exists());
    home.write(&format!("{WORK}/login"), "Login failed: no network");
    assert_eq!(message(w.result(sign_in(work))), "Login failed: no network");
    w.call(Call::Choose {
        accounts: vec![(other, false)],
        search: false,
    });
    assert_eq!(message(w.result(sign_in(other))), "Not found.");
    assert!(!home.path(SECOND).join("login.pid").exists());

    // The second time takes the place of the first, which another window began.
    home.write(&format!("{WORK}/login"), "waits");
    fs::remove_file(home.path(WORK).join("login.pid")).unwrap();
    let waits = |home: &Home, before: i32| {
        until(WAIT, || {
            let pid = fs::read_to_string(home.path(WORK).join("login.pid")).ok()?;
            pid.parse().ok().filter(|pid| *pid != before)
        })
    };
    let mut first = home.window();
    first.request(sign_in(work));
    let begun = waits(&home, 0);
    w.request(sign_in(work));
    let ServerMsg::Reply { result, .. } = first.message() else {
        panic!()
    };
    assert_eq!(result.unwrap_err().code, ErrorCode::Gone);
    let again = waits(&home, begun);
    until(WAIT, || gone(begun).then_some(()));
    assert!(!gone(again));
    home.stop(true);
    until(WAIT, || gone(again).then_some(()));
}

#[test]
fn limit_reaches_the_account_and_thread() {
    let (mut home, mut w) = start("usage_limit");
    for n in 2..=3 {
        assert_eq!(outcome(&w.ended()), &Outcome::Completed);
        w.call(send(n, 1));
    }
    let until = Some(1_798_087_480_000);
    assert_eq!(
        outcome(&w.ended()),
        &Outcome::Failed(Failure::Limit {
            name: "5-hour limit".into(),
            until
        })
    );
    let state = shell(&mut w);
    assert_eq!(state.accounts[0].limited_until, until);
    assert_eq!(state.threads[0].state, State::Limited { until });
    home.stop(true);
}

#[test]
fn switching_profiles_resumes_in_the_project_or_reports_a_missing_session() {
    for fixture in ["resume_other_account", "resume_missing"] {
        let (mut home, mut w) = start("tools");
        assert_eq!(super::text(&w.ended()), "pong");
        home.write(&format!("{SECOND}/fixture"), fixture);
        let config = Config {
            mode: None,
            account: AccountId(2),
            model: Some("opus".into()),
            effort: Some("high".into()),
            teleport: None,
            ultracode: true,
        };
        assert_eq!(w.call(Call::Configure { thread: T, config }), Reply::Done);
        assert_eq!(w.call(send(2, 2)), Reply::Done);
        let t = w.ended();
        let launch: Value =
            serde_json::from_str(&home.read(&format!("{SECOND}/launch.json"))).unwrap();
        assert_eq!(launch["cwd"], home.path("project").to_str().unwrap());
        assert_eq!(
            launch["args"],
            json!([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--permission-mode",
                "bypassPermissions",
                "--permission-prompt-tool",
                "stdio",
                "--disallowedTools",
                "EnterPlanMode,ExitPlanMode",
                "--model",
                "opus",
                "--effort",
                "high",
                "--settings",
                r#"{"ultracode":true}"#,
                "--resume",
                "12a530d5-0056-4587-adad-c716ae14d3e9",
                "--allow-account-switch"
            ])
        );
        assert_eq!(
            t.page
                .turns
                .iter()
                .map(|turn| turn.account)
                .collect::<Vec<_>>(),
            [1, 2].map(|id| Some(AccountId(id)))
        );
        assert!(t.page.items.iter().any(|item| item.content
            == Content::Notice(Notice::Switched {
                from: AccountId(1),
                to: AccountId(2)
            })));
        if fixture == "resume_missing" {
            assert_eq!(outcome(&t), &Outcome::Failed(Failure::NoSession));
        } else {
            assert_eq!(outcome(&t), &Outcome::Completed);
            assert_eq!(users(&t), ["m1", "m2"]);
            assert_eq!(super::text(&t), "pong");
        }
        home.stop(true);
    }
}

/// Only Linux tells who has a file open and who looked at it.
#[cfg(target_os = "linux")]
pub mod output;
pub mod past;
mod pictures;
mod store;
mod subagents;

#[test]
fn picture_only_message_matches_the_recorded_line_and_stays_in_history() {
    let mut home = accounts("image_only", "resume_other_account");
    let mut w = launch(&mut home);
    let mut expected = include_str!("../../../bc-engine-claude/tests/fixtures/image_only.ndjson")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["in"]["type"] == "user")
        .unwrap()["in"]
        .clone();
    let data = expected["message"]["content"][0]["source"]["data"]
        .as_str()
        .unwrap();
    let prompt = Prompt {
        text: String::new(),
        pictures: vec![w.keep(data, None)],
    };
    let project = w.project(&home);
    assert_eq!(
        w.call(Call::Start {
            request: expected["uuid"].as_str().unwrap().parse().unwrap(),
            project,
            config: config(1),
            was: Prompt::default(),
            prompt: prompt.clone(),
            worktree: false,
            approach: None,
        }),
        Reply::Thread(T)
    );
    let t = w.ended();
    assert_eq!(outcome(&t), &Outcome::Completed);
    expected["message"]["content"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"type":"text","text":DEFAULT_AGENT_HINT}));
    assert_eq!(told(&home, WORK), [expected]);
    assert_eq!(t.page.items[0].content, Content::User(prompt));
    assert_eq!(super::text(&t), "I see one picture.");
    assert!(t.live.pending.is_empty());
    home.stop(true);
}

#[test]
fn the_first_choice_unlocks_only_its_settings_and_sessions_and_survives_a_restart() {
    let mut home = accounts("signed_out", "bad_flag");
    for (account, folder) in [(WORK, "chosen"), (SECOND, "other")] {
        home.write(
            &format!("{account}/settings.json"),
            r#"{"model":"sonnet","effortLevel":"high"}"#,
        );
        fs::create_dir(home.path(folder)).unwrap();
        fs::create_dir_all(home.path(&format!("{account}/projects/example"))).unwrap();
        home.write(
            &format!("{account}/projects/example/one.jsonl"),
            &json!({"cwd":home.path(folder),"message":"private"}).to_string(),
        );
    }
    let launch = |home: &mut Home| {
        let mut cmd = home.command();
        cmd.env("BATTLECRUISER_CLAUDE", CLAUDE);
        home.unconfigured(cmd)
    };
    let mut w = launch(&mut home);
    let before = shell(&mut w);
    assert_eq!(before.search, None);
    assert_eq!(before.accounts.len(), 2);
    assert!(
        before
            .accounts
            .iter()
            .all(|a| a.used.is_none() && a.model.is_none() && a.effort.is_none())
    );
    assert!(before.accounts.iter().all(|a| a.models.is_empty()));
    assert_eq!(w.call(Call::Recent), Reply::Recent(vec![]));
    let project = w.project(&home);
    let start = |account| Call::Start {
        project,
        config: config(account),
        request: RequestId::from_u128(1),
        was: Prompt::default(),
        prompt: "hello".into(),
        worktree: false,
        approach: None,
    };
    for id in [1, 2] {
        assert_eq!(w.result(start(id)).unwrap_err().code, ErrorCode::NotFound);
    }
    let mut other = home.window();
    assert!(shell(&mut other).threads.is_empty());
    for _ in 0..8 {
        w.request(Call::LookForAccounts);
    }
    let choose = Call::Choose {
        accounts: vec![(AccountId(1), true), (AccountId(2), false)],
        search: true,
    };
    assert_eq!(other.call(choose), Reply::Done);
    loop {
        if let ServerMsg::Account(a) = other.message()
            && a.model.is_some()
        {
            assert_eq!(a.name, "work");
            assert_eq!(a.effort.as_deref(), Some("high"));
            break;
        }
    }
    let chosen = home.path("chosen").display().to_string();
    let check = |w: &mut Window| {
        let after = shell(w);
        assert_eq!(after.search, Some(true));
        assert!(after.accounts[0].in_use());
        assert_eq!(after.accounts[0].model.as_deref(), Some("sonnet"));
        assert_eq!(after.accounts[0].effort.as_deref(), Some("high"));
        assert_eq!(after.accounts[0].models[0].name, "Opus");
        let other = &after.accounts[1];
        assert!(other.models.is_empty());
        assert_eq!(
            (other.used, &other.model, &other.effort),
            (Some(false), &None, &None)
        );
        assert_eq!(w.result(start(2)).unwrap_err().code, ErrorCode::NotFound);
        let Reply::Recent(found) = w.call(Call::Recent) else {
            panic!()
        };
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, chosen);
    };
    check(&mut other);
    home.stop(true);
    let mut restarted = launch(&mut home);
    check(&mut restarted);
    home.stop(true);
}
