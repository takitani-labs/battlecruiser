use super::*;
use Status::{Done, Stopped};

/// Title, state and line of a subagent, and the first line of everything inside.
type Seen = (String, Status, String, Vec<String>);

/// One that was asked `prompt` and said `line`, if anything.
fn entry(title: &str, prompt: &str, status: Status, line: &str) -> Seen {
    let mut inside = vec![format!("asked: {prompt}"), line.into()];
    inside.retain(|line| !line.is_empty());
    (title.into(), status, line.into(), inside)
}

/// The only subagent of a thread with each account.
fn seen(scene: &str, turns: usize, accounts: &[i64]) -> Vec<Seen> {
    let mut home = home(scene);
    let mut w = launch(&mut home);
    let project = w.project(&home);
    let mut seen = Vec::new();
    for account in accounts {
        let start = Call::Start {
            request: RequestId::new_v4(),
            project,
            config: config(*account),
            was: Prompt::default(),
            prompt: "m1".into(),
            worktree: false,
            approach: None,
        };
        let Reply::Thread(thread) = w.call(start) else {
            panic!()
        };
        let mut t = ended(&mut w, thread, turns);
        w.fold(
            &mut t,
            |t| matches!(&t.subagents[..], [only] if only.status != Status::Running),
        );
        // The line of one can come after the end of its turn.
        let entry = w.open(thread).subagents.remove(0);
        // None of these agents says what a subagent does.
        assert_eq!(entry.calls, 0);
        let inside = w.open(entry.thread()).page.items.into_iter();
        let inside = inside.map(|item| match item.content {
            Content::User(prompt) => format!("asked: {}", prompt.text),
            Content::Text(text) => text.lines().next().unwrap().into(),
            other => panic!("{other:?}"),
        });
        seen.push((entry.title, entry.status, entry.line, inside.collect()));
    }
    home.stop(true);
    seen
}

#[test]
fn an_agent_of_kimi_grok_antigravity_or_opencode_is_a_subagent() {
    let entry = |status, line| entry("Count the lines", "SCENE RUN please", status, line);
    let all = [
        entry(Done, "agent_id: agent-0"),
        entry(Done, "It has 3 lines."),
        // Antigravity keeps the answer to itself.
        entry(Done, ""),
        // It ran on when the program ended.
        entry(Stopped, ""),
    ];
    assert_eq!(seen("subagent", 1, &[1, 2, 3, 5]), all);
}

#[test]
fn a_subagent_that_runs_on_after_the_turn_shows_what_it_reported_or_nothing() {
    let entry = |line| entry("Nap", "SCENE NAP please", Done, line);
    // Only Grok says it.
    let all = [entry(""), entry("I napped."), entry("")];
    assert_eq!(seen("wokensub", 2, &[1, 2, 5]), all);
}
