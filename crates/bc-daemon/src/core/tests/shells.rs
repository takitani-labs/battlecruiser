use super::*;

fn refused(out: &[Out]) -> Option<u32> {
    out.iter().find_map(|out| match out {
        Out::Send(_, message) => match **message {
            ServerMsg::Refused { running, .. } => Some(running),
            _ => None,
        },
        _ => None,
    })
}

#[test]
fn a_shell_that_runs_something_is_not_interrupted() {
    let other = ThreadId(99);
    let mut c = started();
    // A thread whose agent and shell both run is one thread.
    c.shells = [T].into();
    assert_eq!(refused(&c.apply(Input::Stop(Some(3), true))), Some(1));
    c.shells = [T, other].into();
    assert_eq!(refused(&c.apply(Input::Stop(Some(3), true))), Some(2));
    assert_eq!(refused(&c.apply(Input::Hello(4, PROTO + 1))), Some(2));

    let mut c = done();
    c.shells = [T].into();
    assert_eq!(refused(&c.apply(Input::Stop(Some(3), true))), Some(1));
    // A new build of the daemon waits too.
    c.batch(c.now, vec![Input::Gone(1), Input::Gone(2)])
        .unwrap();
    c.apply(Input::Newer("/next".into()));
    assert!(!c.stopping);
    c.shells.clear();
    c.apply(Input::Newer("/next".into()));
    assert!(c.stopping);

    let mut c = done();
    c.shells = [T].into();
    c.apply(Input::Stop(Some(3), false));
    assert!(c.stopping);
}

#[test]
fn a_daemon_that_makes_way_can_still_be_stopped() {
    let mut c = started();
    // A window asks like this whether the daemon knows how to.
    let out = c.apply(Input::HandOver(3, "next".into()));
    assert_eq!(refused(&out), Some(1));
    assert!(!c.stopping);
    c.apply(Input::HandOver(3, "/next".into()));
    assert!(c.stopping && !c.finished());
    // Another window saw a new build.
    c.apply(Input::Stop(Some(4), true));
    assert!(!c.finished());
    c.apply(Input::Stop(Some(4), false));
    assert!(c.finished() && c.kept().is_none());
}

/// Nobody answers when the daemon stops.
pub fn folder(c: &mut Core, thread: ThreadId) -> Option<Result<String, CallError>> {
    let (answer, mut asked) = oneshot::channel();
    c.apply(Input::Folder(thread, answer));
    asked.try_recv().ok()
}

#[test]
fn where_a_shell_starts() {
    let mut c = started();
    assert_eq!(folder(&mut c, T), Some(Ok("/p".into())));
    let unknown = folder(&mut c, ThreadId(99)).unwrap().unwrap_err();
    assert_eq!(unknown.code, ErrorCode::NotFound);
    c.apply(Input::Stop(None, false));
    assert_eq!(folder(&mut c, T), None);
}

#[test]
fn every_window_knows_where_a_program_runs() {
    let told = |out: Vec<Out>| -> Vec<_> {
        let programs = out.into_iter().filter_map(|out| match out {
            Out::Send(mut to, message) => match *message {
                ServerMsg::Program { thread, runs } => {
                    to.sort();
                    Some((to, thread, runs))
                }
                _ => None,
            },
            _ => None,
        });
        programs.collect()
    };
    let watch = |client| Input::Call(Token(client, 1), Call::Watch);
    let mut c = started();
    c.apply(watch(1));
    let out = c.apply(Input::Program(T, true));
    assert_eq!(told(out), [(vec![1], T, true)]);
    // One that comes later.
    c.apply(Input::Hello(7, PROTO));
    assert_eq!(told(c.apply(watch(7))), [(vec![7], T, true)]);
    let out = c.apply(Input::Program(T, false));
    assert_eq!(told(out), [(vec![1, 7], T, false)]);
    c.apply(Input::Hello(8, PROTO));
    assert_eq!(told(c.apply(watch(8))), []);
}
