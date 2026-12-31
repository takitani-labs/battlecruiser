use super::*;
use crate::core::interactive::News;

fn resume(go_on: bool) -> Call {
    Call::Resume { thread: T, go_on }
}

/// Client 1 has a window from here on.
fn after(c: Core) -> (Core, BTreeSet<ThreadId>) {
    let mut c = Core::new(c.db, "again".into(), c.now).unwrap();
    c.apply(Input::Hello(1, PROTO));
    let asked = asked(&mut c, 1);
    (c, asked)
}

fn asked(c: &mut Core, client: Client) -> BTreeSet<ThreadId> {
    match reply(c.apply(Input::Call(Token(client, 1), Call::Watch)), 1) {
        Ok(Reply::Shell(shell)) => shell.interrupted,
        other => panic!("{other:?}"),
    }
}

/// The agent reads the first message and works, with another one on its way.
fn working() -> Core {
    let mut c = started();
    c.ev(Event::Session("session".into()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ok(send(2, A));
    c
}

fn stopped() -> Core {
    let mut c = working();
    c.apply(Input::Stop(None, false));
    c.exit();
    assert!(c.finished());
    c
}

fn told(out: &[Out]) -> Vec<BTreeSet<ThreadId>> {
    let told = out.iter().filter_map(|o| match o {
        Out::Send(_, msg) => match msg.as_ref() {
            ServerMsg::Interrupted(left) => Some(left.clone()),
            _ => None,
        },
        _ => None,
    });
    told.collect()
}

fn messages(out: &[Out]) -> Vec<(RequestId, &str)> {
    let messages = commands(out).into_iter().filter_map(|cmd| match cmd {
        Control::Message {
            request, prompt, ..
        } => Some((*request, prompt.text.as_str())),
        _ => None,
    });
    messages.collect()
}

#[test]
fn a_cut_turn_goes_on_with_what_the_agent_had_not_read() {
    for orderly in [true, false] {
        let c = if orderly { stopped() } else { working() };
        let (mut c, asked) = after(c);
        assert_eq!(asked, [T].into());
        let out = c.call_as(1, resume(true));
        assert_eq!(launches(&out)[0].resume.as_deref(), Some("session"));
        let sent = messages(&out);
        assert!(sent[0].1.contains("Your turn was cut"));
        // Nobody knows whether the agent read the other one, so only the person sends it again.
        let rest = if orderly {
            vec![(req(2), "m2")]
        } else {
            vec![]
        };
        assert_eq!(sent[1..], rest);
        assert_eq!(told(&out), [BTreeSet::new()]);
        assert_eq!(c.row().state, State::Working);
        let states: Vec<_> = c.current().live.pending.iter().map(|p| p.state).collect();
        let first = if orderly {
            PendingState::Waiting
        } else {
            PendingState::Unsure
        };
        assert_eq!(states, [first, PendingState::Waiting]);
        assert_eq!(c.err(resume(true)), ErrorCode::Gone);
    }
}

fn ended(outcome: Outcome) -> Event {
    Event::TurnEnded(outcome)
}

/// An agent in a terminal, as in Hybrid: its records come from a file, and the terminal says when it ended.
fn in_terminal() -> (Core, RequestId) {
    let mut c = empty();
    c.db.execute(
        "UPDATE accounts SET engine='claude',data=json_set(data,'$.engine','claude') WHERE id=1",
        [],
    )
    .unwrap();
    c.ok(Call::Interact {
        place: Place::NewIn(P),
        config: config(A),
        worktree: false,
    });
    let instance = c.active[&T].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(T, instance, News::Ready));
    let records = vec![Event::Session("session".into()), begin()];
    c.apply(Input::Interactive(T, instance, News::Records(records)));
    assert!(c.active[&T].working());
    (c, instance)
}

#[test]
fn an_agent_in_a_terminal_goes_on_as_well() {
    // The records can say themselves that the turn ended, or not get to it.
    for last in [Some(vec![]), Some(vec![ended(Outcome::Stopped)]), None] {
        let (mut c, instance) = in_terminal();
        if let Some(last) = last {
            c.apply(Input::Stop(None, false));
            c.apply(Input::Interactive(T, instance, News::Records(last)));
            c.apply(Input::Interactive(T, instance, News::Ended(None)));
            assert!(c.finished());
        }
        let (mut c, asked) = after(c);
        assert_eq!(asked, [T].into());
        let out = c.call_as(1, resume(true));
        assert_eq!(launches(&out)[0].resume.as_deref(), Some("session"));
        assert!(messages(&out)[0].1.contains("Your turn was cut"));
    }
}

#[test]
fn an_agent_in_a_terminal_that_was_done_or_stopped_by_the_person_is_left_alone() {
    let (mut c, instance) = in_terminal();
    c.apply(Input::Stop(None, false));
    let records = vec![ended(Outcome::Completed)];
    c.apply(Input::Interactive(T, instance, News::Records(records)));
    c.apply(Input::Interactive(T, instance, News::Ended(None)));
    assert!(after(c).1.is_empty());

    let (mut c, instance) = in_terminal();
    c.apply(Input::Interactive(T, instance, News::Ended(None)));
    c.apply(Input::Stop(None, false));
    assert!(after(c).1.is_empty());
}

#[test]
fn whoever_is_left_stopped_is_not_asked_about_again() {
    let (c, _) = after(stopped());
    let (mut c, asked) = after(c);
    assert_eq!(asked, [T].into(), "nobody answered");
    let out = c.call_as(1, resume(false));
    assert_eq!(told(&out), [BTreeSet::new()]);
    assert!(launches(&out).is_empty());
    assert_eq!((c.row().state, c.row().unseen), (State::Failed, false));
    assert_eq!(c.err(resume(true)), ErrorCode::Gone);
    assert!(after(c).1.is_empty());
}

#[test]
fn only_a_daemon_that_went_down_makes_one_ask() {
    assert!(after(done()).1.is_empty());
    let mut failed = working();
    failed.exit();
    assert!(after(failed).1.is_empty());
    let mut closed = stopped();
    closed.stopping = false;
    closed.ok(close(false));
    assert!(after(closed).1.is_empty());
}

#[test]
fn a_message_or_closing_it_answers_as_well() {
    for call in [send(3, A), close(false)] {
        let (mut c, _) = after(stopped());
        assert_eq!(told(&c.call_as(1, call)), [BTreeSet::new()]);
        assert!(asked(&mut c, 1).is_empty());
    }
}

#[test]
fn a_reload_keeps_the_question_and_adds_an_agent_that_was_not_ready() {
    let reload = |mut c: Core, ready: bool| {
        c.apply(Input::HandOver(1, "/next".into()));
        if ready {
            c.apply(left());
        }
        let data = serde_json::to_vec(&c.kept().unwrap().1).unwrap();
        let kept = serde_json::from_slice(&data).unwrap();
        let mut c = Core::take_over(c.db, "/next".into(), c.now, kept).unwrap();
        c.apply(Input::Hello(1, PROTO));
        c
    };
    assert!(asked(&mut reload(working(), true), 1).is_empty());
    assert_eq!(asked(&mut reload(working(), false), 1), [T].into());
    let (c, _) = after(stopped());
    let mut c = reload(c, false);
    assert_eq!(asked(&mut c, 1), [T].into());
    // The person read it since then, which is no answer yet.
    let turn = c.current().page.turns.last().unwrap().id;
    c.ok(Call::Seen { thread: T, turn });
    let mut c = reload(c, false);
    assert_eq!(asked(&mut c, 1), [T].into());
    c.ok(resume(false));
    assert!(asked(&mut reload(c, false), 1).is_empty());
}

#[test]
fn without_its_account_a_thread_waits() {
    let (mut c, _) = after(stopped());
    c.ok(Call::Choose {
        accounts: vec![(A, false)],
        search: true,
    });
    let out = c.call_as(1, resume(true));
    assert!(told(&out).is_empty() && launches(&out).is_empty());
    let why = reply(out, 1).unwrap_err();
    assert_eq!(why.code, ErrorCode::NotFound);
    assert!(why.message.contains("not in use any more"));
    assert_eq!(asked(&mut c, 1), [T].into());
}
