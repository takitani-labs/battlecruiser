use super::daemon;
use crate::claude::past::{ID, arguments, continues, count, long, message, put};
use crate::claude::{WORK, accounts, launch, outcome, shell};
use crate::support::*;
use bc_proto::*;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

const TURNS: usize = 4000;

/// A daemon made way for `program` in the middle of a long session, and what whoever picked that got.
fn reloaded(program: &Path) -> Option<(Home, ThreadId)> {
    let mut home = accounts("resume_other_account", "tools");
    long(&home, ID, TURNS);
    let mut w = launch(&mut home);
    let mut other = home.window();
    shell(&mut other);
    w.request(Call::Continue {
        engine: "claude".into(),
        session: ID.into(),
        folder: None,
        title: None,
    });
    until(WAIT, || {
        matches!(other.message(), ServerMsg::Project(_)).then_some(())
    });
    let program = program.display().to_string();
    let mut leaves = home.greet(ClientMsg::HandOver { program });
    assert_eq!(leaves.message(), ServerMsg::Stopping);
    let reads = count(&home, "sessions") == 0;
    let ServerMsg::Reply { result, .. } = w.message() else {
        panic!()
    };
    let Reply::Thread(thread) = result.unwrap() else {
        panic!()
    };
    leaves.eof();
    if !reads {
        home.window();
        home.stop(true);
    }
    reads.then_some((home, thread))
}

#[test]
fn a_session_that_is_being_read_is_a_whole_thread_after_a_reload() {
    // The daemon goes on itself when the next one can't.
    for program in [daemon(), Path::new("/bin/false")] {
        // A machine that holds this test up for long lets the daemon come to the end before.
        let (mut home, thread) = (0..9).find_map(|_| reloaded(program)).unwrap();
        let mut w = home.window();
        assert_eq!(count(&home, "threads"), 1);
        assert_eq!(count(&home, "turns"), TURNS as i64);
        assert_eq!(count(&home, "items"), 3 * TURNS as i64 + 1);
        assert_eq!(count(&home, "threads WHERE arriving"), 0);
        assert_eq!(continues(&mut w, ID), thread);
        let mut t = w.open(thread);
        assert!(t.page.turns.iter().all(|turn| turn.end.is_some()));
        w.call(message(thread, 1));
        w.fold(&mut t, |t| {
            let last = t.page.turns.last().unwrap();
            last.account.is_some() && last.end.is_some()
        });
        assert_eq!(arguments(&home), COPY);
        home.stop(true);
    }
}

const COPY: [&str; 4] = ["--resume", ID, "--allow-account-switch", "--fork-session"];

/// What the next daemon knows about the session of the only thread.
fn goes_on_with(home: &Home) -> (String, Option<String>) {
    let db = rusqlite::Connection::open(home.path("state/state.db")).unwrap();
    db.query_row("SELECT session, copy_of FROM sessions", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .unwrap()
}

#[test]
fn a_copy_that_is_not_whole_goes_along_and_the_next_message_after_it_needs_none() {
    let mut home = accounts("question", "tools");
    put(&home, WORK, "project", ID);
    let mut w = launch(&mut home);
    let thread = continues(&mut w, ID);
    w.call(message(thread, 1));
    let mut t = w.open(thread);
    w.fold(&mut t, |t| !t.live.asks.is_empty());
    let new = "ca3aedf6-676b-4431-a3b5-d0af07fd99ed".to_owned();
    assert_eq!(goes_on_with(&home), (new.clone(), Some(ID.into())));

    let mut w = home.hand_over(daemon(), daemon());
    assert_eq!(w.open(thread), t);
    assert_eq!(goes_on_with(&home), (new.clone(), Some(ID.into())));
    let ask = &t.live.asks[0];
    let Ask::Questions(questions) = &ask.ask else {
        panic!()
    };
    let choice = questions[0].choices[0].label.clone();
    let (ask, answer) = (ask.id, Answer::Choices(vec![vec![choice]]));
    w.call(Call::Answer {
        thread,
        ask,
        answer,
    });
    w.fold(&mut t, |t| t.page.turns.last().unwrap().end.is_some());
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(goes_on_with(&home), (new.clone(), None));

    let force = true;
    w.call(Call::Stop { thread, force });
    home.write(&format!("{WORK}/fixture"), "resume_other_account");
    let turns = t.page.turns.len();
    w.call(message(thread, 2));
    w.fold(&mut t, |t| {
        t.page.turns.len() > turns && t.page.turns.last().unwrap().end.is_some()
    });
    assert_eq!(
        arguments(&home),
        ["--resume", &new, "--allow-account-switch"]
    );
    home.stop(true);
}

#[test]
fn a_copy_that_fails_after_a_reload_is_tried_again() {
    let mut home = accounts("bad_flag", "tools");
    put(&home, WORK, "project", ID);
    // An agent that starts only when it may.
    let gate = home.path("gate");
    let path = std::ffi::CString::new(gate.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let claude = home.path("claude");
    let fake = env!("CARGO_BIN_EXE_fake-claude");
    let script = format!("#!/bin/sh\nread -r go < \"$HOME/gate\"\nexec {fake} \"$@\"\n");
    fs::write(&claude, script).unwrap();
    fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let starts = || {
        let mut open = fs::File::options();
        open.write(true).custom_flags(libc::O_NONBLOCK);
        let mut gate = until(WAIT, || open.open(&gate).ok());
        gate.write_all(b"go\n").unwrap();
    };
    let mut daemon_of = home.command();
    daemon_of.env("BATTLECRUISER_CLAUDE", &claude);
    let mut w = home.spawn(daemon_of);
    let thread = continues(&mut w, ID);
    let before = w.open(thread);
    w.call(message(thread, 1));
    let mut w = home.hand_over(daemon(), daemon());
    let mut t = w.open(thread);
    starts();
    w.fold(&mut t, |t| {
        t.page.turns.len() > before.page.turns.len() && t.page.turns.last().unwrap().end.is_some()
    });
    let Outcome::Failed(Failure::Exited { error, .. }) = outcome(&t) else {
        panic!("{:?}", outcome(&t))
    };
    assert!(error.contains("--no-such-flag"), "{error}");
    assert_eq!(arguments(&home), COPY);
    assert_eq!(goes_on_with(&home), (ID.into(), Some(ID.into())));

    fs::remove_file(home.path(&format!("{WORK}/launch.json"))).unwrap();
    home.write(&format!("{WORK}/fixture"), "resume_other_account");
    let turns = t.page.turns.len();
    w.call(message(thread, 2));
    starts();
    w.fold(&mut t, |t| {
        t.page.turns.len() > turns && t.page.turns.last().unwrap().end.is_some()
    });
    assert_eq!(outcome(&t), &Outcome::Completed);
    assert_eq!(arguments(&home), COPY);
    assert_eq!(goes_on_with(&home).1, None);
    home.stop(true);
}
