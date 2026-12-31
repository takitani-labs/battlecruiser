use super::*;
use crate::core::interactive::News;

fn interact(place: Place) -> Call {
    Call::Interact {
        place,
        config: config(A),
        worktree: false,
    }
}

fn claude() -> Core {
    let c = empty();
    c.db.execute(
        "UPDATE accounts SET engine='claude',data=json_set(data,'$.engine','claude') WHERE id=1",
        [],
    )
    .unwrap();
    c
}

#[test]
fn a_handoff_excludes_all_senders_even_while_native_is_retiring() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let id = req(123).to_string();
    c.ev(Event::Session(id.clone()));
    let handoff = interact(Place::Thread(T));
    assert_eq!(c.err(handoff.clone()), ErrorCode::Busy);
    c.ev(end());
    let out = c.call_as(1, handoff.clone());
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Control(T, Control::Retire { interrupt: false })))
    );
    assert!(!out.iter().any(|o| matches!(o, Out::Interact(..))));
    let instance = c.active[&T].live.interactive.unwrap().instance;
    assert_eq!(c.err(send(2, A)), ErrorCode::Busy);
    c.clients.entry(2).or_default().phone = Some(PhoneId(2));
    for (call, code) in [
        (send(3, A), ErrorCode::Busy),
        (handoff.clone(), ErrorCode::Denied),
        (
            Call::ClaudeTerminal {
                instance,
                call: bc_proto::terminal::Call::Next,
            },
            ErrorCode::Denied,
        ),
    ] {
        assert_eq!(
            reply(c.apply(Input::Call(Token(2, 9), call)), 9)
                .unwrap_err()
                .code,
            code
        );
    }
    let out = c.apply(Input::Exit(T, crashed()));
    assert!(out.iter().any(|o| matches!(o, Out::Interact(T, key, start) if *key==instance && start.resume.as_ref()==Some(&id))));
    c.apply(Input::Interactive(T, instance, News::Ready));
    for call in [
        handoff,
        configure(B),
        stop(true),
        send(4, A),
        Call::RemoveWorktree { thread: T },
        Call::Answer {
            thread: T,
            ask: AskId(1),
            answer: Answer::Allow,
        },
    ] {
        assert_eq!(c.err(call), ErrorCode::Busy);
    }
    for stop in [false, true] {
        assert_eq!(c.err(close(stop)), ErrorCode::Denied);
        assert_eq!(
            c.err(Call::Switch {
                feature: Feature::Terminal,
                on: false,
                stop
            }),
            ErrorCode::Denied
        );
    }
    c.apply(Input::Interactive(T, req(777), News::Ended(None)));
    assert!(c.active[&T].live.interactive.is_some());
    c.apply(Input::Interactive(
        T,
        instance,
        News::Records(vec![asked("question")]),
    ));
    assert!(c.active[&T].live.asks.is_empty());
    c.apply(Input::Interactive(T, instance, News::Ended(None)));
    let out = c.call_as(10, send(5, A));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Start(T, start) if start.resume.as_ref()==Some(&id)))
    );
    assert_eq!(
        out.iter()
            .filter(|o| matches!(o, Out::Control(T, Control::Message { .. })))
            .count(),
        1
    );
}

#[test]
fn a_new_terminal_needs_a_chosen_claude_account_and_no_native_prompt() {
    let call = interact(Place::NewIn(P));
    assert_eq!(empty().err(call.clone()), ErrorCode::Busy);
    let mut c = claude();
    let off = Call::Switch {
        feature: Feature::Terminal,
        on: false,
        stop: false,
    };
    c.ok(off);
    assert_eq!(c.err(call.clone()), ErrorCode::Denied);
    let mut c = claude();
    let out = c.call_as(1, call);
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Start(..) | Out::Control(..) | Out::Brief(..)))
    );
    let owner = c.active[&T].live.interactive.unwrap();
    assert!(c.active[&T].live.pending.is_empty());
    c.apply(Input::Interactive(
        T,
        owner.instance,
        News::Ended(Some("Missing executable".into())),
    ));
    let t = c.snapshot(T).unwrap();
    assert!(t.live.interactive.is_none());
    assert!(t.page.turns.is_empty());
    assert!(matches!(
        &t.page.items[0].content,
        Content::Notice(Notice::Said { warning: true, .. })
    ));
    assert_eq!(c.ok(send(2, A)), Reply::Done);
}

#[test]
fn a_placeholder_takes_the_first_prompt_unless_manually_named() {
    for manual in [false, true] {
        let mut c = claude();
        c.ok(interact(Place::NewIn(P)));
        let owner = c.active[&T].live.interactive.unwrap();
        if manual {
            c.ok(Call::Rename {
                thread: T,
                title: "Claude Code".into(),
            });
        }
        for (n, prompt) in [(1, "First message"), (2, "Second message")] {
            let item = Event::Item {
                key: Key(n),
                parent: None,
                status: Status::Done,
                content: Content::User(prompt.into()),
                parts: None,
            };
            let out = c.apply(Input::Interactive(
                T,
                owner.instance,
                News::Records(vec![begin(), item, end()]),
            ));
            assert!(!out.iter().any(|o| matches!(o, Out::Brief(..))));
            assert_eq!(
                c.active[&T].row.title,
                if manual {
                    "Claude Code"
                } else {
                    "First message"
                }
            );
        }
    }
}

#[test]
fn a_detached_terminal_blocks_sends_to_the_session_it_now_owns() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let session = req(88).to_string();
    c.ev(Event::Session(session.clone()));
    c.ev(end());
    let Reply::Thread(other) = c.ok(interact(Place::NewIn(P))) else {
        panic!()
    };
    let instance = c.active[&other].live.interactive.unwrap().instance;
    let claim = |home: &str| {
        News::Switched(Some(interactive::Claim {
            session: session.clone(),
            homes: vec![home.into()],
        }))
    };
    c.apply(Input::Interactive(other, instance, claim("/one")));
    c.apply(Input::Interactive(other, instance, News::Detached));
    assert_eq!(c.err(send(2, A)), ErrorCode::Busy);
    assert!(c.current().live.pending.is_empty());
    c.exit();
    assert_eq!(c.err(interact(Place::Thread(T))), ErrorCode::Busy);
    assert_eq!(c.err(send(2, A)), ErrorCode::Busy);
    c.apply(Input::Interactive(other, instance, claim("/unrelated")));
    assert!(!c.claimed(T).unwrap());
    c.apply(Input::Interactive(other, instance, claim("/one")));
    c.apply(Input::Interactive(other, instance, News::Switched(None)));
    assert!(!c.claimed(T).unwrap());
    c.apply(Input::Interactive(other, instance, claim("/one")));
    c.apply(Input::Interactive(other, instance, News::Ended(None)));
    assert_eq!(c.ok(send(2, A)), Reply::Done);
}

#[test]
fn the_delegated_card_finishes_while_the_terminal_stays_open() {
    let mut c = claude();
    c.ok(start());
    let Reply::Thread(child) = c.ok(Call::StartFor {
        request: req(2),
        by: T,
        config: config(A),
        prompt: "check".into(),
    }) else {
        panic!()
    };
    for event in [
        begin(),
        Event::Read(req(2)),
        Event::Session(req(12).to_string()),
        end(),
    ] {
        c.apply(Input::Agent(child, event));
    }
    c.ok(interact(Place::Thread(child)));
    c.apply(Input::Exit(child, crashed()));
    let instance = c.active[&child].live.interactive.unwrap().instance;
    let card = |c: &Core| db::delegated_item(&c.db, T, child).unwrap().unwrap().status;
    c.apply(Input::Interactive(
        child,
        instance,
        News::Records(vec![begin()]),
    ));
    assert_eq!(card(&c), Status::Running);
    c.apply(Input::Interactive(
        child,
        instance,
        News::Records(vec![end()]),
    ));
    assert_eq!(card(&c), Status::Done);
    c.apply(Input::Interactive(child, instance, News::Ended(None)));
    assert_eq!(card(&c), Status::Done);
}
