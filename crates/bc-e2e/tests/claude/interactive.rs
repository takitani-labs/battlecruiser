use super::*;
use bc_proto::terminal::{Call as Pty, Size};
use std::path::Path;

const SIZE: Size = Size {
    columns: 80,
    rows: 24,
};

// A standalone program that waits on files so the test never drives an interactive UI.
const STAND_IN: &str = r#"#!/bin/sh
set -eu
test -t 0 && test -t 1 && test -t 2 || exit 11
test "$CLAUDE_CONFIG_DIR" = "$HOME/.claude-profiles/work" || exit 12
test "$PWD" = "$HOME/project" || exit 13
test "$CLAUDE_CODE_NO_FLICKER" = 1 || exit 14
test -z "${ANTHROPIC_API_KEY-}${CLAUDECODE-}${BATTLECRUISER_CLAUDE-}" || exit 15
test -n "${BATTLECRUISER_THREAD-}" || exit 16
printf '%s\n' "$@" >> "$HOME/args"
while [ "$1" != --session-id ] && [ "$1" != --resume ]; do shift; done
id=$2
echo "$id" >> "$HOME/launches"
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
file="$dir/$id.jsonl"
echo 'terminal only'
if [ "$1" = --resume ]; then
  echo '{"type":"user","message":{"content":"resumed"}}' >> "$file"
  printf '%s' '{"type":"assistant","message":{"content":[{"type":"text","text":"last answer"}],"stop_reason":"end_turn"}}' >> "$file"
  exit
fi
echo '{"type":"user","message":{"content":"first"}}' >> "$file"
echo '{"type":"assistant","apiBlockIndex":0,"message":{"id":"same","content":[{"type":"thinking","thinking":"thinking"}],"stop_reason":"end_turn"}}' >> "$file"
printf '%s' '{"type":"assistant","apiBlockIndex":1,"message":{"id":"same","content":[' >> "$file"
while [ ! -f finish ]; do sleep 0.05; done
echo '{"type":"text","text":"first answer"}],"stop_reason":"end_turn"}}' >> "$file"
echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
while [ ! -f leave ]; do sleep 0.05; done
"#;

fn executable(home: &Home, path: &str, text: &str) {
    home.write(path, text);
    fs::set_permissions(home.path(path), fs::Permissions::from_mode(0o700)).unwrap();
}

fn setup(script: &str, worktree: bool) -> (Home, Window) {
    let (home, mut w, project) = prepared(script, worktree);
    let call = Call::Interact {
        place: Place::NewIn(project),
        config: config(1),
        worktree,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    (home, w)
}

fn prepared(script: &str, worktree: bool) -> (Home, Window, ProjectId) {
    prepared_in(accounts("", ""), script, worktree)
}

fn prepared_in(mut home: Home, script: &str, worktree: bool) -> (Home, Window, ProjectId) {
    fs::create_dir_all(home.path(".local/bin")).unwrap();
    executable(
        &home,
        ".local/bin/claude",
        "#!/bin/sh\ntouch \"$HOME/wrong\"\nexit 99\n",
    );
    executable(&home, "interactive override", script);
    if worktree {
        crate::worktree::commit(&home);
    }
    let mut cmd = crate::terminal::with_shells(&home);
    cmd.env("BATTLECRUISER_CLAUDE", home.path("interactive override"))
        .env("CLAUDECODE", "nested")
        .env("ANTHROPIC_API_KEY", "discard")
        .env("CLAUDE_CONFIG_DIR", home.path("wrong"));
    let mut w = home.spawn(cmd);
    let project = w.project(&home);
    (home, w, project)
}

fn interact(place: Place) -> Call {
    Call::Interact {
        place,
        config: config(1),
        worktree: false,
    }
}

#[test]
fn interactive_pty_survives_reload_and_drains_partial_jsonl_once() {
    let (mut home, mut w) = setup(STAND_IN, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        !t.page.items.is_empty() || t.live.interactive.is_none()
    });
    assert!(!home.path("wrong").exists());
    assert_eq!(users(&t), ["first"], "{t:?}");
    assert_eq!(shell(&mut w).threads[0].title, "first");
    assert_eq!(t.page.turns.len(), 1);
    assert!(t.page.turns[0].end.is_none());
    let id = home.read("launches");
    let session = id.trim();
    assert!(session.parse::<RequestId>().is_ok());
    let args = home.read("args");
    assert!(!args.contains("stream-json") && !args.lines().any(|a| a == "-p"));
    let instance = t.live.interactive.unwrap().instance;
    let attach = Call::AgentTerminal {
        instance,
        call: Pty::Show(SIZE),
    };
    let Reply::Terminal(screen) = w.call(attach.clone()) else {
        panic!()
    };
    assert!(format!("{screen:?}").contains("terminal only"));
    assert_eq!(
        w.result(Call::ReturnToNative { instance })
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    assert_eq!(
        w.result(Call::ReturnToNative {
            instance: RequestId::new_v4()
        })
        .unwrap_err()
        .code,
        ErrorCode::Gone
    );
    assert_eq!(
        w.result(interact(Place::Thread(T))).unwrap_err().code,
        ErrorCode::Busy
    );
    assert_eq!(
        home.window().result(send(2, 1)).unwrap_err().code,
        ErrorCode::Busy
    );
    assert!(matches!(
        w.call(Call::Terminal {
            thread: T,
            call: Pty::Open(SIZE)
        }),
        Reply::Terminal(_)
    ));
    let daemon = Path::new(DAEMON);
    let mut back = home.hand_over(daemon, daemon);
    assert!(matches!(back.call(attach.clone()), Reply::Terminal(_)));
    assert!(matches!(
        back.call(Call::Terminal {
            thread: T,
            call: Pty::Show(SIZE)
        }),
        Reply::Terminal(_)
    ));
    let mut t = back.open(T);
    assert_eq!(t.live.interactive.unwrap().instance, instance);
    home.gate("finish");
    back.fold(&mut t, |t| t.page.turns[0].end.is_some());
    assert_eq!(t.page.turns.len(), 1);
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(users(&t), ["first"]);
    assert!(
        t.page
            .items
            .iter()
            .any(|i| i.content == Content::Text("first answer".into())),
        "{t:?}"
    );
    assert_eq!(back.call(Call::ReturnToNative { instance }), Reply::Done);
    let mut t = back.open(T);
    back.fold(&mut t, |t| t.live.interactive.is_none());
    assert_eq!(home.read("launches"), id);
    assert_eq!(back.result(attach).unwrap_err().code, ErrorCode::Gone);
    assert_eq!(back.call(interact(Place::Thread(T))), Reply::Thread(T));
    let mut t = back.open(T);
    back.fold(&mut t, |t| t.live.interactive.is_none());
    assert_eq!(home.read("launches"), id.repeat(2));
    assert_eq!(users(&t), ["first", "resumed"]);
    assert_eq!(t.page.turns.len(), 2);
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert!(
        t.page
            .items
            .iter()
            .any(|i| i.content == Content::Text("last answer".into()))
    );
    assert!(!format!("{t:?}").contains("terminal only"));
    home.stop(true);
}

#[test]
fn interactive_starts_in_and_restores_the_threads_worktree() {
    let (mut home, mut w) = setup("#!/bin/sh\npwd >> \"$HOME/folders\"\n", true);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_none());
    let tree = shell(&mut w).threads[0].worktree.clone().unwrap();
    assert_eq!(home.read("folders").trim(), tree.folder);
    let config: serde_json::Value =
        serde_json::from_str(&home.read(&format!("{WORK}/.claude.json"))).unwrap();
    let repo = home.path("project").canonicalize().unwrap();
    assert_eq!(
        config["projects"],
        serde_json::json!({ (repo.to_str().unwrap()): {"hasTrustDialogAccepted":true} })
    );
    assert_eq!(w.call(Call::RemoveWorktree { thread: T }), Reply::Done);
    assert!(!Path::new(&tree.folder).exists());
    assert_eq!(w.call(interact(Place::Thread(T))), Reply::Thread(T));
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_none());
    assert_eq!(home.read("folders"), format!("{}\n", tree.folder).repeat(2));
    assert_eq!(shell(&mut w).threads[0].worktree.as_ref(), Some(&tree));
    home.stop(true);
}

#[cfg(target_os = "linux")]
#[test]
fn changing_sessions_in_the_pty_pauses_the_transcript_until_exit() {
    let script = r#"#!/bin/sh
set -eu
mkdir -p "$CLAUDE_CONFIG_DIR/sessions"
start=$(sed 's/^.*) //' /proc/$$/stat | cut -d" " -f20)
printf '{"sessionId":"different","procStart":"%s"}' "$start" > "$CLAUDE_CONFIG_DIR/sessions/$$.json"
while [ ! -f leave ]; do sleep 0.05; done
"#;
    let (mut home, mut w) = setup(script, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.live.interactive.is_none_or(|owner| owner.detached)
    });
    assert!(t.live.interactive.is_some());
    assert!(t.page.items.iter().any(|i| matches!(
        &i.content,
        Content::Notice(Notice::Said { warning: true, .. })
    )));
    assert_eq!(w.result(send(2, 1)).unwrap_err().code, ErrorCode::Busy);
    home.gate("leave");
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_none());
    assert!(t.live.sessions.is_empty());
    home.stop(true);
}

const NATIVE_ID: &str = "12a530d5-0056-4587-adad-c716ae14d3e9";

fn native_then_pty(script: &str) -> (Home, Window) {
    let mut home = accounts("tools", "");
    std::os::unix::fs::symlink(CLAUDE, home.path("native")).unwrap();
    let wrapper = r#"#!/bin/sh
set -eu
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
if [ "$1" = -p ]; then
  if [ "$PWD" = "$HOME/project" ]; then
    echo "$@" >> "$HOME/native-args"
    echo '{"type":"user","message":{"content":"already in Native"}}' >> "$dir/12a530d5-0056-4587-adad-c716ae14d3e9.jsonl"
  fi
  exec "$HOME/native" "$@"
fi
"#;
    executable(&home, "override", &format!("{wrapper}{script}"));
    let mut cmd = crate::terminal::with_shells(&home);
    cmd.env("BATTLECRUISER_CLAUDE", home.path("override"));
    let mut w = home.spawn(cmd);
    w.start(&home);
    assert_eq!(outcome(&w.ended()), &Outcome::Completed);
    home.write(&format!("{WORK}/fixture"), "resume_other_account");
    (home, w)
}

/// A CLI that works until its terminal goes, and writes then what it writes when the person stops it.
const WORKS: &str = r#"
id=
while [ "$#" -gt 0 ]; do [ "$1" = --resume ] && id=$2; shift; done
file="$dir/$id.jsonl"
trap 'echo "{\"type\":\"user\",\"message\":{\"content\":\"[Request interrupted by user]\"}}" >> "$file"; exit' HUP
echo '{"type":"user","message":{"content":"long work"}}' >> "$file"
while :; do sleep 0.05; done
"#;

#[cfg(target_os = "linux")]
#[test]
fn a_terminal_that_ends_with_the_daemon_is_an_agent_that_was_cut() {
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let (mut home, mut w) = native_then_pty(WORKS);
        assert_eq!(w.call(interact(Place::Thread(T))), Reply::Thread(T));
        let mut t = w.open(T);
        w.fold(&mut t, |t| users(t) == ["m1", "long work"]);
        assert!(t.page.turns.last().unwrap().end.is_none());
        assert_eq!(unsafe { libc::kill(home.pid() as i32, signal) }, 0);
        match signal {
            libc::SIGTERM => home.wait(),
            _ => home.kill(),
        }
        let mut cmd = crate::terminal::with_shells(&home);
        cmd.env("BATTLECRUISER_CLAUDE", home.path("override"));
        let mut w = home.spawn(cmd);
        assert!(shell(&mut w).interrupted.contains(&T), "signal {signal}");
        let go_on = Call::Resume {
            thread: T,
            go_on: true,
        };
        assert_eq!(w.call(go_on), Reply::Done);
        let t = w.ended();
        assert_eq!(outcome(&t), &Outcome::Completed);
        assert!(users(&t).last().unwrap().contains("Your turn was cut"));
        let args = home.read("native-args");
        let last = args.lines().last().unwrap();
        assert!(last.contains(&format!("--resume {NATIVE_ID} ")));
        assert!(shell(&mut w).interrupted.is_empty());
        home.stop(true);
    }
}

#[test]
fn native_terminal_native_resumes_the_same_session_twice() {
    let (mut home, mut w) = native_then_pty(STAND_IN);
    assert_eq!(w.call(interact(Place::Thread(T))), Reply::Thread(T));
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_none());
    assert_eq!(home.read("launches").trim(), NATIVE_ID);
    assert_eq!(users(&t), ["m1", "resumed"]);
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let t = w.ended();
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(users(&t), ["m1", "resumed", "m2"]);
    let args = home.read("native-args");
    assert_eq!(args.lines().count(), 2);
    assert!(
        args.lines()
            .last()
            .unwrap()
            .contains(&format!("--resume {NATIVE_ID} "))
    );
    home.stop(true);
}

#[cfg(target_os = "linux")]
#[test]
fn a_fast_switch_saves_only_the_original_and_reserves_the_other_profiles_session() {
    let script = r#"
test -t 0
while [ "$1" != --session-id ]; do shift; done
id=$2
echo "$id" > "$HOME/original"
file="$dir/$id.jsonl"
cat > "$file" <<EOF
{"type":"user","uuid":"1","message":{"content":"before clear"}}
{"type":"assistant","uuid":"2","message":{"content":[{"type":"tool_use","name":"Bash","id":"x","input":{"command":"pwd"}}]}}
{"type":"user","uuid":"3","message":{"content":[{"type":"tool_result","tool_use_id":"x","content":"here"}]}}
{"type":"assistant","uuid":"4","message":{"content":[{"type":"text","text":"saved answer"}],"stop_reason":"end_turn"}}
{"type":"system","uuid":"5","subtype":"turn_duration"}
EOF
mkdir -p "$CLAUDE_CONFIG_DIR/sessions"
start=$(sed 's/^.*) //' /proc/$$/stat | cut -d" " -f20)
other=12a530d5-0056-4587-adad-c716ae14d3e9
printf '{"sessionId":"%s","procStart":"%s"}' "$other" "$start" > "$CLAUDE_CONFIG_DIR/sessions/$$.json"
echo '{"type":"user","message":{"content":"other session"}}' >> "$dir/$other.jsonl"
while [ ! -f leave ]; do sleep 0.05; done
"#;
    let (mut home, mut w) = native_then_pty(script);
    std::os::unix::fs::symlink(
        home.path(&format!("{WORK}/projects")),
        home.path(&format!("{SECOND}/projects")),
    )
    .unwrap();
    let Reply::Thread(second) = w.call(Call::Interact {
        place: Place::NewIn(ProjectId(1)),
        config: config(2),
        worktree: false,
    }) else {
        panic!()
    };
    let mut t = w.open(second);
    w.fold(&mut t, |t| t.live.interactive.is_none_or(|o| o.detached));
    assert!(t.live.interactive.is_some(), "{t:?}");
    assert_eq!(users(&t), ["before clear"]);
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(t.live.sessions, [AccountId(2)]);
    assert!(
        t.page
            .items
            .iter()
            .any(|i| i.content == Content::Text("saved answer".into()))
    );
    assert!(matches!(
        t.page.items.last().unwrap().content,
        Content::Notice(Notice::Said { warning: true, .. })
    ));
    assert_eq!(w.result(send(2, 1)).unwrap_err().code, ErrorCode::Busy);
    assert_eq!(
        w.result(interact(Place::Thread(T))).unwrap_err().code,
        ErrorCode::Busy
    );
    assert_eq!(home.read("native-args").lines().count(), 1);
    home.gate("leave");
    w.fold(&mut t, |t| t.live.interactive.is_none());
    assert_eq!(users(&t), ["before clear"]);
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    assert_eq!(outcome(&w.ended()), &Outcome::Completed);
    home.stop(true);
}

#[test]
fn missing_records_and_non_regular_journals_leave_a_warning_without_a_session() {
    for script in [
        "#!/bin/sh\necho 'only the person sees this'\n",
        r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
mkfifo "$dir/$2.jsonl"
"#,
    ] {
        let (mut home, mut w) = setup(script, false);
        let mut t = w.open(T);
        w.fold(&mut t, |t| t.live.interactive.is_none());
        assert!(t.live.sessions.is_empty());
        assert!(t.page.turns.is_empty());
        assert!(t.page.items.iter().any(|item| matches!(
            &item.content, Content::Notice(Notice::Said{warning:true,text}) if text.contains("Native")
        )));
        home.stop(true);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_late_switch_finishes_the_unterminated_answer_in_the_original_file() {
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir" "$CLAUDE_CONFIG_DIR/sessions"
file="$dir/$2.jsonl"
echo '{"type":"user","message":{"content":"question"}}' > "$file"
printf '%s' '{"type":"assistant","message":{"content":[{"type":"text","text":"' >> "$file"
while [ ! -f finish ]; do sleep 0.05; done
printf '%s' 'answer"}],"stop_reason":"end_turn"}}' >> "$file"
start=$(sed 's/^.*) //' /proc/$$/stat | cut -d" " -f20)
printf '{"sessionId":"different","procStart":"%s"}' "$start" > "$CLAUDE_CONFIG_DIR/sessions/$$.json"
while [ ! -f leave ]; do sleep 0.05; done
"#;
    let (mut home, mut w) = setup(script, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.page.items.is_empty());
    home.gate("finish");
    w.fold(&mut t, |t| t.live.interactive.is_none_or(|o| o.detached));
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(users(&t), ["question"]);
    assert_eq!(
        t.page
            .items
            .iter()
            .filter(|i| i.content == Content::Text("answer".into()))
            .count(),
        1
    );
    home.gate("leave");
    w.fold(&mut t, |t| t.live.interactive.is_none());
    home.stop(true);
}

#[cfg(target_os = "linux")]
#[test]
fn a_background_session_prevents_launch_after_the_pty_exits() {
    let (mut home, mut w) =
        native_then_pty("echo ready > ready\nwhile [ ! -f leave ]; do sleep 0.05; done\n");
    assert_eq!(w.call(interact(Place::Thread(T))), Reply::Thread(T));
    until(WAIT, || home.path("project/ready").exists().then_some(()));
    let pid = std::process::id();
    let start = bc_engine::system::started(pid as i32).unwrap();
    let sessions = home.path(&format!("{SECOND}/sessions"));
    fs::create_dir_all(&sessions).unwrap();
    std::os::unix::fs::symlink(
        home.path(&format!("{WORK}/projects")),
        home.path(&format!("{SECOND}/projects")),
    )
    .unwrap();
    let metadata = sessions.join(format!("{pid}.json"));
    fs::write(
        &metadata,
        json!({"sessionId":NATIVE_ID, "procStart":start}).to_string(),
    )
    .unwrap();
    home.gate("leave");
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_none());
    assert!(t.page.items.iter().any(|i|matches!(&i.content, Content::Notice(Notice::Said{warning:true,text}) if text.contains("no new"))));
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let t = w.ended();
    assert!(
        matches!(outcome(&t),Outcome::Failed(Failure::Agent { message }) if message.contains("already running"))
    );
    assert_eq!(users(&t), ["m1"]);
    assert_eq!(home.read("native-args").lines().count(), 1);
    fs::remove_file(metadata).unwrap();
    assert_eq!(w.call(send(3, 1)), Reply::Done);
    assert_eq!(outcome(&w.ended()), &Outcome::Completed);
    home.stop(true);
}

#[test]
fn an_earlier_prompt_cannot_clear_a_recalled_draft_and_help_does_not_trap_it() {
    use bc_proto::terminal::{Input, Key};
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
read -r prompt
while [ ! -f save ]; do sleep 0.05; done
cat >> "$dir/$2.jsonl" <<'EOF'
{"type":"user","message":{"content":"first"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"}}
{"type":"system","subtype":"turn_duration"}
EOF
exec sleep 60
"#;
    let (mut home, mut w) = setup(script, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_some_and(|o| o.ready));
    let instance = t.live.interactive.unwrap().instance;
    let back = || Call::ReturnToNative { instance };
    let terminal = |call| Call::AgentTerminal { instance, call };
    let input = |input| terminal(Pty::Input(input));
    let key = |key| {
        input(Input::Key {
            key,
            mods: Default::default(),
        })
    };
    w.call(terminal(Pty::Show(SIZE)));
    w.call(input(Input::Text("first".into())));
    w.call(key(Key::Enter));
    w.call(key(Key::Up));
    home.gate("save");
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    assert!(w.result(back()).unwrap_err().message.contains("discard"));
    w.call(key(Key::Escape));
    w.call(input(Input::Text("/help".into())));
    w.call(key(Key::Enter));
    until(WAIT, || {
        w.result(back())
            .unwrap_err()
            .message
            .contains("discard")
            .then_some(())
    });
    assert_eq!(w.call(back()), Reply::Done);
    home.stop(true);
}

#[test]
fn native_keeps_queued_prompts_and_unsaved_input_in_the_terminal() {
    use bc_proto::terminal::{Input, Key};
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
file="$dir/$2.jsonl"
for n in first second; do
  read -r prompt
  test "$prompt" = "$n"
  while [ ! -f "$n" ]; do sleep 0.05; done
  printf '{"type":"user","message":{"content":"%s"}}\n' "$n" >> "$file"
  echo '{"type":"assistant","message":{"content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"}}' >> "$file"
  echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
done
read -r rest
"#;
    let (mut home, mut w) = setup(script, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_some_and(|o| o.ready));
    let instance = t.live.interactive.unwrap().instance;
    let back = || Call::ReturnToNative { instance };
    let terminal = |call| Call::AgentTerminal { instance, call };
    let input = |input| terminal(Pty::Input(input));
    let key = |key| {
        input(Input::Key {
            key,
            mods: Default::default(),
        })
    };
    w.call(terminal(Pty::Show(SIZE)));
    for prompt in ["first", "second"] {
        w.call(input(Input::Text(prompt.into())));
        w.call(key(Key::Enter));
    }
    home.gate("first");
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!(w.result(back()).unwrap_err().code, ErrorCode::Busy);
    w.call(input(Input::Paste("x".into())));
    home.gate("second");
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.get(1).is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!(users(&t), ["first", "second"]);
    assert_eq!(w.result(back()).unwrap_err().code, ErrorCode::Busy);
    w.call(key(Key::Backspace));
    w.call(key(Key::Up));
    until(WAIT, || {
        w.result(back())
            .unwrap_err()
            .message
            .contains("discard")
            .then_some(())
    });
    assert_eq!(w.call(back()), Reply::Done);
    assert!(w.open(T).live.interactive.is_none());
    home.stop(true);
}

#[test]
fn the_native_button_waits_for_a_saved_turn_then_resumes_the_same_session() {
    let script = r#"
while [ "$1" != --resume ]; do shift; done
id=$2
printf '%s' "$id" > "$HOME/resumed"
file="$dir/$id.jsonl"
echo '{"type":"user","message":{"content":"the terminal prompt"}}' >> "$file"
while [ ! -f finish ]; do sleep 0.05; done
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"saved reply"}],"stop_reason":"end_turn"}}' >> "$file"
echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
exec sleep 60
"#;
    let (mut home, mut w) = native_then_pty(script);
    assert_eq!(w.call(interact(Place::Thread(T))), Reply::Thread(T));
    let mut t = w.open(T);
    w.fold(&mut t, |t| users(t).len() == 2);
    assert_eq!(home.read("resumed"), NATIVE_ID);
    let instance = t.live.interactive.unwrap().instance;
    let back = Call::ReturnToNative { instance };
    assert_eq!(
        home.window().result(back.clone()).unwrap_err().code,
        ErrorCode::Gone
    );
    w.call(Call::AgentTerminal {
        instance,
        call: Pty::Show(SIZE),
    });
    assert_eq!(w.result(back.clone()).unwrap_err().code, ErrorCode::Busy);
    home.gate("finish");
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.page.turns[1].end.is_some());
    assert_eq!(w.call(back), Reply::Done);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_none());
    assert_eq!(users(&t), ["m1", "the terminal prompt"]);
    assert!(
        t.page
            .items
            .iter()
            .any(|i| i.content == Content::Text("saved reply".into()))
    );
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let t = w.ended();
    assert_eq!(users(&t), ["m1", "the terminal prompt", "m2"]);
    assert!(
        home.read("native-args")
            .lines()
            .last()
            .unwrap()
            .contains(&format!("--resume {NATIVE_ID} "))
    );
    home.stop(true);
}

#[test]
fn shift_enter_is_a_newline_in_claude_and_close_confirms_unsaved_input() {
    use bc_proto::terminal::{Input, Key, Mods};
    let script = r#"#!/bin/sh
set -eu
stty raw -echo
touch "$HOME/ready"
head -c4 > "$HOME/typed"
exec sleep 60
"#;
    let (mut home, mut w) = setup(script, false);
    until(WAIT, || home.path("ready").exists().then_some(()));
    let instance = w.open(T).live.interactive.unwrap().instance;
    let terminal = |call| Call::AgentTerminal { instance, call };
    let enter = |shift| Input::Key {
        key: Key::Enter,
        mods: Mods {
            shift,
            ..Default::default()
        },
    };
    let close = |stop| Call::CloseThread { thread: T, stop };
    w.call(terminal(Pty::Show(SIZE)));
    for message in ["first\nsecond", "x\x1b[201~", "x\ry"] {
        assert_eq!(
            w.result(terminal(Pty::Submit(message.into())))
                .unwrap_err()
                .code,
            ErrorCode::Busy
        );
    }
    w.call(terminal(Pty::Input(Input::Text("a".into()))));
    w.call(terminal(Pty::Input(enter(true))));
    assert_eq!(
        w.result(terminal(Pty::Submit("oops".into())))
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    assert_eq!(w.result(close(false)).unwrap_err().code, ErrorCode::Busy);
    for key in [Input::Text("b".into()), enter(false)] {
        w.call(terminal(Pty::Input(key)));
    }
    until(WAIT, || {
        (fs::read(home.path("typed")).ok()?.len() == 4).then_some(())
    });
    assert_eq!(home.read("typed"), "a\nb\r");
    assert_eq!(w.result(close(false)).unwrap_err().code, ErrorCode::Busy);
    assert_eq!(w.call(close(true)), Reply::Done);
    assert_eq!(
        w.result(terminal(Pty::Show(SIZE))).unwrap_err().code,
        ErrorCode::Gone
    );
    assert_eq!(w.call(Call::ReopenThread { thread: T }), Reply::Done);
    assert!(w.open(T).live.interactive.is_none());
    home.stop(true);
}

#[test]
fn closing_an_active_terminal_waits_for_confirmation_and_keeps_saved_messages() {
    let (mut home, mut w) = setup(STAND_IN, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.page.items.is_empty());
    let close = |stop| Call::CloseThread { thread: T, stop };
    assert_eq!(w.result(close(false)).unwrap_err().code, ErrorCode::Busy);
    assert!(w.open(T).live.interactive.is_some());
    assert_eq!(w.call(close(true)), Reply::Done);
    assert_eq!(w.call(Call::ReopenThread { thread: T }), Reply::Done);
    let t = w.open(T);
    assert_eq!(users(&t), ["first"]);
    assert!(t.live.interactive.is_none());
    assert!(t.page.turns[0].end.is_some());
    home.stop(true);
}

#[test]
fn auto_checks_in_hybrid_keep_the_original_message_and_do_not_repeat() {
    let text = format!("{}\n\ncheck this", machines::CHECK_HINT);
    let first = format!("\x1b[200~{text}\x1b[201~\r");
    let second = "\x1b[200~another\x1b[201~\r";
    let script = format!(
        r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
stty raw -echo
printf '\033[?2004hready'
head -c{} > "$HOME/typed"
echoing() {{
  printf '%s\n' "$1" '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"ok"}}],"stop_reason":"end_turn"}}}}' '{{"type":"system","subtype":"turn_duration"}}' >> "$file"
}}
file="$dir/$2.jsonl"
echoing '{}'
head -c{} >> "$HOME/typed"
echoing '{{"type":"user","message":{{"content":"another"}}}}'
exec sleep 60
"#,
        first.len(),
        json!({"type":"user","message":{"content":text}}),
        second.len()
    );
    let (mut home, mut w, project) = prepared(&script, true);
    enable_checks(&home);
    assert_eq!(
        w.call(Call::StartInteractive {
            project,
            request: RequestId::new_v4(),
            config: config(1),
            was: Prompt::default(),
            prompt: "check this".into(),
            worktree: true,
            approach: None,
        }),
        Reply::Thread(T)
    );
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!(users(&t), ["check this"]);
    assert!(t.live.pending.is_empty());
    let instance = t.live.interactive.unwrap().instance;
    let call = |call| Call::AgentTerminal { instance, call };
    w.call(call(Pty::Show(SIZE)));
    assert_eq!(w.call(call(Pty::Submit("another".into()))), Reply::Done);
    w.fold(&mut t, |t| {
        t.page.turns.get(1).is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!(users(&t), ["check this", "another"]);
    assert_eq!(home.read("typed"), format!("{first}{second}"));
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
fn hybrid_waits_for_the_cli_to_enable_paste_before_sending_the_first_message() {
    let script = r#"#!/bin/sh
set -eu
test -t 0 && test -t 1
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
printf 'opening'
sleep 0.15
stty raw -echo
printf '\033[?2004hready'
head -c16 > "$HOME/typed"
cat >> "$dir/$2.jsonl" <<'END'
{"type":"user","message":{"content":"a\nb"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"saved reply"}],"stop_reason":"end_turn"}}
{"type":"system","subtype":"turn_duration"}
END
exec sleep 60
"#;
    let (mut home, mut w, project) = prepared(script, true);
    let call = Call::StartInteractive {
        project,
        request: RequestId::new_v4(),
        config: config(1),
        was: Prompt::default(),
        prompt: "a\nb".into(),
        worktree: true,
        approach: None,
    };
    assert_eq!(w.call(call.clone()), Reply::Thread(T));
    assert_eq!(w.call(call), Reply::Thread(T));
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!(home.read("typed"), "\x1b[200~a\nb\x1b[201~\r");
    assert_eq!(users(&t), ["a\nb"]);
    assert!(t.live.pending.is_empty());
    assert!(t.live.interactive.is_some_and(|o| o.ready && o.recorded));
    assert_eq!(shell(&mut w).threads.len(), 1);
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
fn a_skill_reaches_a_hybrid_agent_and_the_transcript_keeps_the_words_of_the_person() {
    let told = ["fix it", "and the tests"].map(|task| {
        format!("Do this with Yamato, a skill of Battlecruiser. Run \"$BATTLECRUISERD\" agents skill yamato standard and follow what it prints.\n\n{task}")
    });
    // The hint for checks goes with the first message too, before the skill.
    let told = [
        format!("{}\n\n{}", machines::CHECK_HINT, told[0]),
        told[1].clone(),
    ];
    let typed = (told.each_ref()).map(|told| format!("\x1b[200~{told}\x1b[201~\r"));
    let [first, second] = told.map(|t| json!({"type":"user","message":{"content":t}}));
    let script = format!(
        r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
"$BATTLECRUISERD" agents skill yamato > "$HOME/guide"
stty raw -echo
printf '\033[?2004hready'
head -c{} > "$HOME/typed"
cat >> "$dir/$2.jsonl" <<'END'
{first}
END
head -c{} > "$HOME/more"
until [ -e "$HOME/go" ]; do sleep 0.05; done
cat >> "$dir/$2.jsonl" <<'END'
{second}
{{"type":"assistant","message":{{"content":[{{"type":"text","text":"saved reply"}}],"stop_reason":"end_turn"}}}}
{{"type":"system","subtype":"turn_duration"}}
END
exec sleep 60
"#,
        typed[0].len(),
        typed[1].len(),
    );
    let (mut home, mut w, project) = prepared(&script, true);
    enable_checks(&home);
    let mut skill = Skill::Yamato.usual();
    skill.on = true;
    assert_eq!(w.call(Call::SetSkill(skill)), Reply::Done);
    let call = Call::StartInteractive {
        project,
        request: RequestId::new_v4(),
        config: config(1),
        was: Prompt::default(),
        prompt: "/yamato fix it".into(),
        worktree: false,
        approach: None,
    };
    assert_eq!(w.call(call), Reply::Thread(T));
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.pending.is_empty());
    let instance = t.live.interactive.unwrap().instance;
    let terminal = |call| Call::AgentTerminal { instance, call };
    until(WAIT, || {
        format!("{:?}", w.call(terminal(Pty::Show(SIZE))))
            .contains("ready")
            .then_some(())
    });
    let more = Pty::Submit("/yamato and the tests".into());
    assert_eq!(w.call(terminal(more)), Reply::Done);
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.live.pending.is_empty());
    assert_eq!(t.live.pending[0].prompt.text, "/yamato and the tests");
    fs::write(home.path("go"), "").unwrap();
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!([home.read("typed"), home.read("more")], typed);
    assert_eq!(users(&t), ["/yamato fix it", "/yamato and the tests"]);
    assert!(t.live.pending.is_empty());
    assert!(home.read("guide").contains("start yamato:standard:STAGE"));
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
fn hybrid_submits_one_multiline_message_and_an_idle_background_tab_closes_and_resumes() {
    let script = r#"
while [ "$1" != --resume ]; do shift; done
stty raw -echo
printf '\033[?2004hready'
head -c16 > "$HOME/typed"
cat >> "$dir/$2.jsonl" <<'END'
{"type":"user","message":{"content":"a\nb"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"saved reply"}],"stop_reason":"end_turn"}}
{"type":"system","subtype":"turn_duration"}
END
exec sleep 60
"#;
    let (mut home, mut w) = native_then_pty(script);
    w.call(interact(Place::Thread(T)));
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.interactive.is_some_and(|o| o.ready));
    let instance = t.live.interactive.unwrap().instance;
    let terminal = |call| Call::AgentTerminal { instance, call };
    let submit = || terminal(Pty::Submit("a\nb".into()));
    assert_eq!(w.result(submit()).unwrap_err().code, ErrorCode::Gone);
    until(WAIT, || {
        format!("{:?}", w.call(terminal(Pty::Show(SIZE))))
            .contains("ready")
            .then_some(())
    });
    assert_eq!(w.call(submit()), Reply::Done);
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.get(1).is_some_and(|turn| turn.end.is_some())
    });
    assert_eq!(home.read("typed"), "\x1b[200~a\nb\x1b[201~\r");
    assert_eq!(users(&t), ["m1", "a\nb"]);
    w.call(terminal(Pty::Close));
    assert_eq!(
        home.window().call(Call::CloseThread {
            thread: T,
            stop: false
        }),
        Reply::Done
    );
    assert_eq!(w.call(Call::ReopenThread { thread: T }), Reply::Done);
    assert!(w.open(T).live.interactive.is_none());
    w.call(send(2, 1));
    assert_eq!(users(&w.ended()), ["m1", "a\nb", "m2"]);
    assert!(
        home.read("native-args")
            .lines()
            .last()
            .unwrap()
            .contains(&format!("--resume {NATIVE_ID} "))
    );
    home.stop(true);
}

#[test]
fn agents_prompt_reaches_the_live_terminal_once_and_waits_for_its_answer() {
    let script = r#"#!/bin/sh
set -eu
if [ "$BATTLECRUISER_THREAD" != 1 ]; then exec sleep 60; fi
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
file="$dir/$2.jsonl"
stty raw -echo
printf '\033[?2004hready'
echo '{"type":"user","message":{"content":"first"}}' >> "$file"
echo '{"type":"assistant","message":{"id":"one","content":[{"type":"text","text":"old answer"}],"stop_reason":"end_turn"}}' >> "$file"
echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
head -c "$(wc -c < "$HOME/expected")" > "$HOME/typed"
until [ -f "$HOME/echo" ]; do sleep 0.05; done
cat "$HOME/echo" >> "$file"
echo '{"type":"assistant","message":{"id":"two","content":[{"type":"text","text":"new answer"}],"stop_reason":"end_turn"}}' >> "$file"
echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
head -c "$(wc -c < "$HOME/expected")" > "$HOME/unconfirmed"
"#;
    let (mut home, mut w, project) = prepared(script, false);
    let text = "e ai\n\n(Sent by the agent of the thread \"Source\")";
    let expected = format!("\x1b[200~{text}\x1b[201~\r");
    home.write("expected", &expected);
    w.call(interact(Place::NewIn(project)));
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    let instance = t.live.interactive.unwrap().instance;
    let Reply::Thread(source) = w.call(interact(Place::NewIn(project))) else {
        panic!()
    };
    w.call(Call::Rename {
        thread: source,
        title: "Source".into(),
    });
    w.call(Call::SaveDraft {
        place: Place::Thread(T),
        was: Prompt::default(),
        prompt: "keep".into(),
    });
    let prompt = |message: &str| {
        let mut cmd = home.command();
        cmd.env(home::THREAD_VAR, source.0.to_string())
            .args(["agents", "prompt", "--wait", "1", message])
            .stdout(std::process::Stdio::piped());
        cmd.spawn().unwrap()
    };
    assert!(!prompt("/exit").wait().unwrap().success());
    assert!(
        home.read("log")
            .contains("Use the computer to run terminal commands.")
    );
    let mut cli = prompt("e ai");
    w.fold(&mut t, |t| !t.live.pending.is_empty());
    assert_eq!(t.live.pending[0].prompt.text, text);
    assert!(cli.try_wait().unwrap().is_none());
    let record = json!({"type":"user","message":{"content":text}});
    home.write("writing", &format!("{record}\n"));
    fs::rename(home.path("writing"), home.path("echo")).unwrap();
    until(WAIT, || cli.try_wait().unwrap());
    let out = cli.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", home.read("log"));
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["answer"], "new answer");
    let t = w.open(T);
    assert_eq!(users(&t), ["first", text]);
    assert_eq!(t.live.interactive.unwrap().instance, instance);
    assert!(t.live.pending.is_empty());
    assert_eq!(home.read("typed"), expected);
    let mut lost = prompt("lost");
    until(WAIT, || lost.try_wait().unwrap());
    let refused = lost.wait_with_output().unwrap();
    assert!(!refused.status.success());
    assert!(refused.stdout.is_empty());
    assert!(home.read("log").contains("did not confirm receipt"));
    assert_eq!(home.read("unconfirmed"), expected.replace("e ai", "lost"));
    assert_eq!(
        w.call(Call::Draft {
            place: Place::Thread(T)
        }),
        Reply::Draft("keep".into())
    );
    home.stop(false);
}

#[test]
fn a_paired_phone_can_send_once_to_hybrid_without_access_to_the_terminal() {
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
file="$dir/$2.jsonl"
stty raw -echo
printf '\033[?2004hready'
echo '{"type":"user","message":{"content":"first"}}' >> "$file"
echo '{"type":"assistant","message":{"id":"one","content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"}}' >> "$file"
echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
head -c17 > "$HOME/typed"
until [ -f "$HOME/echo" ]; do sleep 0.05; done
echo '{"type":"user","message":{"content":"e ai"}}' >> "$file"
head -c17 > "$HOME/more"
echo '{"type":"user","message":{"content":"more"}}' >> "$file"
echo '{"type":"assistant","message":{"id":"ask","content":[{"type":"tool_use","id":"q","name":"AskUserQuestion","input":{"questions":[{"header":"Color","question":"Which color?","options":[{"label":"Red"},{"label":"Blue"}]}]}}],"stop_reason":"tool_use"}}' >> "$file"
exec sleep 60
"#;
    let mut home = accounts("", "");
    home.tailscale = Some(crate::phone::fake::Tailscale::start());
    let (mut home, mut w, project) = prepared_in(home, script, false);
    w.call(interact(Place::NewIn(project)));
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.first().is_some_and(|turn| turn.end.is_some())
    });
    let instance = t.live.interactive.unwrap().instance;
    let site = crate::phone::Site::open(&mut w);
    let pass = site.pair(&mut w);
    let mut phone = site.talk(&pass);
    let send = |n, text: &str| Call::Send {
        by: None,
        request: RequestId::from_u128(n),
        thread: T,
        account: AccountId(1),
        was: text.into(),
        prompt: text.into(),
    };
    let save = |text: &str| Call::SaveDraft {
        place: Place::Thread(T),
        was: Prompt::default(),
        prompt: text.into(),
    };
    let draft = Call::Draft {
        place: Place::Thread(T),
    };
    let terminal = Call::AgentTerminal {
        instance,
        call: Pty::Show(SIZE),
    };
    assert_eq!(phone.result(terminal).unwrap_err().code, ErrorCode::Denied);
    assert_eq!(
        w.result(send(1, "desktop")).unwrap_err().code,
        ErrorCode::Busy
    );
    assert_eq!(phone.call(save("e ai")), Reply::Done);
    for text in [" /exit", "!pwd", "x\u{1b}[201~"] {
        assert_eq!(
            phone.result(send(2, text)).unwrap_err().code,
            ErrorCode::Busy
        );
    }
    assert_eq!(phone.call(draft.clone()), Reply::Draft("e ai".into()));
    assert!(phone.open(T).live.pending.is_empty());

    // Lose the reply, then retry before and after the session record.
    let first = send(3, "e ai");
    phone.say(&ClientMsg::Call {
        id: 1000,
        call: first.clone(),
    });
    drop(phone);
    let mut phone = site.talk(&pass);
    assert_eq!(phone.call(first.clone()), Reply::Done);
    assert_eq!(phone.call(draft.clone()), Reply::Draft(Draft::default()));
    let mut seen = phone.open(T);
    assert_eq!(seen.live.pending.len(), 1);
    assert_eq!(seen.live.activity, Activity::Resting);
    assert_eq!(seen.page.turns.len(), 1);
    home.write("echo", "");
    phone.fold(&mut seen, |t| t.live.pending.is_empty());
    assert_eq!(users(&seen), ["first", "e ai"]);
    assert_eq!(phone.call(first), Reply::Done);
    assert_eq!(phone.call(send(4, "more")), Reply::Done);
    w.fold(&mut t, |t| {
        t.live.interactive.is_some_and(|o| o.prompt.is_some())
    });
    assert_eq!(users(&t), ["first", "e ai", "more"]);
    assert_eq!(home.read("typed"), "\x1b[200~e ai\x1b[201~\r");
    assert_eq!(home.read("more"), "\x1b[200~more\x1b[201~\r");
    assert_eq!(phone.call(save("keep")), Reply::Done);
    assert_eq!(
        phone.result(send(5, "keep")).unwrap_err().code,
        ErrorCode::Busy
    );
    assert_eq!(phone.call(draft), Reply::Draft("keep".into()));
    assert!(phone.open(T).live.pending.is_empty());
    home.stop(false);
}

#[test]
fn hybrid_shows_a_live_claude_question_across_reload_and_rejects_stale_answers() {
    use bc_proto::terminal::{Key, PromptKind};
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
file="$dir/$2.jsonl"
stty raw -echo
printf 'Ask  Color  Shape  Submit'
echo '{"type":"user","message":{"content":"choose"}}' >> "$file"
echo '{"type":"assistant","message":{"id":"ask","content":[{"type":"tool_use","id":"q","name":"AskUserQuestion","input":{"questions":[{"header":"Color","question":"Which color?","options":[{"label":"Red"},{"label":"Blue"}]},{"header":"Shape","question":"Which shape?","options":[{"label":"Square"},{"label":"Circle"}]}]}}],"stop_reason":"tool_use"}}' >> "$file"
head -c7 > "$HOME/answer"
echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"q","content":"Answered"}]}}' >> "$file"
echo '{"type":"assistant","message":{"id":"reply","content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"}}' >> "$file"
echo '{"type":"system","subtype":"turn_duration"}' >> "$file"
exec sleep 60
"#;
    let (mut home, mut w) = setup(script, false);
    let mut t = w.open(T);
    let asking = |t: &Transcript| {
        t.live
            .interactive
            .is_some_and(|o| o.prompt == Some(PromptKind::Question))
    };
    w.fold(&mut t, asking);
    assert!(t.live.asks.is_empty());
    let instance = t.live.interactive.unwrap().instance;
    let terminal = |call| Call::AgentTerminal { instance, call };
    let show = |w: &mut Window| {
        let Reply::Terminal(screen) = w.call(terminal(Pty::Show(SIZE))) else {
            panic!()
        };
        screen.frame.dialog.unwrap()
    };
    let old = show(&mut w);
    let daemon = Path::new(DAEMON);
    let mut w = home.hand_over(daemon, daemon);
    let mut t = w.open(T);
    assert!(asking(&t));
    let dialog = show(&mut w);
    let answer = |dialog, key| terminal(Pty::DialogKey { dialog, key });
    assert_eq!(
        w.result(answer(old, Key::Enter)).unwrap_err().code,
        ErrorCode::Gone
    );
    assert_eq!(
        w.result(terminal(Pty::Submit("draft".into())))
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    for key in [Key::Right, Key::Down, Key::Enter] {
        assert_eq!(w.call(answer(dialog, key)), Reply::Done);
    }
    w.fold(&mut t, |t| !asking(t) && t.page.turns[0].end.is_some());
    assert_eq!(home.read("answer"), "\x1b[C\x1b[B\r");
    assert_eq!(
        w.result(answer(dialog, Key::Enter)).unwrap_err().code,
        ErrorCode::Gone
    );
    assert_eq!(users(&t), ["choose"]);
    assert_eq!(w.call(Call::ReturnToNative { instance }), Reply::Done);
    home.stop(true);
}

#[test]
fn hybrid_sends_one_prompt_with_the_original_pictures_and_restores_their_tags() {
    use crate::pictures::PNG;
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
stty -echo icanon icrnl
printf '\033[?2004hready'
IFS= read -r input
printf '%s' "$input" > "$HOME/typed"
line=$(printf '%s' "$input" | sed 's/^......//;s/......$//')
printf '{"type":"user","message":{"content":"%s"}}\n' "$line" >> "$dir/$2.jsonl"
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"got both"}],"stop_reason":"end_turn"}}' >> "$dir/$2.jsonl"
echo '{"type":"system","subtype":"turn_duration"}' >> "$dir/$2.jsonl"
exec sleep 60
"#;
    let (mut home, mut w) = setup(script, false);
    let instance = w.open(T).live.interactive.unwrap().instance;
    let terminal = |call| Call::AgentTerminal { instance, call };
    until(WAIT, || {
        format!("{:?}", w.call(terminal(Pty::Show(SIZE))))
            .contains("ready")
            .then_some(())
    });
    let png = w.keep(PNG, None);
    let jpg = w.keep("/9j/AA==", None);
    let prompt = Prompt {
        text: "[Image #1] compare".into(),
        pictures: vec![png, jpg],
    };
    let mut bad = prompt.clone();
    bad.pictures[1].id.0[0] ^= 1;
    assert_eq!(
        w.result(terminal(Pty::Submit(bad))).unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(w.call(terminal(Pty::Submit(prompt.clone()))), Reply::Done);
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.albums.is_empty());
    let first = home.path(&format!("state/pictures/{}.png", png.id));
    let second = home.path(&format!("state/pictures/{}.jpeg", jpg.id));
    assert_eq!(fs::read(&first).unwrap(), b"\x89PNG\r\n\x1a\n");
    assert_eq!(fs::read(&second).unwrap(), [255, 216, 255, 0]);
    assert_eq!(
        home.read("typed"),
        format!(
            "\x1b[200~[Image #1] @{} [Image #2] @{} compare\x1b[201~",
            first.display(),
            second.display()
        )
    );
    assert_eq!(users(&t), [prompt.text.as_str()]);
    assert_eq!(t.page.items[0].content, Content::User(prompt));
    assert_eq!(t.albums[0].looks.len(), 2);
    assert_eq!(t.live.interactive.unwrap().instance, instance);
    assert_eq!(
        w.call(Call::CloseThread {
            thread: T,
            stop: true
        }),
        Reply::Done
    );
    home.stop(true);
}

#[test]
fn hybrid_reopens_the_idle_session_with_its_new_settings_and_keeps_tool_images() {
    use crate::pictures::{PNG, looked};
    let script = r#"#!/bin/sh
set -eu
echo "$@" >> "$HOME/launches"
while [ "$1" != --resume ] && [ "$1" != --session-id ]; do shift; done
if [ "$1" = --resume ]; then exec sleep 60; fi
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
cat >> "$dir/$2.jsonl" <<'END'
{"type":"user","message":{"content":"look at the picture"}}
{"type":"assistant","message":{"id":"a","content":[{"type":"tool_use","id":"pic","name":"Read","input":{"file_path":"logo.png"}}],"stop_reason":"tool_use"}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"pic","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]}]}}
END
while [ ! -f finish ]; do sleep 0.05; done
echo '{"type":"assistant","message":{"id":"b","content":[{"type":"text","text":"saved"}],"stop_reason":"end_turn"}}' >> "$dir/$2.jsonl"
echo '{"type":"system","subtype":"turn_duration"}' >> "$dir/$2.jsonl"
exec sleep 60
"#;
    let (mut home, mut w) = setup(script, false);
    let mut t = w.open(T);
    w.fold(&mut t, |t| !t.albums.is_empty());
    let [picture] = looked::ids(&t)[..] else {
        panic!("{:?}", t.albums)
    };
    assert_eq!(
        looked::read(&mut w, picture, true),
        Ok(Reply::Data(PNG.into()))
    );
    let instance = t.live.interactive.unwrap().instance;
    let terminal = |call| Call::AgentTerminal { instance, call };
    let mut config = config(1);
    config.model = Some("opus".into());
    config.effort = Some("high".into());
    config.mode = Some("default".into());
    let change = |config| terminal(Pty::Restart(Box::new(config)));
    assert_eq!(
        w.result(change(config.clone())).unwrap_err().code,
        ErrorCode::Gone
    );
    w.call(terminal(Pty::Show(SIZE)));
    assert_eq!(
        w.result(change(config.clone())).unwrap_err().code,
        ErrorCode::Busy
    );
    home.gate("finish");
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.page.turns[0].end.is_some());
    let mut other = config.clone();
    other.account = AccountId(2);
    let err = w.result(change(other)).unwrap_err();
    assert!(err.message.contains("Native"), "{err:?}");
    assert_eq!(w.open(T).live.interactive.unwrap().instance, instance);
    assert_eq!(w.call(change(config.clone())), Reply::Done);
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.live
            .interactive
            .is_some_and(|o| o.ready && o.instance != instance)
    });
    until(WAIT, || {
        (home.read("launches").lines().count() == 2).then_some(())
    });
    let invocations = home.read("launches");
    let [first, second] = invocations.lines().collect::<Vec<_>>()[..] else {
        panic!("{invocations}")
    };
    let id = first
        .split_once("--session-id ")
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    for flag in [
        "--model opus",
        "--effort high",
        "--permission-mode manual",
        &format!("--resume {id}"),
    ] {
        assert!(second.contains(flag), "{second}");
    }
    assert_eq!(shell(&mut w).threads[0].config, config);
    assert_eq!(users(&t), ["look at the picture"]);
    assert_eq!(looked::ids(&t), [picture]);
    assert_eq!(
        looked::read(&mut w, picture, false),
        Ok(Reply::Data(PNG.into()))
    );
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
fn hybrid_recovers_missing_reads_from_the_same_journal_without_guessing_between_versions() {
    use crate::pictures::looked;
    let script = r#"#!/bin/sh
set -eu
while [ "$1" != --session-id ]; do shift; done
dir="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | tr -c 'a-zA-Z0-9' '-')"
mkdir -p "$dir"
cat >> "$dir/$2.jsonl" <<END
{"type":"user","sessionId":"$2","cwd":"$PWD","message":{"content":"read the pictures"}}
{"type":"assistant","sessionId":"$2","cwd":"$PWD","message":{"id":"a","content":[{"type":"tool_use","id":"one","name":"Read","input":{"file_path":"logo.png"}},{"type":"tool_use","id":"two","name":"Read","input":{"file_path":"changed.png"}},{"type":"tool_use","id":"three","name":"Read","input":{"file_path":"changed.png"}}],"stop_reason":"tool_use"}}
{"type":"user","sessionId":"$2","cwd":"$PWD","message":{"content":[{"type":"tool_result","tool_use_id":"one","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]},{"type":"tool_result","tool_use_id":"two","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgo="}}]},{"type":"tool_result","tool_use_id":"three","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgoA"}}]}]}}
{"type":"assistant","sessionId":"$2","cwd":"$PWD","message":{"id":"b","content":[{"type":"text","text":"done"}],"stop_reason":"end_turn"}}
{"type":"system","sessionId":"$2","cwd":"$PWD","subtype":"turn_duration"}
END
"#;
    let (mut home, mut w) = setup(script, false);
    let mut original = w.open(T);
    w.fold(&mut original, |t| {
        t.live.interactive.is_none() && t.albums.len() == 3
    });
    assert_eq!(looked::ids(&original).len(), 3);
    home.stop(true);
    let db = rusqlite::Connection::open(home.path("state/state.db")).unwrap();
    let missing = r#"{"kept":{"Err":"The picture was not kept."}}"#;
    assert_eq!(
        db.execute(
            "UPDATE items SET parts=json_set(parts,'$[0].picture',json(?1)),
            album=json_set(album,'$.looks[0]',json(?1)) WHERE album IS NOT NULL",
            [missing]
        )
        .unwrap(),
        3
    );
    drop(db);
    let mut w = home.start();
    let mut recovered = w.open(T);
    w.fold(&mut recovered, |t| !looked::ids(t).is_empty());
    assert_eq!(looked::ids(&recovered), [looked::ids(&original)[0]]);
    assert_eq!(recovered.albums[0], original.albums[0]);
    assert_eq!(w.open(T), recovered);
    assert_eq!(users(&recovered), ["read the pictures"]);
    home.stop(true);
}
