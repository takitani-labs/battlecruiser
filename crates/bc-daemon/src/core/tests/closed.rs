use super::shells::folder;
use super::*;

fn refused(c: &mut Core) -> String {
    let error = reply(c.call_as(1, close(false)), 1).unwrap_err();
    assert_eq!(error.code, ErrorCode::Busy);
    error.message
}

fn ends_shell(out: &[Out]) -> bool {
    out.iter().any(|out| matches!(out, Out::EndShell(T)))
}

fn told(out: &[Out]) -> Option<Thread> {
    out.iter().find_map(|out| match out {
        Out::Send(_, message) => match &**message {
            ServerMsg::Thread(thread) => Some(thread.clone()),
            _ => None,
        },
        _ => None,
    })
}

#[test]
fn a_closed_thread_keeps_everything_and_runs_nothing() {
    let mut c = done();
    c.ok(Call::Watch);
    let (row, before) = (c.row(), c.current());
    assert!(row.unseen);
    let out = c.call_as(1, close(false));
    assert!(ends_shell(&out));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
    let closed = Thread {
        unseen: false,
        closed: Some(c.now),
        ..row.clone()
    };
    assert_eq!(told(&out), Some(closed.clone()));
    assert_eq!(reply(out, 1), Ok(Reply::Done));
    c.exit();
    assert!(c.active.is_empty());
    assert_eq!(c.current(), before);

    // Once more it is not closed later.
    c.ok(close(false));
    assert_eq!(db::threads(&c.db).unwrap(), std::slice::from_ref(&closed));
    let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
    c = Core::new(db, "restart".into(), c.now).unwrap();
    c.apply(Input::Hello(1, PROTO));
    let Reply::Shell(shell) = c.ok(Call::Watch) else {
        panic!()
    };
    assert_eq!(shell.threads, [closed]);

    let open = Thread {
        unseen: false,
        ..row
    };
    let out = c.call_as(1, Call::ReopenThread { thread: T });
    assert_eq!(told(&out), Some(open.clone()));
    assert!(launches(&out).is_empty());
    assert_eq!(c.row(), open);
    let unknown = Call::CloseThread {
        thread: ThreadId(99),
        stop: true,
    };
    assert_eq!(c.err(unknown), ErrorCode::NotFound);
}

#[test]
fn what_still_runs_is_only_stopped_when_the_person_agrees() {
    let works = "Its agent still works.";
    let mut c = started();
    assert_eq!(refused(&mut c), works);
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    assert_eq!(refused(&mut c), works);
    c.ev(asked("question"));
    assert_eq!(refused(&mut c), works);
    c.ok(send(2, A));
    let out = c.call_as(1, close(true));
    assert!(ends_shell(&out));
    assert!(commands(&out).contains(&&Control::Retire { interrupt: true }));
    assert_eq!(c.outcome(), Outcome::Stopped);
    let left = c.current().live;
    assert!(left.asks.is_empty());
    let states: Vec<_> = left.pending.iter().map(|p| p.state).collect();
    assert_eq!(states, [PendingState::NotSent]);
    // It has not heard of that yet.
    c.ev(text(1, "still here", Status::Done));
    c.ev(end());
    assert!(c.row().closed.is_some() && !c.row().unseen);

    let mut c = done();
    c.ev(Event::Background(vec!["a server".into()]));
    let started = "Something that its agent started still runs.";
    assert_eq!(refused(&mut c), started);
    c.ok(close(true));
    assert_eq!(c.row().state, State::Idle);

    let mut c = done();
    c.shells = [T].into();
    assert_eq!(
        refused(&mut c),
        "A program still runs in its terminal, perhaps in the background."
    );
    assert_eq!(c.row().closed, None);
    c.shells = [ThreadId(99)].into();
    c.ok(close(false));
}

#[test]
fn a_message_or_a_shell_opens_it_again() {
    let mut c = done();
    c.ok(close(false));
    // The agent has not left yet.
    let out = c.call_as(1, send(2, A));
    assert!(launches(&out).is_empty());
    assert_eq!(c.row().closed, None);
    assert_eq!(launches(&c.exit()).len(), 1);

    let mut c = done();
    c.ok(close(false));
    c.exit();
    let out = c.call_as(1, send(2, A));
    assert_eq!(launches(&out).len(), 1);
    assert_eq!(c.row().closed, None);

    let mut c = done();
    c.ok(close(false));
    assert_eq!(folder(&mut c, T), Some(Ok("/p".into())));
    assert_eq!(c.row().closed, None);
}
