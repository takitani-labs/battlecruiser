//! A message that comes while the agent does something by itself.

use super::*;

#[test]
fn a_message_joins_what_the_agent_does_when_nothing_would_end_it() {
    let mut talk = Talk::first("opencode");
    talk.runs_on("opencode", "a");
    talk.runs_on("opencode", "b");
    talk.completed();
    talk.update(call("c"));
    let events = talk.message(2);
    // It is at work because one of them is over.
    assert_eq!(rows(&events), [row(2, Status::Done, "Run | make b")]);
    let mut expected = vec![background(&["make a"])];
    expected.extend(read(2).split_off(1));
    assert_eq!(turns(events), expected);
    assert_eq!(talk.methods(), ["session/prompt"]);
    talk.update(done("c"));
    assert_eq!(turns(talk.update(chunk("m", "Yes."))), []);
    assert_eq!(turns(talk.completed()), [over(Outcome::Completed)]);
}

#[test]
fn a_message_waits_for_an_agent_that_says_when_it_is_done() {
    for agent in ["kimi", "grok"] {
        let mut talk = Talk::rested(agent);
        talk.update(chunk("m", "On it."));
        for n in 2..2000 {
            assert_eq!(talk.message(n), []);
        }
        assert_eq!(talk.written(), [Value::Null; 0]);
        let mut expected = vec![over(Outcome::Completed)];
        expected.extend(read(2));
        assert_eq!(turns(talk.rests(agent)), expected);
        let prompt = &talk.written()[0]["params"]["prompt"];
        assert_eq!(*prompt, json!([{"type":"text","text":"2"}]));
        expected.splice(1.., read(3));
        assert_eq!(talk.completed(), expected);
    }
}

/// Muse at work by itself on the call `c`, with a message that it answers after that.
fn queued() -> Talk {
    let mut talk = Talk::rested("muse");
    talk.update(call("c"));
    assert_eq!(talk.message(2), []);
    assert_eq!(talk.methods(), ["session/prompt"]);
    talk
}

#[test]
fn a_message_is_read_when_the_agent_is_done_with_what_it_does_by_itself() {
    let own = |talk: &mut Talk| {
        assert_eq!(turns(talk.update(chunk("m", "It is done."))), []);
        assert_eq!(turns(talk.rests("muse")), [over(Outcome::Completed)]);
    };
    let mut talk = queued();
    assert_eq!(talk.update(done("c")).len(), 1);
    assert_eq!(talk.rests("muse"), []);
    own(&mut talk);
    assert_eq!(turns(talk.update(chunk("n", "Yes?"))), read(2));
    assert_eq!(turns(talk.rests("muse")), []);
    assert_eq!(turns(talk.completed()), [over(Outcome::Completed)]);

    // A call right after its words is still its own. The one after another step is not.
    let mut talk = queued();
    talk.update(done("c"));
    for id in ["d", "e", "f"] {
        own(&mut talk);
        assert_eq!(turns(talk.update(call(id))), [started(true)]);
        talk.update(done(id));
        assert_eq!(talk.rests("muse"), []);
    }
    // So is one that it asks about first.
    let ask = permission(9.into(), &[("allow_once", "a".into())]);
    own(&mut talk);
    assert_eq!(talk.says(ask)[0], started(true));
    talk.told(Command::Answer {
        ask: "9".into(),
        answer: Answer::Allow,
    });
    talk.update(done("c"));
    talk.rests("muse");
    own(&mut talk);
    assert_eq!(talk.rests("muse"), []);
    assert_eq!(turns(talk.update(call("g"))), read(2));

    // It says nothing at all about the message.
    let mut expected = vec![over(Outcome::Completed)];
    expected.extend(read(2));
    expected.push(over(Outcome::Completed));
    assert_eq!(turns(queued().completed()), expected);
    let mut talk = queued();
    talk.update(done("c"));
    own(&mut talk);
    assert_eq!(talk.completed(), expected[1..]);
}

#[test]
fn a_command_that_is_over_brings_the_agent_to_work_before_the_message() {
    let begin = || {
        let mut talk = Talk::first("muse");
        talk.runs_on("muse", "a");
        talk
    };
    let mut talk = begin();
    talk.update(chunk("l", "It runs there."));
    talk.completed();
    talk.update(done("a"));
    assert_eq!(talk.message(2), []);
    // About the last turn.
    assert_eq!(talk.rests("muse"), []);
    assert_eq!(
        turns(talk.update(chunk("m", "It is over."))),
        [started(true)]
    );
    assert_eq!(turns(talk.rests("muse")), [over(Outcome::Completed)]);
    assert_eq!(turns(talk.update(chunk("n", "Yes?"))), read(2));
    talk.completed();
    assert_eq!(talk.message(3), read(3));

    // Over while it wrote the last words of a turn.
    let mut talk = begin();
    talk.update(chunk("m", "It runs"));
    talk.update(done("a"));
    talk.update(chunk("m", " there."));
    talk.rests("muse");
    talk.completed();
    assert_eq!(talk.message(2), []);

    // Over in the middle of a turn. The next step is about it then.
    let mut talk = begin();
    talk.update(call("b"));
    talk.update(done("a"));
    talk.update(done("b"));
    talk.rests("muse");
    talk.update(chunk("m", "Both are over."));
    talk.rests("muse");
    talk.completed();
    assert_eq!(talk.message(2), read(2));

    // The command still runs, so the agent rests.
    let mut talk = begin();
    talk.completed();
    assert_eq!(talk.message(2), read(2));
}

#[test]
fn a_message_that_the_agent_did_not_take_up_comes_back_after_a_stop() {
    let words = |talk: &mut Talk| {
        talk.update(done("c"));
        talk.update(chunk("m", "It is done."));
        talk.rests("muse");
    };
    let early = || {
        let mut talk = Talk::first("muse");
        talk.runs_on("muse", "a");
        talk.completed();
        talk.update(done("a"));
        talk.message(2);
        talk.written();
        talk
    };
    let mut next = queued();
    words(&mut next);
    let mut sent = queued();
    words(&mut sent);
    sent.rests("muse");
    for (at, mut talk, open) in [
        ("behind", queued(), true),
        ("next", next, false),
        ("sent", sent, false),
        ("early", early(), false),
    ] {
        for n in 3..1000 {
            assert_eq!(talk.message(n), [], "{at}");
        }
        let mut expected: Vec<_> = (2..1000).map(unread).collect();
        expected.extend(open.then(|| over(Outcome::Stopped)));
        assert_eq!(turns(talk.told(Command::Interrupt)), expected, "{at}");
        assert_eq!(talk.methods(), ["session/cancel"], "{at}");
        assert_eq!(talk.told(Command::Interrupt), [], "{at}");
        // The answer to the old one can come after the next was sent.
        let old = std::mem::take(&mut talk.id);
        assert_eq!(talk.message(1000), read(1000), "{at}");
        let answer = json!({"id":old,"result":{"stopReason":"cancelled"}});
        assert_eq!(talk.says(answer), [], "{at}");
        assert_eq!(turns(talk.update(chunk("o", "Yes?"))), [], "{at}");
        assert_eq!(turns(talk.completed()), [over(Outcome::Completed)], "{at}");
    }

    // One that it took up is stopped like any other.
    let mut talk = queued();
    words(&mut talk);
    talk.update(chunk("n", "Yes?"));
    assert_eq!(talk.told(Command::Interrupt), []);
    let events = talk.answer(json!({"stopReason":"cancelled"}));
    assert_eq!(turns(events), [over(Outcome::Stopped)]);
}

#[test]
fn a_message_that_a_busy_agent_refuses_is_sent_again() {
    let refused = || {
        let mut talk = Talk::first("kimi");
        talk.runs_on("kimi", "a");
        talk.completed();
        // It can be at work already, so nothing says yet that it reads this.
        assert_eq!(talk.message(2), []);
        assert_eq!(talk.message(3), []);
        assert_eq!(talk.methods(), ["session/prompt"]);
        talk
    };
    let mut talk = refused();
    assert_eq!(talk.refuse(busy()), [started(true)]);
    assert_eq!(turns(talk.update(chunk("m", "It is done."))), []);
    assert_eq!(talk.written(), [Value::Null; 0]);
    let events = talk.rests("kimi");
    assert_eq!(rows(&events), [row(1, Status::Done, "Run | make a")]);
    let mut expected = vec![background(&[]), over(Outcome::Completed)];
    expected.extend(read(2));
    assert_eq!(turns(events), expected);
    let prompt = &talk.written()[0]["params"]["prompt"];
    assert_eq!(*prompt, json!([{"type":"text","text":"2"}]));
    expected.splice(..3, [over(Outcome::Completed), started(false)]);
    *expected.last_mut().unwrap() = read(3).remove(1);
    assert_eq!(talk.completed(), expected);

    let mut talk = refused();
    talk.refuse(busy());
    let back = Command::TakeBack(RequestId::from_u128(2));
    assert_eq!(talk.told(back), [unread(2)]);
    assert_eq!(turns(talk.rests("kimi"))[2..], read(3));

    // A stop between the two, and one before the agent refused.
    let mut talk = refused();
    talk.refuse(busy());
    let events = turns(talk.told(Command::Interrupt));
    let stopped = [over(Outcome::Stopped), background(&[])];
    assert_eq!(events[..2], [unread(2), unread(3)]);
    assert_eq!(events[2..], stopped);
    assert_eq!(talk.methods(), ["session/close"]);
    let mut talk = refused();
    assert_eq!(talk.told(Command::Interrupt), [unread(3)]);
    assert_eq!(talk.methods(), ["session/cancel"]);
    let events = turns(talk.refuse(busy()));
    assert_eq!(events[..2], [started(true), unread(2)]);
    assert_eq!(events[2..], stopped);
    assert_eq!(talk.methods(), ["session/close"]);
}

#[test]
fn an_agent_can_be_busy_with_a_command_that_ended_in_the_last_turn() {
    let mut talk = Talk::first("kimi");
    talk.runs_on("kimi", "a");
    talk.update(done("a"));
    talk.message(2);
    // The next turn of the person comes first, and the agent refuses it.
    assert_eq!(talk.completed(), [over(Outcome::Completed)]);
    assert_eq!(talk.refuse(busy()), [started(true)]);
    let events = turns(talk.told(Command::Interrupt));
    assert_eq!(events, [unread(2), over(Outcome::Stopped)]);
}

#[test]
fn a_message_that_can_be_refused_is_read_when_the_agent_goes_on() {
    let begin = || {
        let mut talk = Talk::first("kimi");
        talk.runs_on("kimi", "a");
        talk.completed();
        assert_eq!(talk.message(2), []);
        talk
    };
    let mut talk = begin();
    assert_eq!(turns(talk.update(chunk("m", "Yes?"))), read(2));
    assert_eq!(turns(talk.completed()), [over(Outcome::Completed)]);
    let mut expected = read(2);
    expected.push(over(Outcome::Completed));
    assert_eq!(begin().completed(), expected);
    expected.pop();
    expected.push(ended(agent("disk full")));
    let error = json!({"code":-32603,"message":"disk full"});
    assert_eq!(begin().refuse(error), expected);
}
