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
    c.apply(Input::Stop(None, true));
    assert!(!c.stopping);
    c.shells.clear();
    c.apply(Input::Stop(None, true));
    assert!(c.stopping);

    let mut c = done();
    c.shells = [T].into();
    c.apply(Input::Stop(Some(3), false));
    assert!(c.stopping);
}

#[test]
fn where_a_shell_starts() {
    let mut c = started();
    let mut folder = |thread| {
        let (answer, mut asked) = oneshot::channel();
        c.apply(Input::Folder(thread, answer));
        let folder = asked.try_recv();
        c.apply(Input::Stop(None, thread == T));
        folder
    };
    assert_eq!(folder(T), Ok(Some("/p".into())));
    assert_eq!(folder(ThreadId(99)), Ok(None));
    // It stops by now.
    assert!(folder(T).is_err());
}
