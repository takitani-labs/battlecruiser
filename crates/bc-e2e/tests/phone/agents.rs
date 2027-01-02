//! A phone and the agents of the vendors, as they were recorded.

use super::*;

const CODEX: &str = env!("CARGO_BIN_EXE_fake-codex");
const CLAUDE: &str = env!("CARGO_BIN_EXE_fake-claude");

/// Two threads, each with an account and a recording of its own. The first one is `T`.
fn start(engine: &str, fixtures: [&str; 2]) -> (Home, Window, Site, ThreadId) {
    let mut home = home("");
    for (n, fixture) in (1..).zip(fixtures) {
        let account = format!(".{engine}-profiles/client-{n}");
        fs::create_dir_all(home.path(&account)).unwrap();
        for file in ["auth.json", "settings.json"] {
            home.write(&format!("{account}/{file}"), "{}");
        }
        home.write(&format!("{account}/fixture"), fixture);
    }
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CODEX", CODEX);
    cmd.env("BATTLECRUISER_CLAUDE", CLAUDE);
    let mut window = home.spawn(cmd);
    let project = window.project(&home);
    let [first, second] = [1, 2].map(|n| {
        let begin = Call::Start {
            request: RequestId::from_u128(n),
            project,
            config: config(n as i64),
            was: Prompt::default(),
            prompt: "m1".into(),
            worktree: false,
            approach: None,
        };
        let Reply::Thread(thread) = window.call(begin) else {
            panic!()
        };
        thread
    });
    assert_eq!(first, T);
    let site = Site::open(&mut window);
    (home, window, site, second)
}

fn said(t: &Transcript) -> Vec<&str> {
    let items = t.page.items.iter();
    let words = items.filter_map(|i| match &i.content {
        Content::User(prompt) => Some(prompt.text.as_str()),
        Content::Text(text) => Some(text),
        _ => None,
    });
    words.collect()
}

fn ended(t: &Transcript) -> bool {
    t.page.turns.last().is_some_and(|turn| turn.end.is_some())
}

fn stopped(t: &Transcript) -> bool {
    let end = t.page.turns.last().and_then(|turn| turn.end.as_ref());
    end.is_some_and(|end| end.outcome == Outcome::Stopped)
}

fn calls(t: &Transcript) -> bool {
    let last = t.page.items.last();
    last.is_some_and(|i| i.status == Status::Running && matches!(i.content, Content::Tool(_)))
}

fn stop(thread: ThreadId) -> Call {
    Call::Stop {
        thread,
        force: false,
    }
}

/// The window forgets the only phone, which is cut off and does not come back.
fn forget(site: &Site, window: &mut Window, pass: &Pass, mut phone: Phone) {
    let paired = phones(window, |now| now.paired[0].here).paired;
    let call = ask(PhoneCall::Forget {
        phone: paired[0].id,
    });
    assert_eq!(window.call(call), Reply::Done);
    phone.is_closed();
    let head = [("Origin", &*site.origin()), ("Cookie", &*pass.cookie)];
    assert_eq!(site.try_talk(&head).err(), Some(Some(401)));
}

#[test]
fn a_phone_answers_codex_and_stops_it_and_writes_to_it() {
    let (mut home, mut window, site, second) = start("codex", ["question", "stop_command"]);
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    let Reply::Shell(shell) = phone.call(Call::Watch) else {
        panic!()
    };
    let accounts = shell.accounts.iter().map(|a| (&*a.agent, &*a.name));
    let named = [("Codex", "client-1"), ("Codex", "client-2")];
    assert_eq!(accounts.collect::<Vec<_>>(), named);
    assert_eq!(shell.threads.len(), 2);

    let mut seen = phone.open(T);
    phone.fold(&mut seen, |t| ended(t) && !t.live.asks.is_empty());
    let answer = Answer::Choices(vec![vec!["Spaces".into()], vec!["demo".into()]]);
    let answer = Call::Answer {
        thread: T,
        ask: seen.live.asks[0].id,
        answer,
    };
    assert_eq!(phone.call(answer), Reply::Done);
    let mut seen = phone.open(T);
    phone.fold(&mut seen, |t| t.page.turns.len() == 2 && ended(t));
    assert_eq!(said(&seen), ["m1", "I go on with tabs.", "Spaces then."]);
    assert_eq!(phone.call(Call::Close { thread: T }), Reply::Done);

    let mut seen = phone.open(second);
    phone.fold(&mut seen, calls);
    assert_eq!(phone.call(stop(second)), Reply::Done);
    let mut seen = phone.open(second);
    phone.fold(&mut seen, stopped);
    // The recording has the end of the command before the next message.
    until(WAIT, || {
        let told = home.read(".codex-profiles/client-2/told.ndjson");
        told.contains("backgroundTerminals/terminate").then_some(())
    });
    let send = Call::Send {
        by: None,
        request: RequestId::from_u128(99),
        thread: second,
        account: AccountId(2),
        was: Prompt::default(),
        prompt: "from the phone".into(),
    };
    assert_eq!(phone.call(send), Reply::Done);
    let mut seen = phone.open(second);
    phone.fold(&mut seen, |t| t.page.turns.len() == 2 && ended(t));
    assert_eq!(said(&seen), ["m1", "from the phone", "Stopped, I see."]);
    assert_eq!(seen, window.open(second));

    forget(&site, &mut window, &pass, phone);
    home.stop(true);
}

#[test]
fn a_phone_answers_claude_and_stops_a_subagent_that_it_cannot_look_into() {
    let (mut home, mut window, site, second) =
        start("claude", ["subagent_interrupted", "question"]);
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    let mut there = window.open(T);
    window.fold(&mut there, calls);
    // The list is a message of its own. It comes after what it is about, and the title comes in pieces.
    let agent = until(WAIT, || {
        window.open(T).subagents.pop().filter(|a| a.title == "A")
    });
    let mut seen = phone.open(T);
    phone.fold(&mut seen, calls);
    let row = seen.page.items.last().unwrap();
    let Content::Tool(tool) = &row.content else {
        panic!()
    };
    let label = format!("Agent: {}", agent.title);
    assert_eq!((row.id, &tool.label), (agent.id, &label));
    assert!(seen.subagents.is_empty());
    let inside = Call::Open {
        thread: agent.thread(),
    };
    assert!(!window.open(agent.thread()).page.items.is_empty());
    let refused = phone.result(inside).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);

    assert_eq!(phone.call(stop(T)), Reply::Done);
    let mut seen = phone.open(T);
    phone.fold(&mut seen, stopped);
    let row = seen.page.items.iter().find(|item| item.id == agent.id);
    assert_eq!(row.unwrap().status, Status::Stopped);
    until(WAIT, || {
        let all = window.open(T).subagents;
        (all[0].status == Status::Stopped).then_some(())
    });
    assert_eq!(phone.call(Call::Close { thread: T }), Reply::Done);

    let mut seen = phone.open(second);
    phone.fold(&mut seen, |t| !t.live.asks.is_empty());
    let answer = Call::Answer {
        thread: second,
        ask: seen.live.asks[0].id,
        answer: Answer::Choices(vec![vec!["Spaces".into()]]),
    };
    assert_eq!(phone.call(answer), Reply::Done);
    let mut seen = phone.open(second);
    phone.fold(&mut seen, ended);
    assert_eq!(text(&seen), "Spaces");

    forget(&site, &mut window, &pass, phone);
    home.stop(true);
}
