//! Agents that a command of the agent starts. Their programs are scripts here, which write the sessions that the real
//! ones would.

mod programs;

use crate::support::*;
use bc_proto::*;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

/// Writes its session as the files `asked` and `did` come into the account, and ends when `end` does. A test that fails
/// takes the account away, and then it ends too.
const CODEX: &str = r#"#!/bin/sh
[ "$1" = exec ] || exit 0
cd "$CODEX_HOME"
session="sessions/2026/12/27/rollout-2026-12-27T10-00-00-$2.jsonl"
mkdir -p sessions/2026/12/27
exec 3>>"$session"
wait_for() {
    until [ "$1" "$2" ]; do
        [ -d "$CODEX_HOME" ] || exit
        sleep 0.01
    done
}
tell() {
    wait_for -s "$1"
    sed "s/NOW/$(date -u +%Y-%m-%dT%H:%M:%S.%3NZ)/" "$1" >&3
}
tell asked
tell did
wait_for -e end
"#;

const ASKED: &str = r#"{"timestamp":"NOW","type":"event_msg","payload":{"type":"task_started"}}
{"timestamp":"NOW","type":"turn_context","payload":{"model":"gpt-6.3","effort":"xhigh"}}
{"timestamp":"NOW","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","id":"u","content":[{"type":"text","text":"Draw a logo"}]}}}
"#;

const DID: &str = r#"{"timestamp":"NOW","type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","id":"e","command":["/bin/sh","-c","ls"],"status":"completed","aggregated_output":"a\n","exit_code":0}}}
{"timestamp":"NOW","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"m","content":[{"type":"Text","text":"It is drawn."}]}}}
{"timestamp":"NOW","type":"event_msg","payload":{"type":"task_complete"}}
"#;

fn install(home: &Home, name: &str, script: &str) {
    let path = home.path(&format!("project/{name}"));
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// With an account of Codex that is signed in, which is `ACCOUNT` in the `script`. That goes on after the first message
/// was read.
fn home(script: &str) -> Home {
    let home = Home::new("");
    let account = home.path(".codex-profiles/x");
    let script = script.replace("ACCOUNT", account.to_str().unwrap());
    let script = format!("in m1\nout begin\nout read\n{script}\neof");
    home.write("a/script", &script);
    fs::create_dir_all(home.path(".codex-profiles/x")).unwrap();
    home.write(".codex-profiles/x/auth.json", "{}");
    install(&home, "codex", CODEX);
    home
}

fn subagents(w: &mut Window, ready: impl Fn(&[Subagent]) -> bool) -> Vec<Subagent> {
    let mut t = w.open(T);
    w.fold(&mut t, |t| ready(&t.subagents));
    t.subagents
}

/// Once it stands there instead of its command.
fn agent(w: &mut Window) -> Subagent {
    subagents(w, |all| all.len() == 1 && all[0].work.is_none()).remove(0)
}

fn account(w: &mut Window, engine: &str) -> AccountId {
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let account = shell.accounts.iter().find(|a| a.engine == engine);
    account.unwrap().id
}

const RUN: &str = "out call 1|Ask Codex for a logo|CODEX_HOME=ACCOUNT ./codex exec one
run CODEX_HOME=ACCOUNT ./codex exec one";

#[test]
fn an_agent_in_a_command_is_a_subagent_with_its_conversation() {
    let mut home = home(&format!(
        "{RUN}\nout left 1\ngate over\nout over 1|Ask Codex for a logo|x\nout done"
    ));
    let mut w = home.start();
    w.start(&home);
    // At first it is only a command that runs.
    let work = subagents(&mut w, |all| all.len() == 1).remove(0);
    assert_eq!(
        (&*work.title, work.work.is_some()),
        ("Ask Codex for a logo", true)
    );
    home.write(".codex-profiles/x/asked", ASKED);
    let entry = agent(&mut w);
    assert_ne!(entry.id, work.id);
    assert_eq!(
        (&*entry.title, &*entry.sort),
        ("Ask Codex for a logo", "gpt-6.3 · xhigh")
    );
    assert_eq!((entry.status, entry.calls), (Status::Running, 0));
    assert_eq!(entry.engine.as_deref(), Some("codex"));
    assert_eq!(entry.account, Some(account(&mut w, "codex")));

    let mut inside = w.open(entry.thread());
    let words = |t: &Transcript| -> Vec<String> {
        let words = |item: &Item| match &item.content {
            Content::User(prompt) => prompt.text.clone(),
            Content::Text(text) => text.clone(),
            Content::Tool(tool) => tool.detail.clone(),
            _ => String::new(),
        };
        t.page.items.iter().map(words).collect()
    };
    assert_eq!(words(&inside), ["Draw a logo"]);
    assert_eq!(inside.page.turns[0].account, entry.account);
    home.write(".codex-profiles/x/did", DID);
    w.fold(&mut inside, |t| t.page.items.len() == 3);
    assert_eq!(words(&inside), ["Draw a logo", "ls", "It is drawn."]);
    assert_eq!(
        inside.live.activity,
        Activity::Working,
        "its program still runs"
    );

    home.write(".codex-profiles/x/end", "");
    let all = subagents(&mut w, |all| all.iter().any(|s| s.status == Status::Done));
    let ended = all.iter().find(|s| s.work.is_none()).unwrap();
    assert_eq!(
        (ended.id, ended.calls, &*ended.line),
        (entry.id, 1, "It is drawn.")
    );
    // The command itself has not ended yet, and nothing stands for it any more.
    let all = subagents(&mut w, |all| all.len() == 2);
    let back = all.iter().find(|s| s.work.is_some()).unwrap();
    assert_eq!((back.id, back.status), (work.id, Status::Running));
    home.gate("over");
    w.ended();
    let all = subagents(&mut w, |all| all.iter().all(|s| s.status == Status::Done));
    assert_eq!(all.len(), 2);
    home.stop(true);
}

#[test]
fn a_command_that_ends_with_its_agent_is_not_listed_beside_it() {
    let mut home = home(&format!(
        "{RUN}\nout left 1\ngate over\nout over 1|x|x\nout done"
    ));
    home.write(".codex-profiles/x/asked", ASKED);
    home.write(".codex-profiles/x/did", DID);
    let mut w = home.start();
    w.start(&home);
    let entry = agent(&mut w);
    home.write(".codex-profiles/x/end", "");
    subagents(&mut w, |all| all[0].status == Status::Done);
    home.gate("over");
    w.ended();
    let all = subagents(&mut w, |_| true);
    assert_eq!((all.len(), all[0].id), (1, entry.id));
    home.stop(true);
}

#[test]
fn it_goes_on_in_the_next_daemon() {
    let mut home = home(&format!(
        "{RUN}\nout left 1\ngate over\nout over 1|x|x\nout done"
    ));
    home.write(".codex-profiles/x/asked", ASKED);
    let mut w = home.start();
    w.start(&home);
    let before = agent(&mut w);
    let daemon = Path::new(DAEMON);
    let mut w = home.hand_over(daemon, daemon);
    assert_eq!(subagents(&mut w, |_| true), std::slice::from_ref(&before));
    home.write(".codex-profiles/x/did", DID);
    subagents(&mut w, |all| all[0].line == "It is drawn.");
    let mut w = home.hand_over(daemon, daemon);
    home.write(".codex-profiles/x/end", "");
    let all = subagents(&mut w, |all| all.len() == 2);
    let ended = all.iter().find(|s| s.id == before.id).unwrap();
    assert_eq!((ended.status, ended.calls), (Status::Done, 1));
    let inside = w.open(ended.thread());
    assert_eq!(inside.page.items.len(), 3, "each thing once");
    home.gate("over");
    w.ended();
    home.stop(true);
}

#[test]
fn one_that_is_killed_was_stopped_and_what_it_did_before_is_not_its_work() {
    let mut home = home(
        "out call 1|Run|CODEX_HOME=ACCOUNT ./codex exec one
run CODEX_HOME=ACCOUNT timeout 60 ./codex exec one & printf $! >pid; wait
gate over\nout over 1|Run|x\nout done",
    );
    let sessions = ".codex-profiles/x/sessions/2026/12/27";
    fs::create_dir_all(home.path(sessions)).unwrap();
    let old = format!("{ASKED}{DID}").replace("NOW", "2026-12-01T10:00:00.000Z");
    home.write(
        &format!("{sessions}/rollout-2026-12-27T10-00-00-one.jsonl"),
        &old,
    );
    let asked = ASKED.replace("Draw a logo", "Draw another");
    home.write(".codex-profiles/x/asked", &asked);
    let mut w = home.start();
    w.start(&home);
    let entry = subagents(&mut w, |all| all.len() == 1).remove(0);
    let title = "./codex exec one";
    assert!(
        entry.title.ends_with(title),
        "no words but the command: {}",
        entry.title
    );
    let inside = w.open(entry.thread());
    let asked = Content::User("Draw another".into());
    assert_eq!(
        (&inside.page.items[0].content, inside.page.items.len()),
        (&asked, 1)
    );
    let pid = home.agent_pid("pid");
    // It is `timeout`, which ends its command too.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    subagents(&mut w, |all| all[0].status == Status::Stopped);
    home.gate("over");
    w.ended();
    home.stop(true);
}

const BOTH: &str = "#!/bin/sh\n./kimi -p 'Look here' & ./grok --single=there & wait\n";
const WAITS: &str = "#!/bin/sh\nwhile [ -e \"$0\" ] && ! [ -e end ]; do sleep 0.01; done\n";

#[test]
fn those_without_a_session_have_a_row_once_they_last() {
    let mut home =
        home("out call 1|Ask around|./both\nrun HOME=/nobody ./both\ngate over\nout done");
    for (name, script) in [("both", BOTH), ("grok", WAITS), ("kimi", WAITS)] {
        install(&home, name, script);
    }
    let mut w = home.start();
    w.start(&home);
    let mut all = subagents(&mut w, |all| all.len() == 2);
    all.sort_by(|a, b| a.sort.cmp(&b.sort));
    for (entry, (engine, sort)) in all.iter().zip([("grok", "Grok"), ("kimi", "Kimi")]) {
        assert_eq!(
            (entry.engine.as_deref(), &*entry.sort),
            (Some(engine), sort)
        );
        assert_eq!((&*entry.title, entry.account), ("Ask around", None));
        assert_eq!(entry.status, Status::Running);
        let inside = w.open(entry.thread());
        assert_eq!(
            (inside.page.items.len(), inside.page.turns[0].account),
            (0, None)
        );
    }
    home.write("project/end", "");
    subagents(&mut w, |all| all.iter().all(|s| s.status == Status::Done));
    home.gate("over");
    w.ended();
    home.stop(true);
}

#[test]
fn what_has_nothing_to_do_or_is_over_at_once_has_no_row() {
    let run = "export HOME=/nobody; ./codex --version; ./kimi --version & ./both";
    let mut home = home(&format!(
        "out call 1|Ask around|{run}\nrun {run}\ngate over\nout over 1|x|x\nout done"
    ));
    install(&home, "both", BOTH);
    install(&home, "grok", "#!/bin/sh\nsleep 1.5\n");
    install(&home, "kimi", "#!/bin/sh\n[ \"$1\" = -p ] || sleep 5.5\n");
    let mut w = home.start();
    w.start(&home);
    std::thread::sleep(Duration::from_secs(6));
    home.gate("over");
    assert_eq!(w.ended().subagents, []);
    home.stop(true);
}

#[test]
fn the_session_of_an_account_that_is_not_in_use_is_not_read() {
    let mut home = home(&format!("{RUN}\ngate over\nout over 1|x|x\nout done"));
    home.write(".codex-profiles/x/asked", ASKED);
    let mut w = home.unconfigured(home.command());
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let accounts = shell.accounts.iter().map(|a| (a.id, a.engine == "test"));
    let accounts = accounts.collect();
    let search = false;
    assert_eq!(w.call(Call::Choose { accounts, search }), Reply::Done);
    w.start(&home);
    let entry = subagents(&mut w, |all| all.len() == 1).remove(0);
    assert_eq!(
        (entry.engine.as_deref(), &*entry.sort),
        (Some("codex"), "Codex")
    );
    assert_eq!(w.open(entry.thread()).page.items, []);
    home.gate("over");
    w.ended();
    home.stop(true);
}

const CLAUDE: &str = r#"#!/bin/sh
cd "$CLAUDE_CONFIG_DIR"
id=11111111-2222-4333-8444-555555555555
mkdir -p sessions projects/p
start=$(cut -d' ' -f22 /proc/$$/stat)
echo "{\"sessionId\":\"$id\",\"procStart\":\"$start\",\"entrypoint\":\"sdk-ts\"}" >sessions/$$.json
sed "s/NOW/$(date -u +%Y-%m-%dT%H:%M:%S.%3NZ)/" said >projects/p/$id.jsonl
while [ -d "$CLAUDE_CONFIG_DIR" ] && ! [ -e end ]; do sleep 0.01; done
"#;

const SAID: &str = r#"{"type":"user","uuid":"1","timestamp":"NOW","message":{"role":"user","content":"Check it"}}
{"type":"assistant","uuid":"2","timestamp":"NOW","message":{"id":"m","role":"assistant","model":"claude-haiku-5-5","stop_reason":"end_turn","content":[{"type":"text","text":"It is fine."}]}}
"#;

#[test]
fn an_agent_that_such_an_agent_starts_is_below_it() {
    let mut home = home(&format!("{RUN}\ngate over\nout over 1|x|x\nout done"));
    let claude = home.path(".claude-profiles/y");
    fs::create_dir_all(&claude).unwrap();
    home.write(".claude-profiles/y/.credentials.json", "{}");
    home.write(".claude-profiles/y/said", SAID);
    install(&home, "claude", CLAUDE);
    let starts = format!(
        "CLAUDE_CONFIG_DIR={} ./claude --input-format stream-json",
        claude.display()
    );
    let codex = CODEX.replace(
        "cd \"$CODEX_HOME\"",
        &format!("{starts} & cd \"$CODEX_HOME\""),
    );
    install(&home, "codex", &codex);
    home.write(".codex-profiles/x/asked", ASKED);
    let mut w = home.start();
    w.start(&home);
    let all = subagents(&mut w, |all| {
        let claude = |s: &Subagent| s.engine.as_deref() == Some("claude") && !s.line.is_empty();
        all.len() == 2 && all.iter().any(claude)
    });
    let of = |engine: &str| {
        all.iter()
            .find(|s| s.engine.as_deref() == Some(engine))
            .unwrap()
    };
    let (codex, claude) = (of("codex"), of("claude"));
    assert_eq!((codex.parent, claude.parent), (None, Some(codex.id)));
    assert_eq!((&*claude.sort, &*claude.line), ("Haiku 5.5", "It is fine."));
    home.write(".claude-profiles/y/end", "");
    subagents(&mut w, |all| {
        all.iter()
            .any(|s| s.id == claude.id && s.status == Status::Done)
    });
    home.gate("over");
    w.ended();
    // The command is over, and what it started still runs.
    assert_eq!(w.open(T).subagents[0].status, Status::Running);
    home.write(".codex-profiles/x/did", DID);
    home.write(".codex-profiles/x/end", "");
    subagents(&mut w, |all| all.iter().all(|s| s.status == Status::Done));
    home.stop(true);
}
