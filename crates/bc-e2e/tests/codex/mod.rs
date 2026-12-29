mod past;
mod subagents;

use super::support::*;
use bc_proto::*;
use serde_json::{Value, json};
use std::fs;

const CODEX: &str = env!("CARGO_BIN_EXE_fake-codex");
const PERSONAL: &str = ".codex-profiles/a-personal";
const CLIENT: &str = ".codex-profiles/client";
/// The conversation that the recordings of "resume" go on with.
const SESSION: &str = "01a2ab2f-25a0-7c23-b49f-b708325ccf82";

fn start(fixture: &str) -> (Home, Window) {
    let (home, mut w) = launch(fixture);
    w.start(&home);
    (home, w)
}

fn launch(fixture: &str) -> (Home, Window) {
    let mut home = Home::new("");
    for account in [PERSONAL, CLIENT] {
        fs::create_dir_all(home.path(account)).unwrap();
        home.write(&format!("{account}/auth.json"), "{}");
        home.write(&format!("{account}/fixture"), fixture);
    }
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CODEX", CODEX);
    let w = home.spawn(cmd);
    (home, w)
}

fn outcome(t: &Transcript) -> &Outcome {
    &t.page.turns.last().unwrap().end.as_ref().unwrap().outcome
}

fn said(t: &Transcript) -> Vec<&str> {
    let items = t.page.items.iter();
    items
        .filter_map(|i| match &i.content {
            Content::User(prompt) => Some(prompt.text.as_str()),
            Content::Text(text) => Some(text),
            _ => None,
        })
        .collect()
}

/// What Codex was told by this method, for all its processes with this account.
fn told(home: &Home, account: &str, method: &str) -> Vec<Value> {
    let all = home.read(&format!("{account}/told.ndjson"));
    let lines = all.lines().map(|l| serde_json::from_str(l).unwrap());
    lines
        .filter(|l: &Value| l["method"] == method)
        .map(|mut l| l["params"].take())
        .collect()
}

/// The process has ended and the thread is at rest.
fn process_ended(home: &Home, count: usize) {
    until(WAIT, || {
        let log = home.read("log");
        (log.matches("Agent on thread 1 exited").count() == count).then_some(())
    });
}

#[test]
fn a_conversation_goes_on_in_a_new_process_and_with_another_account() {
    let (mut home, mut w) = start("resume_before");
    let first = w.ended();
    assert_eq!(said(&first), ["m1", "One."]);
    let launch: Value =
        serde_json::from_str(&home.read(&format!("{PERSONAL}/launch.json"))).unwrap();
    let project = home.path("project");
    let args = ["app-server", "-c", "analytics.enabled=false"];
    assert_eq!(launch, json!({"cwd":project,"args":args}));
    process_ended(&home, 1);

    home.write(&format!("{PERSONAL}/fixture"), "resume");
    let mut chosen = config(1);
    (chosen.model, chosen.effort) = (Some("gpt-6.2-sol".into()), Some("high".into()));
    w.call(Call::Configure {
        thread: T,
        config: chosen,
    });
    w.call(send(2, 1));
    assert_eq!(said(&w.ended()), ["m1", "One.", "m2", "I remember."]);
    let resumed = told(&home, PERSONAL, "thread/resume").remove(0);
    assert_eq!(resumed["threadId"], SESSION);
    assert_eq!(resumed["model"], "gpt-6.2-sol");
    assert_eq!(resumed["config"]["model_reasoning_effort"], "high");
    assert_eq!(resumed["path"], Value::Null);
    process_ended(&home, 2);

    home.write(&format!("{CLIENT}/fixture"), "other_account");
    w.call(Call::Configure {
        thread: T,
        config: config(2),
    });
    w.call(send(3, 2));
    let t = w.ended();
    assert_eq!(
        said(&t),
        ["m1", "One.", "m2", "I remember.", "m3", "Here too."]
    );
    assert_eq!(outcome(&t), &Outcome::Completed);
    let accounts = t.page.turns.iter().map(|t| t.account);
    let expected = [1, 1, 2].map(|id| Some(AccountId(id)));
    assert_eq!(accounts.collect::<Vec<_>>(), expected);
    let resumed = told(&home, CLIENT, "thread/resume").remove(0);
    assert_eq!(resumed["threadId"], SESSION);
    let path = resumed["path"].as_str().unwrap();
    assert!(path.starts_with(home.path(PERSONAL).to_str().unwrap()));
    process_ended(&home, 3);

    // The file is gone, and with it the conversation.
    fs::remove_file(path).unwrap();
    home.write(&format!("{CLIENT}/fixture"), "unknown_session");
    w.call(send(4, 2));
    let t = w.ended();
    assert_eq!(outcome(&t), &Outcome::Failed(Failure::SessionLost));
    assert_eq!(t.live.pending[0].state, PendingState::NotSent);
    home.stop(true);
}

/// The service that refused this was scripted, after what other clients report. Nobody has seen it from the real one.
#[test]
fn never_seen_for_real_a_conversation_refused_elsewhere_goes_on_where_it_was() {
    let (mut home, mut w) = start("resume_before");
    w.ended();
    process_ended(&home, 1);
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    assert!(shell.accounts.iter().all(|account| account.shares));
    for (count, account, home_of, fixture, end, kept) in [
        (
            2,
            2,
            CLIENT,
            "other_account_refused",
            Outcome::Failed(Failure::NoSession),
            &["m2"][..],
        ),
        (
            3,
            1,
            PERSONAL,
            "account_back",
            Outcome::Completed,
            &["m2", "m3", "Back again."],
        ),
    ] {
        home.write(&format!("{home_of}/fixture"), fixture);
        w.call(Call::Configure {
            thread: T,
            config: config(account),
        });
        w.call(send(count, account));
        let t = w.ended();
        assert_eq!(outcome(&t), &end);
        // The first account keeps the conversation. Codex had the message by then, so it stays in the thread.
        assert_eq!(t.live.sessions, [AccountId(1)]);
        assert_eq!(said(&t)[2..], *kept);
        process_ended(&home, usize::try_from(count).unwrap());
    }
    let resumed = told(&home, PERSONAL, "thread/resume").remove(0);
    assert_eq!(resumed["threadId"], SESSION);
    home.stop(true);
}

#[test]
fn the_account_offers_the_models_of_codex() {
    let (mut home, mut w) = start("answer");
    w.ended();
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let account = &shell.accounts[0];
    assert_eq!((&*account.engine, &*account.name), ("codex", "a-personal"));
    assert_eq!(account.models[0].name, "GPT-6.3-Astra");
    assert!(shell.accounts[1].models.is_empty());

    let kept = r#"{"models":[{"slug":"kept","visibility":"list"}]}"#;
    home.write(&format!("{CLIENT}/models_cache.json"), kept);
    w.request(Call::LookForAccounts);
    let account = loop {
        if let ServerMsg::Account(account) = w.message() {
            break account;
        }
    };
    let models: Vec<_> = account.models.iter().map(|m| &*m.id).collect();
    assert_eq!((&*account.name, models), ("client", vec!["kept"]));
    home.stop(true);
}

#[test]
fn a_question_stays_open_after_the_turn_and_its_answer_begins_the_next() {
    let (mut home, mut w) = start("question");
    let t = w.ended();
    assert_eq!(said(&t), ["m1", "I go on with tabs."]);
    let ask = t.live.asks[0].id;
    let answer = Answer::Choices(vec![vec!["Spaces".into()], vec!["demo".into()]]);
    let answer = Call::Answer {
        thread: T,
        ask,
        answer,
    };
    assert_eq!(w.call(answer), Reply::Done);
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        t.page.turns.len() == 2 && t.page.turns[1].end.is_some()
    });
    assert_eq!(said(&t), ["m1", "I go on with tabs.", "Spaces then."]);
    assert!(t.live.asks.is_empty() && !t.page.turns[1].by_agent);
    let sent = told(&home, PERSONAL, "turn/start").remove(1);
    assert_eq!(
        sent["input"][0]["text"],
        "Tabs or spaces?\nSpaces\n\nWhat name?\ndemo"
    );
    home.stop(true);
}

fn stop() -> Call {
    Call::Stop {
        thread: T,
        force: false,
    }
}

#[test]
fn a_stop_ends_the_command_too_and_the_conversation_goes_on() {
    let (mut home, mut w) = start("stop_command");
    let mut t = w.open(T);
    w.fold(&mut t, |t| {
        let last = t.page.items.last();
        last.is_some_and(|i| matches!(i.content, Content::Tool(_)))
    });
    w.call(stop());
    let t = w.ended();
    assert_eq!(outcome(&t), &Outcome::Stopped);
    assert_eq!(t.page.items.last().unwrap().status, Status::Stopped);
    let method = "thread/backgroundTerminals/terminate";
    until(WAIT, || {
        let ended = told(&home, PERSONAL, method);
        (ended.len() == 1).then_some(())
    });
    w.call(send(2, 1));
    assert_eq!(said(&w.ended()), ["m1", "m2", "Stopped, I see."]);
    home.stop(true);
}

#[test]
fn a_stop_gives_back_the_message_that_codex_had_not_read() {
    let (mut home, mut w) = start("stop_text");
    let writing = |t: &Transcript| {
        let last = t.page.items.last();
        last.is_some_and(|i| i.status == Status::Running && matches!(i.content, Content::Text(_)))
    };
    let mut t = w.open(T);
    w.fold(&mut t, writing);
    w.call(stop());
    w.ended();
    w.call(send(2, 1));
    w.ended();
    w.call(send(3, 1));
    let mut t = w.open(T);
    w.fold(&mut t, writing);
    w.call(send(4, 1));
    w.call(stop());
    let t = w.ended();
    assert_eq!(outcome(&t), &Outcome::Stopped);
    assert_eq!(
        said(&t),
        [
            "m1",
            "Long text th",
            "m2",
            "Here I am.",
            "m3",
            "More text to"
        ]
    );
    let [pending] = t.live.pending.as_slice() else {
        panic!("{:?}", t.live.pending)
    };
    assert_eq!(pending.request, RequestId::from_u128(4));
    assert_eq!(pending.state, PendingState::NotSent);
    home.stop(true);
}

#[test]
fn a_codex_that_dies_leaves_plain_words() {
    let (mut home, mut w) = start("killed");
    let t = w.ended();
    let Outcome::Failed(Failure::Exited { signal, error, .. }) = outcome(&t) else {
        panic!("{:?}", outcome(&t))
    };
    assert_eq!(*signal, Some(9));
    assert!(error.contains("ERROR codex_core") && !error.contains('\u{1b}'));
    home.stop(true);
}

#[test]
fn commands_list_skills_in_the_project_without_starting_a_turn() {
    let (mut home, mut w) = launch("../told/skills");
    let place = Place::NewIn(w.project(&home));
    let Reply::Commands(commands) = w.call(Call::Commands {
        account: AccountId(1),
        place,
    }) else {
        panic!()
    };
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "$lint");
    let requests = told(&home, PERSONAL, "skills/list");
    assert_eq!(requests[0]["cwds"], json!([home.path("project")]));
    assert!(told(&home, PERSONAL, "turn/start").is_empty());
    home.stop(true);
}
