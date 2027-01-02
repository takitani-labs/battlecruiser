use super::support::*;
use bc_proto::*;
use serde_json::Value;
use std::{fs, os::unix::fs::symlink};

mod interactive;
mod past;
mod subagents;

const STAND_IN: &str = env!("CARGO_BIN_EXE_fake-acp");

/// Each agent with its program and what is there when somebody signed in.
const AGENTS: [(&str, &str, &str); 6] = [
    ("kimi", "kimi", ".kimi-code/credentials/me.json"),
    ("grok", "grok", ".grok/auth.json"),
    (
        "antigravity",
        "agy",
        ".gemini/antigravity-cli/antigravity-oauth-token",
    ),
    ("gemini", "gemini", ".gemini/oauth_creds.json"),
    ("opencode", "opencode", ".local/share/opencode/auth.json"),
    ("muse", "muse", ".config/muse/auth.json"),
];

fn play(home: &Home, scene: &str) {
    for (agent, program, _) in AGENTS {
        home.write(
            &format!("bin/{program}.fixture"),
            &format!("{agent}_{scene}"),
        );
    }
}

fn home(scene: &str) -> Home {
    let home = Home::new("");
    fs::create_dir(home.path("bin")).unwrap();
    for (_, program, signed_in) in AGENTS {
        symlink(STAND_IN, home.path(&format!("bin/{program}"))).unwrap();
        let signed_in = home.path(signed_in);
        fs::create_dir_all(signed_in.parent().unwrap()).unwrap();
        fs::write(signed_in, "").unwrap();
    }
    play(&home, scene);
    home
}

fn launch(home: &mut Home) -> Window {
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", "none");
    cmd.env("PATH", home.path("bin"));
    home.spawn(cmd)
}

fn told(home: &Home, program: &str) -> Vec<Value> {
    let all = home.read(&format!("bin/{program}.told"));
    all.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The thread when its turn number `turns` has ended.
fn ended(w: &mut Window, thread: ThreadId, turns: usize) -> Transcript {
    let mut t = w.open(thread);
    w.fold(&mut t, |t| {
        t.page.turns.len() == turns && t.page.turns[turns - 1].end.is_some()
    });
    t
}

fn outcome(t: &Transcript) -> &Outcome {
    &t.page.turns.last().unwrap().end.as_ref().unwrap().outcome
}

#[test]
fn every_agent_answers_and_goes_on_in_a_new_process() {
    let mut home = home("work");
    let mut w = launch(&mut home);
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let agents: Vec<_> = shell.accounts.iter().map(|a| a.agent.as_str()).collect();
    assert_eq!(
        agents,
        ["Kimi", "Grok", "Antigravity", "Gemini", "OpenCode", "Muse"]
    );
    let project = w.project(&home);
    let threads: Vec<_> = (1..=6)
        .map(|account| {
            let start = Call::Start {
                request: RequestId::new_v4(),
                project,
                config: config(account),
                was: Prompt::default(),
                prompt: "m1".into(),
                worktree: false,
                approach: None,
            };
            let Reply::Thread(thread) = w.call(start) else {
                panic!()
            };
            thread
        })
        .collect();
    for (thread, (agent, ..)) in threads.iter().zip(AGENTS) {
        let t = ended(&mut w, *thread, 1);
        assert_eq!(outcome(&t), &Outcome::Completed, "{agent}");
        assert_eq!(super::text(&t), "It has 3 lines.", "{agent}");
        let mut tools = t.page.items.iter().filter_map(|item| match &item.content {
            Content::Tool(tool) => Some((item.status, tool.kind, &*tool.detail)),
            _ => None,
        });
        let command = (Status::Done, ToolKind::Command, "wc -l notes.txt");
        assert_eq!(tools.next(), Some(command), "{agent}");
        assert_eq!(tools.next(), None, "{agent}");
    }
    home.stop(true);

    play(&home, "resume");
    let mut w = launch(&mut home);
    for (account, (thread, (agent, program, _))) in (1..).zip(threads.iter().zip(AGENTS)) {
        let again = Call::Send {
            by: None,
            request: RequestId::new_v4(),
            thread: *thread,
            account: AccountId(account),
            was: Prompt::default(),
            prompt: "m2".into(),
        };
        assert_eq!(w.call(again), Reply::Done);
        let t = ended(&mut w, *thread, 2);
        assert_eq!(outcome(&t), &Outcome::Completed, "{agent}");
        assert_eq!(super::text(&t), "It has 3 lines.", "{agent}");
        let told = told(&home, program);
        let prompts: Vec<_> = told
            .iter()
            .filter(|line| line["method"] == "session/prompt")
            .map(|line| &line["params"])
            .collect();
        assert_eq!(prompts.len(), 2, "{agent}");
        assert_eq!(prompts[0]["sessionId"], prompts[1]["sessionId"], "{agent}");
        assert_eq!(prompts[1]["prompt"][0]["text"], "m2", "{agent}");
        let opened = told.iter().filter(|line| line["method"] == "session/new");
        assert_eq!(opened.count(), 1, "{agent}");
    }
    home.stop(true);
}

#[test]
fn an_approval_reaches_the_window_and_the_answer_reaches_the_agent() {
    const OPENCODE: i64 = 5;
    let mut home = home("asks");
    let mut w = launch(&mut home);
    let project = w.project(&home);
    w.call(Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(OPENCODE),
        was: Prompt::default(),
        prompt: "m1".into(),
        worktree: false,
        approach: None,
    });
    let answer = |w: &mut Window, turn, answer, subject: String| {
        let mut t = w.open(T);
        w.fold(&mut t, |t| !t.live.asks.is_empty());
        let open = &t.live.asks[0];
        assert!(matches!(&open.ask, Ask::Approval { subject: s, .. } if *s == subject));
        let answer = Call::Answer {
            thread: T,
            ask: open.id,
            answer,
        };
        assert_eq!(w.call(answer), Reply::Done);
        ended(w, T, turn)
    };
    let t = answer(&mut w, 1, Answer::Allow, "wc -l notes.txt".into());
    assert_eq!(super::text(&t), "It has 3 lines.");
    w.call(send(2, OPENCODE));
    let t = answer(&mut w, 2, Answer::Deny, "/home/me/project/notes.txt".into());
    let last = t.page.items.last().unwrap();
    assert_eq!(last.status, Status::Failed);
    assert!(matches!(&last.content, Content::Tool(tool) if tool.note == "denied"));
    home.stop(true);
}

#[test]
fn an_interrupt_stops_the_command_and_the_thread_goes_on() {
    let mut home = home("interrupt");
    let mut w = launch(&mut home);
    w.start(&home);
    let mut t = w.open(T);
    let runs = |i: &Item| i.status == Status::Running && matches!(i.content, Content::Tool(_));
    w.fold(&mut t, |t| t.page.items.last().is_some_and(runs));
    let stop = Call::Stop {
        thread: T,
        force: false,
    };
    assert_eq!(w.call(stop), Reply::Done);
    let t = ended(&mut w, T, 1);
    assert_eq!(outcome(&t), &Outcome::Stopped);
    assert_eq!(t.page.items.last().unwrap().status, Status::Stopped);
    w.call(send(2, 1));
    assert_eq!(super::text(&ended(&mut w, T, 2)), "Hello there.");
    home.stop(true);
}

#[test]
fn a_thread_that_comes_back_to_an_agent_goes_on_where_that_was() {
    const CLAUDE: &str = ".claude-profiles/work";
    let mut home = home("work");
    fs::create_dir_all(home.path(CLAUDE)).unwrap();
    home.write(&format!("{CLAUDE}/settings.json"), "{}");
    home.write(&format!("{CLAUDE}/fixture"), "tools");
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", env!("CARGO_BIN_EXE_fake-claude"));
    cmd.env("PATH", home.path("bin"));
    let mut w = home.spawn(cmd);
    let resumed = |home: &Home| {
        let launch: Value =
            serde_json::from_str(&home.read(&format!("{CLAUDE}/launch.json"))).unwrap();
        let args = launch["args"].as_array().unwrap();
        let at = args.iter().position(|arg| arg == "--resume");
        at.map(|at| args[at + 1].clone())
    };
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    // Among these only the account of Claude can go on with what another one had.
    let shares: Vec<_> = shell.accounts.iter().map(|a| a.shares).collect();
    assert_eq!(shares, [true, false, false, false, false, false, false]);
    w.start(&home);
    let t = ended(&mut w, T, 1);
    assert_eq!(super::text(&t), "pong");
    assert_eq!(t.live.sessions, [AccountId(1)]);
    assert_eq!(resumed(&home), None);
    home.write(&format!("{CLAUDE}/fixture"), "resume_other_account");

    for (turn, account) in [(2, 2), (3, 1), (4, 2)] {
        if turn == 4 {
            play(&home, "resume");
        }
        let config = config(account);
        assert_eq!(w.call(Call::Configure { thread: T, config }), Reply::Done);
        assert_eq!(w.call(send(turn, account)), Reply::Done);
        let t = ended(&mut w, T, turn as usize);
        assert_eq!(outcome(&t), &Outcome::Completed, "{turn}");
        assert_eq!(t.live.sessions, [AccountId(1), AccountId(2)]);
    }
    assert_eq!(
        resumed(&home).unwrap(),
        "12a530d5-0056-4587-adad-c716ae14d3e9"
    );
    let told = told(&home, "kimi");
    let opened = |method| {
        let lines = told.iter().filter(|line| line["method"] == method);
        lines.count()
    };
    assert_eq!((opened("session/new"), opened("session/resume")), (1, 1));
    home.stop(true);
}

#[test]
fn commands_use_the_selected_program_and_folder_without_sending_a_prompt() {
    let mut home = home("work");
    for (_, program, _) in AGENTS {
        home.write(&format!("bin/{program}.fixture"), "../told/commands");
    }
    let mut w = launch(&mut home);
    let place = Place::NewIn(w.project(&home));
    for (id, (_, program, _)) in (1..).zip(AGENTS) {
        let Reply::Commands(list) = w.call(Call::Commands {
            account: AccountId(id),
            place,
        }) else {
            panic!("{program}")
        };
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "/check");
        let calls = told(&home, program);
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[1]["params"]["cwd"],
            home.path("project").to_str().unwrap()
        );
    }
    home.stop(true);
}

fn terminals(home: &mut Home) -> Window {
    use std::os::unix::fs::PermissionsExt as _;

    let mut cmd = crate::terminal::with_shells(home);
    cmd.env("BATTLECRUISER_CLAUDE", "none");
    for (engine, program, _) in AGENTS {
        let path = home.path(&format!("terminal {engine}"));
        fs::write(
            &path,
            format!(
                r#"#!/bin/sh
set -eu
if ! test -t 0; then exec "$HOME/bin/{program}" "$@"; fi
test -t 0 && test -t 1 && test -t 2
test "$PWD" = "$HOME/project"
printf '%s\n' "$@" > "$HOME/args-{program}"
if test -f "$HOME/prompt"; then
  read -r prompt
  test "$prompt" = hello
  touch "$HOME/typed"
  while ! test -f "$HOME/writer"; do sleep 0.02; done
  exec 3>>"$HOME/writer"
fi
exec sleep 60
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        cmd.env(format!("BATTLECRUISER_{}", engine.to_uppercase()), path);
    }
    home.spawn(cmd)
}

#[test]
fn every_agent_opens_a_real_terminal_and_can_give_an_unused_thread_back_to_native() {
    use bc_proto::terminal::{Call as Pty, Size};
    let mut home = home("work");
    let mut w = terminals(&mut home);
    let project = w.project(&home);
    for (account, (engine, program, _)) in (1..).zip(AGENTS) {
        let Reply::Thread(thread) = w.call(Call::Interact {
            place: Place::NewIn(project),
            config: config(account),
            worktree: false,
        }) else {
            panic!()
        };
        let mut t = w.open(thread);
        w.fold(&mut t, |t| t.live.interactive.is_none_or(|o| o.ready));
        let owner = t
            .live
            .interactive
            .unwrap_or_else(|| panic!("{engine}: {t:?}"));
        let file = home.path(&format!("args-{program}"));
        let args = until(WAIT, || {
            fs::read_to_string(&file).ok().filter(|s| !s.is_empty())
        });
        assert!(
            !args
                .lines()
                .any(|s| matches!(s, "acp" | "--acp" | "stdio" | "-p" | "--prompt")),
            "{engine}"
        );
        w.call(Call::AgentTerminal {
            instance: owner.instance,
            call: Pty::Show(Size {
                columns: 80,
                rows: 24,
            }),
        });
        assert_eq!(
            w.call(Call::ReturnToNative {
                instance: owner.instance
            }),
            Reply::Done,
            "{engine}"
        );
        let mut t = w.open(thread);
        w.fold(&mut t, |t| t.live.interactive.is_none());
        assert!(
            t.page.turns.is_empty() && t.page.items.is_empty(),
            "{engine}: {t:?}"
        );
    }
    home.stop(true);
}

#[test]
fn switching_grok_to_native_waits_for_the_last_record_and_resumes_by_id() {
    use bc_proto::terminal::{Call as Pty, Size};
    let mut home = home("resume");
    let mut w = terminals(&mut home);
    let project = w.project(&home);
    let Reply::Thread(thread) = w.call(Call::Interact {
        place: Place::NewIn(project),
        config: config(2),
        worktree: false,
    }) else {
        panic!()
    };
    let mut t = w.open(thread);
    w.fold(&mut t, |t| t.live.interactive.is_some_and(|o| o.ready));
    let instance = t.live.interactive.unwrap().instance;
    w.call(Call::AgentTerminal {
        instance,
        call: Pty::Show(Size {
            columns: 80,
            rows: 24,
        }),
    });
    let id = until(WAIT, || {
        let args = fs::read_to_string(home.path("args-grok")).ok()?;
        args.lines()
            .skip_while(|a| *a != "--session-id")
            .nth(1)
            .map(str::to_owned)
    });
    let dir = home.path(&format!(".grok/sessions/example/{id}"));
    fs::create_dir_all(&dir).unwrap();
    let summary = serde_json::json!({"info":{"cwd":home.path("project"),"id":id}});
    fs::write(dir.join("summary.json"), summary.to_string()).unwrap();
    let path = dir.join("updates.jsonl");
    let records = format!(
        r#"{{"method":"session/update","params":{{"sessionId":"{id}","update":{{"sessionUpdate":"user_message_chunk","content":{{"text":"m1"}}}}}}}}
{{"method":"session/update","params":{{"sessionId":"{id}","update":{{"sessionUpdate":"agent_message_chunk","content":{{"text":"One."}}}}}}}}
{{"method":"_x.ai/session/update","params":{{"sessionId":"{id}","update":{{"sessionUpdate":"turn_completed","stop_reason":"end_turn"}}}}}}
"#
    );
    fs::write(&path, &records[..records.len() - 4]).unwrap();
    let mut t = w.open(thread);
    w.fold(&mut t, |t| !t.page.turns.is_empty());
    assert_eq!(
        w.result(Call::ReturnToNative { instance })
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    use std::io::Write as _;
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(&records.as_bytes()[records.len() - 4..])
        .unwrap();
    let t = ended(&mut w, thread, 1);
    assert_eq!(super::text(&t), "One.");
    assert_eq!(w.call(Call::ReturnToNative { instance }), Reply::Done);
    assert_eq!(w.call(send(2, 2)), Reply::Done);
    assert_eq!(outcome(&ended(&mut w, thread, 2)), &Outcome::Completed);
    let calls = told(&home, "grok");
    let prompt = calls
        .iter()
        .find(|c| c["method"] == "session/prompt")
        .unwrap();
    assert_eq!(prompt["params"]["sessionId"], id);
    home.stop(true);
}
