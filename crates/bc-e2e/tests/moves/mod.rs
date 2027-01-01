//! One thread that moves between the agents of several vendors, each as it was recorded.

use super::support::*;
use super::worktree::commit;
use bc_proto::*;
use serde_json::Value;
use std::{fs, os::unix::fs::symlink};

const CLAUDE: i64 = 1;
const CODEX: i64 = 2;
const KIMI: i64 = 3;

const CLAUDE_HOME: &str = ".claude-profiles/work";
const CODEX_HOME: &str = ".codex-profiles/work";
/// Of the recordings that each of them begins with.
const CLAUDE_SESSION: &str = "12a530d5-0056-4587-adad-c716ae14d3e9";
const CODEX_SESSION: &str = "01a2ab2f-25a0-7c23-b49f-b708325ccf82";

fn start() -> (Home, Window) {
    let mut home = Home::new("");
    for account in [CLAUDE_HOME, CODEX_HOME, ".kimi-code/credentials", "bin"] {
        fs::create_dir_all(home.path(account)).unwrap();
    }
    home.write(&format!("{CLAUDE_HOME}/settings.json"), "{}");
    home.write(&format!("{CODEX_HOME}/auth.json"), "{}");
    home.write(".kimi-code/credentials/me.json", "{}");
    let kimi = home.path("bin/kimi");
    symlink(env!("CARGO_BIN_EXE_fake-acp"), kimi).unwrap();
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", env!("CARGO_BIN_EXE_fake-claude"));
    cmd.env("BATTLECRUISER_CODEX", env!("CARGO_BIN_EXE_fake-codex"));
    cmd.env("PATH", home.path("bin"));
    let w = home.spawn(cmd);
    (home, w)
}

/// What the agent plays next: its first conversation here, or how it goes on with that.
fn play(home: &Home, account: i64, again: bool) {
    let (file, first, more) = match account {
        CLAUDE => (
            format!("{CLAUDE_HOME}/fixture"),
            "tools",
            "resume_other_account",
        ),
        CODEX => (format!("{CODEX_HOME}/fixture"), "resume_before", "resume"),
        _ => ("bin/kimi.fixture".into(), "kimi_work", "kimi_resume"),
    };
    home.write(&file, if again { more } else { first });
}

/// The conversations that it was asked to go on with. `None` is a new one.
fn opened(home: &Home, account: i64) -> Vec<Option<String>> {
    let lines = |file: &str| -> Vec<Value> {
        let all = home.read(file);
        all.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };
    let (told, new, more, id) = match account {
        CLAUDE => {
            let launch = lines(&format!("{CLAUDE_HOME}/launch.json")).remove(0);
            let args = launch["args"].as_array().unwrap();
            let at = args.iter().position(|arg| arg == "--resume");
            return vec![at.map(|at| args[at + 1].as_str().unwrap().into())];
        }
        CODEX => (
            lines(&format!("{CODEX_HOME}/told.ndjson")),
            "thread/start",
            "thread/resume",
            "threadId",
        ),
        _ => (
            lines("bin/kimi.told"),
            "session/new",
            "session/resume",
            "sessionId",
        ),
    };
    told.iter()
        .filter(|line| line["method"] == new || line["method"] == more)
        .map(|line| line["params"][id].as_str().map(str::to_owned))
        .collect()
}

/// Where its process ran, and what it was told about that.
fn folders(home: &Home, account: i64) -> Vec<String> {
    let (file, told) = match account {
        CLAUDE => (format!("{CLAUDE_HOME}/launch.json"), None),
        CODEX => (
            format!("{CODEX_HOME}/launch.json"),
            Some(format!("{CODEX_HOME}/told.ndjson")),
        ),
        _ => ("bin/kimi.cwd".into(), Some("bin/kimi.told".into())),
    };
    let told = told.map(|told| home.read(&told)).unwrap_or_default();
    let mut folders = match serde_json::from_str::<Value>(&home.read(&file)) {
        Ok(launch) => vec![launch["cwd"].as_str().unwrap().into()],
        Err(_) => vec![home.read(&file)],
    };
    for line in told.lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        folders.extend(line["params"]["cwd"].as_str().map(str::to_owned));
    }
    folders.dedup();
    folders
}

fn last_message(home: &Home, account: i64) -> Vec<String> {
    let (file, blocks) = match account {
        CLAUDE => (format!("{CLAUDE_HOME}/told.ndjson"), "/message/content"),
        CODEX => (format!("{CODEX_HOME}/told.ndjson"), "/params/input"),
        _ => ("bin/kimi.told".into(), "/params/prompt"),
    };
    let message = home.read(&file).lines().rev().find_map(|line| {
        let frame: Value = serde_json::from_str(line).unwrap();
        Some(
            frame
                .pointer(blocks)?
                .as_array()?
                .iter()
                .map(|block| block["text"].as_str().unwrap().to_owned())
                .collect(),
        )
    });
    message.unwrap()
}

#[test]
fn only_an_enabled_hint_precedes_the_first_message() {
    let text = "  Ask first.\nThen use the CLI.  ";
    for enabled in [true, false] {
        let (mut home, mut w) = start();
        play(&home, CLAUDE, false);
        let hint = AgentHint {
            enabled,
            text: text.into(),
        };
        assert_eq!(
            w.call(Call::SetAgentHint(hint.clone())),
            Reply::AgentHint(hint)
        );
        w.start(&home);
        w.ended();
        let expected = if enabled {
            vec![text, "m1"]
        } else {
            vec!["m1"]
        };
        assert_eq!(last_message(&home, CLAUDE), expected);
        home.stop(true);
    }
}

fn moves(accounts: &[i64], worktree: bool) -> Home {
    let (mut home, mut w) = start();
    let mut folder = home.path("project");
    if worktree {
        symlink("/usr/bin/git", home.path("bin/git")).unwrap();
        commit(&home);
        folder = home.path("project--worktrees/m1");
    }
    let mut known: Vec<i64> = vec![];
    for (turn, account) in (1..).zip(accounts) {
        let again = known.contains(account);
        play(&home, *account, again);
        if turn == 1 {
            let begin = Call::Start {
                request: RequestId::from_u128(1),
                project: w.project(&home),
                config: config(*account),
                was: Prompt::default(),
                prompt: "m1".into(),
                worktree,
                approach: None,
            };
            assert_eq!(w.call(begin), Reply::Thread(T));
        } else {
            let config = config(*account);
            assert_eq!(w.call(Call::Configure { thread: T, config }), Reply::Done);
            assert_eq!(w.call(send(turn as u128, *account)), Reply::Done);
        }
        let t = w.ended();
        assert_eq!(folders(&home, *account), [folder.to_str().unwrap()]);
        assert_eq!(t.page.turns.len(), turn);
        let end = t.page.turns.last().unwrap().end.as_ref().unwrap();
        assert_eq!(end.outcome, Outcome::Completed, "{accounts:?} {turn}");
        let sent = last_message(&home, *account);
        assert_eq!(sent.last().unwrap(), &format!("m{turn}"));
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].starts_with(DEFAULT_AGENT_HINT), !again);
        let last = accounts[..turn - 1].iter().rposition(|a| a == account);
        let heard: Vec<_> = t
            .page
            .items
            .iter()
            .filter_map(|i| match &i.content {
                Content::User(p) => Some(&p.text),
                _ => None,
            })
            .collect();
        assert_eq!(heard.len(), turn);
        for (index, text) in heard.iter().enumerate() {
            assert_eq!(**text, format!("m{}", index + 1));
            if turn > 1 {
                let missed = last.is_none_or(|at| index > at) && index < turn - 1;
                assert_eq!(
                    sent[0].contains(&format!(r#"["user","{text}"]"#)),
                    missed,
                    "{accounts:?} {turn}: {sent:?}"
                );
            }
        }
        if turn == 2 && accounts[0] == CLAUDE {
            assert!(sent[0].contains(r#"["claude","pong"]"#));
        }
        if turn == 2 && accounts[0] == CODEX {
            assert!(sent[0].contains(r#"["codex","One."]"#));
        }
        if !again {
            known.push(*account);
        }
        // The window says from these what the next one knows.
        let mut sessions = t.live.sessions.clone();
        sessions.sort_by_key(|id| id.0);
        let mut all: Vec<_> = known.iter().map(|id| AccountId(*id)).collect();
        all.sort_by_key(|id| id.0);
        assert_eq!(sessions, all, "{accounts:?} {turn}");
    }
    home.stop(true);
    home
}

#[test]
fn codex_gets_the_conversation_but_no_tool_output_or_old_attachments() {
    let (mut home, mut w) = start();
    play(&home, CLAUDE, false);
    play(&home, CODEX, false);
    let project = w.project(&home);
    let begin = Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(CLAUDE),
        was: Prompt::default(),
        prompt: "Check [Tab #27 Old tab] first.".into(),
        worktree: false,
        approach: None,
    };
    assert_eq!(w.call(begin), Reply::Thread(T));
    w.ended();
    assert_eq!(w.call(send(2, CLAUDE)), Reply::Done);
    w.ended();
    assert_eq!(last_message(&home, CLAUDE), ["m2"]);
    assert_eq!(
        w.call(Call::Configure {
            thread: T,
            config: config(CODEX)
        }),
        Reply::Done
    );
    assert_eq!(w.call(send(3, CODEX)), Reply::Done);
    w.ended();
    let sent = last_message(&home, CODEX);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], "m3");
    let history = &sent[0];
    assert!(history.contains("Check Old tab first."));
    assert!(!history.contains("[Tab #"));
    assert!(history.contains("I changed `beta` to `BETA` on line 2."));
    assert!(!history.contains("gamma"));
    home.stop(true);
}

#[test]
fn claude_goes_on_after_codex() {
    let home = moves(&[CLAUDE, CODEX, CLAUDE], false);
    assert_eq!(opened(&home, CLAUDE), [Some(CLAUDE_SESSION.into())]);
    assert_eq!(opened(&home, CODEX), [None]);
}

#[test]
fn codex_goes_on_after_claude() {
    let home = moves(&[CODEX, CLAUDE, CODEX], false);
    assert_eq!(opened(&home, CODEX), [None, Some(CODEX_SESSION.into())]);
    assert_eq!(opened(&home, CLAUDE), [None]);
}

#[test]
fn each_agent_resumes_in_the_worktree_and_gets_what_the_other_two_said() {
    let home = moves(&[CLAUDE, KIMI, CODEX, CLAUDE, KIMI, CODEX], true);
    assert_eq!(opened(&home, CLAUDE), [Some(CLAUDE_SESSION.into())]);
    assert_eq!(opened(&home, CODEX), [None, Some(CODEX_SESSION.into())]);
    let kimi = opened(&home, KIMI);
    assert_eq!(kimi.len(), 2);
    assert!(kimi[0].is_none() && kimi[1].is_some(), "{kimi:?}");
}
