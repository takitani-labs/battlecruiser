use super::asks::{asked, outcome, permission};
use crate::*;

#[test]
fn an_interrupt_cancels_the_turn_and_gives_back_all_that_waits() {
    let mut talk = Talk::turn("gemini");
    for n in 2..5000 {
        assert_eq!(talk.message(n), []);
    }
    talk.says(permission(json!(7), &[("allow_once", "a".into())]));
    assert_eq!(talk.written(), [Value::Null; 0]);
    let mut expected: Vec<_> = (2..5000).map(unread).collect();
    expected.push(Event::AskWithdrawn("7".into()));
    assert_eq!(talk.told(Command::Interrupt), expected);
    let cancel = json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"s"}});
    assert_eq!(talk.written(), [cancel, outcome(json!(7), None)]);

    assert_eq!(talk.told(Command::Interrupt), []);
    assert_eq!(
        talk.says(permission(json!(8), &[("allow_once", "a".into())])),
        []
    );
    assert_eq!(talk.written(), [outcome(json!(8), None)]);
    // A message after the interrupt is for the next turn.
    assert_eq!(talk.message(5000), []);
    let mut expected = vec![Event::TurnEnded(Outcome::Stopped)];
    expected.extend(read(5000));
    let events = talk.refuse(json!({"code":-32603,"message":"Aborted"}));
    assert_eq!(
        rows(&events),
        [row(1, Status::Stopped, "Run | rm notes.txt")]
    );
    assert_eq!(events[1..], expected);
    assert_eq!(talk.written().len(), 1);
    assert_eq!(
        talk.answer(json!({"stopReason":"end_turn"})),
        [Event::TurnEnded(Outcome::Completed)]
    );
    assert_eq!(talk.told(Command::Interrupt), []);
    assert_eq!(talk.written(), [Value::Null; 0]);
}

#[test]
fn an_interrupt_before_the_prompt_was_sent_gives_the_message_back() {
    let mut talk = Talk::new(json!({"agent":"kimi"}));
    assert_eq!(talk.message(1), []);
    assert_eq!(talk.told(Command::Interrupt), [unread(1)]);
    talk.hello(json!({}));
    assert_eq!(talk.message(2), []);
    assert_eq!(talk.told(Command::Interrupt), [unread(2)]);
    assert_eq!(talk.answer(json!({"sessionId":"s"})).len(), 1);
    assert_eq!(talk.message(3), []);
    assert_eq!(talk.told(Command::Interrupt), [unread(3)]);
    assert_eq!(talk.message(4), []);
    assert_eq!(talk.answer(json!({})), read(4));
    let methods: Vec<_> = talk.written().iter().map(|l| l["method"].clone()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_mode",
            "session/prompt"
        ]
    );
}

#[test]
fn a_waiting_message_can_be_taken_back_and_one_that_was_read_cannot() {
    let mut talk = Talk::turn("gemini");
    for n in 2..5 {
        talk.message(n);
    }
    let mut take_back = |n| talk.told(Command::TakeBack(RequestId::from_u128(n)));
    assert_eq!(take_back(3), [unread(3)]);
    assert_eq!(take_back(3), []);
    assert_eq!(take_back(1), []);
    for n in [2, 4] {
        let events = talk.answer(json!({"stopReason":"end_turn"}));
        assert_eq!(events[1..], read(n));
        let prompt = &talk.written()[0]["params"]["prompt"];
        assert_eq!(*prompt, json!([{"type":"text","text":n.to_string()}]));
    }
    assert_eq!(
        talk.answer(json!({"stopReason":"end_turn"})),
        [Event::TurnEnded(Outcome::Completed)]
    );
}

#[test]
fn a_stop_ends_with_its_turn() {
    let mut talk = Talk::turn("gemini");
    for n in 1..4 {
        let call = json!({
            "sessionUpdate":"tool_call","toolCallId":"c","title":"ls","kind":"execute","status":"completed"
        });
        assert_eq!(rows(&talk.update(call)), [row(n, Status::Done, "Run | ls")]);
        talk.written();
        talk.told(Command::Interrupt);
        assert_eq!(talk.written()[0]["method"], "session/cancel");
        assert_eq!(
            talk.answer(json!({"stopReason":"cancelled"})),
            [Event::TurnEnded(Outcome::Stopped)]
        );
        let ask = json!(n);
        let options = [("allow_once", "a".into())];
        assert_eq!(
            talk.says(permission(ask.clone(), &options)),
            [asked(&ask.to_string(), "Run a command", "rm notes.txt", "")]
        );
        talk.told(Command::Answer {
            ask: ask.to_string(),
            answer: Answer::Allow,
        });
        assert_eq!(talk.written(), [outcome(ask, Some("a"))]);
        assert_eq!(talk.message(n.into()), read(n.into()));
    }
}

#[test]
fn a_stopped_command_did_not_fail_and_an_edit_that_was_made_stays_made() {
    for (kind, status, shown) in [
        ("execute", "completed", Status::Stopped),
        ("execute", "failed", Status::Stopped),
        ("edit", "completed", Status::Done),
        ("edit", "failed", Status::Stopped),
    ] {
        let mut talk = Talk::turn("gemini");
        talk.update(json!({
            "sessionUpdate":"tool_call","toolCallId":"c","title":"x","kind":kind
        }));
        talk.told(Command::Interrupt);
        let events = talk.update(json!({
            "sessionUpdate":"tool_call_update","toolCallId":"c","status":status,
            "rawOutput":{"exit_code":130}
        }));
        let rows = rows(&events);
        assert_eq!((rows[0].0, rows[0].1), (1, shown), "{kind} {status}");
        assert!(!rows[0].2.contains("exit"), "{rows:?}");
    }
}
