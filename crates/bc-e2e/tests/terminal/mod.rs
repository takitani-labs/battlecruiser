use super::support::*;
use bc_proto::terminal::{Call as Do, Input, Key, Lines, Row, Screen, Size};
use bc_proto::*;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

pub const SIZE: Size = Size {
    columns: 80,
    rows: 24,
};

/// A window with the terminal of the thread open.
pub struct Terminal {
    w: Window,
    screen: Screen,
}

fn texts(rows: &[Row]) -> Vec<String> {
    let text = |row: &Row| row.runs.iter().map(|run| run.text.as_str()).collect();
    rows.iter().map(text).collect()
}

fn started() -> Home {
    let (home, mut w) = started_with("in m1\nout begin\nout read\nout done\neof");
    w.ended();
    home
}

fn started_with(agent: &str) -> (Home, Window) {
    let mut home = Home::new(agent);
    let mut w = home.spawn(with_shells(&home));
    w.start(&home);
    (home, w)
}

/// A daemon whose shells are the same everywhere.
pub fn with_shells(home: &Home) -> Command {
    shells_in(home.command())
}

pub fn shells_in(mut cmd: Command) -> Command {
    cmd.env("SHELL", "/bin/sh")
        .env("PATH", "/usr/bin:/bin")
        .env("PS1", ">\n");
    cmd
}

/// A program that ignores the hangup. When a test fails or is killed, nobody is left to end it but itself.
fn stubborn() -> String {
    let test = std::process::id();
    format!("sh -c 'trap \"\" HUP; echo front=$$; while kill -0 {test}; do sleep 1; done'")
}

fn refused(home: &Home, message: ClientMsg) {
    let answer = home.greet(message).message();
    assert!(
        matches!(answer, ServerMsg::Refused { running: 1, .. }),
        "{answer:?}"
    );
}

impl Terminal {
    pub fn open(home: &Home) -> Self {
        Self::of(home.window())
    }

    pub fn of(w: Window) -> Self {
        let mut terminal = Self {
            w,
            screen: Screen::default(),
        };
        terminal.update(Do::Open(SIZE));
        terminal
    }

    fn call(&mut self, call: Do) -> Reply {
        self.w.call(Call::Terminal { thread: T, call })
    }

    fn update(&mut self, call: Do) {
        let Reply::Terminal(update) = self.call(call) else {
            panic!()
        };
        self.screen.apply(update);
    }

    pub fn run(&mut self, line: &str) {
        let key = Input::Key {
            key: Key::Enter,
            mods: Default::default(),
        };
        for input in [Input::Text(line.into()), key] {
            assert_eq!(self.call(Do::Input(input)), Reply::Done);
        }
    }

    pub fn ended(&mut self) {
        while !self.screen.frame.ended {
            self.update(Do::Next);
        }
    }

    fn until(&mut self, seen: impl Fn(&[String]) -> bool) {
        let deadline = Instant::now() + 4 * WAIT;
        while !seen(&texts(&self.screen.rows)) {
            assert!(Instant::now() < deadline);
            self.update(Do::Next);
        }
    }

    /// Runs what prints `name=` and a number.
    pub fn number(&mut self, name: &str, line: &str) -> i32 {
        self.run(line);
        let found = |screen: &Screen| -> Option<i32> {
            let rows = texts(&screen.rows);
            // What is typed before a line ends gets onto it.
            let ended = |at| screen.frame.cursor.is_none_or(|cursor| cursor.row > at);
            let mut rows = (0..).zip(&rows).filter(|(at, _)| ended(*at));
            rows.find_map(|(_, row)| row.strip_prefix(name)?.strip_prefix('=')?.parse().ok())
        };
        let deadline = Instant::now() + 4 * WAIT;
        loop {
            if let Some(number) = found(&self.screen) {
                return number;
            }
            assert!(Instant::now() < deadline);
            self.update(Do::Next);
        }
    }
}

#[test]
fn a_shell_goes_on_in_the_next_daemon_and_what_it_showed_after_a_restart() {
    let mut home = started();
    let daemon = Path::new(DAEMON);
    let mut a = Terminal::open(&home);
    let shell = a.number("shell", "kept=7; echo shell=$$");
    let front = a.number("front", "sh -c 'echo front=$$; exec head -n1'");
    refused(&home, ClientMsg::Stop { if_idle: true });
    for _ in 0..2 {
        home.hand_over(daemon, daemon);
        refused(&home, ClientMsg::Stop { if_idle: true });
    }
    let mut b = Terminal::open(&home);
    b.run("a line");
    assert_eq!(b.number("kept", "echo kept=$kept"), 7);
    assert_eq!(b.number("again", "echo again=$$"), shell);
    assert!(gone(front));

    home.stop(false);
    assert!(gone(shell));
    home.spawn(with_shells(&home));
    let mut c = Terminal::open(&home);
    let below = "This is a new shell. Above is what the one before it showed.";
    c.until(|rows| {
        let mut rows = rows.iter().skip_while(|row| *row != "kept=7");
        rows.any(|row| row == below) && rows.any(|row| row == ">")
    });
    assert_ne!(c.number("new", "echo new=$$"), shell);
    home.stop(true);
}

#[test]
fn turning_the_terminal_off_ends_the_program_and_keeps_the_screen() {
    let mut home = started();
    let mut w = home.window();
    let project = w.project(&home);
    let Reply::Thread(other) = w.call(Call::Start {
        request: RequestId::new_v4(),
        project,
        config: config(1),
        was: Prompt::default(),
        prompt: "m1".into(),
        worktree: false,
        approach: None,
    }) else {
        panic!()
    };
    assert_eq!(
        w.call(Call::CloseThread {
            thread: other,
            stop: true
        }),
        Reply::Done
    );
    let mut terminal = Terminal::open(&home);
    let shell = terminal.number("shell", "echo shell=$$");
    let front = terminal.number("front", "sh -c 'echo front=$$; exec head -n1'");
    let switch = |on, stop| Call::Switch {
        feature: Feature::Terminal,
        on,
        stop,
    };
    let error = w.result(switch(false, false)).unwrap_err();
    assert_eq!(error.code, ErrorCode::Busy);
    assert_eq!(
        error.message,
        "1 thread has an open shell, which would end with all that runs in it."
    );
    assert!(!gone(shell) && !gone(front));
    assert_eq!(w.call(switch(false, true)), Reply::Done);
    terminal.ended();
    until(WAIT, || (gone(shell) && gone(front)).then_some(()));
    let off = |w: &mut Window| {
        for thread in [other, T] {
            for call in [Do::Open(SIZE), Do::Show(SIZE)] {
                let error = w.result(Call::Terminal { thread, call }).unwrap_err();
                assert_eq!(error.code, ErrorCode::Gone);
            }
        }
        let Reply::Shell(all) = w.call(Call::Watch) else {
            panic!()
        };
        assert!(all.off.contains(&Feature::Terminal));
        assert!(
            all.threads
                .iter()
                .any(|t| t.id == other && t.closed.is_some())
        );
        assert_eq!(w.call(switch(false, false)), Reply::Done);
    };
    off(&mut w);
    let daemon = Path::new(DAEMON);
    off(&mut home.hand_over(daemon, daemon));
    home.stop(true);
    let mut w = home.spawn(with_shells(&home));
    off(&mut w);
    assert_eq!(w.call(switch(true, false)), Reply::Done);
    let mut next = Terminal::open(&home);
    let before = format!("front={front}");
    next.until(|rows| {
        let mut rows = rows.iter().skip_while(|row| *row != &before);
        rows.any(|row| row == "This is a new shell. Above is what the one before it showed.")
            && rows.any(|row| row == ">")
    });
    assert_ne!(next.number("new", "echo new=$$"), shell);
    home.stop(true);
}

#[test]
fn a_shell_outlives_its_window_but_not_the_daemon() {
    let mut home = started();
    let mut a = Terminal::open(&home);
    a.run("cd ..; for i in 1 2 3 4 5 6 7 8 9; do echo $i top-$((40+2))-secret; done; seq 100");
    // What is typed before the prompt is there ends up between the lines.
    a.until(|rows| {
        let mut rows = rows.iter().skip_while(|row| *row != "100");
        rows.any(|row| row == ">")
    });
    let shell = a.number("shell", "echo shell=$$");
    let seen = a.screen.clone();
    drop(a);

    let mut b = Terminal {
        w: home.window(),
        screen: Screen::default(),
    };
    b.update(Do::Show(SIZE));
    let same = |screen: &Screen| texts(&screen.rows).contains(&format!("shell={shell}"));
    assert!(same(&seen) && same(&b.screen));
    let Reply::Lines(Lines { rows, .. }) = b.call(Do::Lines {
        from: 0,
        to: u64::MAX,
    }) else {
        panic!()
    };
    assert!(texts(&rows).contains(&"9 top-42-secret".into()));
    assert_eq!(b.number("again", "echo again=$$"), shell);

    // It holds up a stop only while it runs something.
    let mut c = home.window();
    // The message can come before the answer, if the program before this one still counts.
    c.request(Call::Watch);
    let front = b.number("front", &stubborn());
    let runs = ServerMsg::Program {
        thread: T,
        runs: true,
    };
    while c.message() != runs {}
    refused(&home, ClientMsg::Stop { if_idle: true });
    home.stop(false);
    // It got a signal that nothing survives.
    until(WAIT, || (gone(shell) && gone(front)).then_some(()));

    // Nobody else can read what was on it.
    let mut files = vec![home.path("log")];
    files.extend(
        fs::read_dir(home.path("state"))
            .unwrap()
            .map(|file| file.unwrap().path()),
    );
    assert!(files.iter().any(|file| file.ends_with("state.db")));
    for file in files.iter().filter(|file| file.is_file()) {
        let bytes = fs::read(file).unwrap();
        for text in [&b"top-"[..], b"front="] {
            let found = bytes.windows(text.len()).any(|part| part == text);
            assert!(!found, "{}", file.display());
        }
    }
}

#[test]
fn a_shell_at_its_prompt_ends_with_an_idle_daemon() {
    let mut home = started();
    let mut w = Terminal::open(&home);
    let shell = w.number("shell", "echo shell=$$");
    w.number("front", "sh -c 'echo front=1; read line'");
    // This is what a window of another version hears.
    let (proto, build) = (PROTO + 1, "other".into());
    refused(&home, ClientMsg::Hello { proto, build });
    w.run("");
    w.number("back", "echo back=1");
    home.stop(true);
    assert!(gone(shell));
}

#[test]
fn a_shell_ends_with_its_thread() {
    let mut home = started();
    let agent = home.agent_pid("pid-a");
    let mut terminal = Terminal::open(&home);
    let shell = terminal.number("shell", "echo shell=$$");
    // Nobody can see this one: it is behind the prompt. Not every shell ends such a program, so it looks for the shell.
    let behind = "while kill -0 $$; do sleep 0.1; done & echo behind=$!";
    let behind = terminal.number("behind", behind);
    let mut w = home.window();
    let close = |stop| Call::CloseThread { thread: T, stop };
    let error = w.result(close(false)).unwrap_err();
    assert_eq!(error.code, ErrorCode::Busy);
    assert!(![shell, behind, agent].into_iter().any(gone));
    assert_eq!(w.call(close(true)), Reply::Done);
    until(WAIT, || {
        [shell, behind, agent].into_iter().all(gone).then_some(())
    });
    terminal.ended();

    // Nothing of it comes back, and a new one opens the thread again.
    let closed = |w: &mut Window| match w.call(Call::Watch) {
        Reply::Shell(all) => all.threads[0].closed.is_some(),
        _ => panic!(),
    };
    assert!(closed(&mut w));
    home.stop(true);
    let mut w = home.spawn(with_shells(&home));
    let shown = w.result(Call::Terminal {
        thread: T,
        call: Do::Show(SIZE),
    });
    assert_eq!(shown.unwrap_err().code, ErrorCode::Gone);
    assert!(closed(&mut w));
    let mut terminal = Terminal::open(&home);
    assert_ne!(terminal.number("shell", "echo shell=$$"), shell);
    assert!(!closed(&mut w));
    home.stop(true);
}

#[test]
fn a_shell_does_not_wait_for_an_agent_to_end() {
    let (mut home, _w) = started_with("ignore\nin m1\nout begin\nout read\ngate end\neof");
    let mut w = Terminal::open(&home);
    let shell = w.number("shell", "echo shell=$$");
    let mut stop = home.greet(ClientMsg::Stop { if_idle: false });
    assert_eq!(stop.message(), ServerMsg::Stopping);
    until(WAIT, || gone(shell).then_some(()));
    assert!(!gone(home.agent_pid("pid-a")));
    home.gate("end");
    stop.eof();
    home.wait();
}

#[test]
fn what_is_over_takes_no_memory() {
    let mut home = started();
    let mut w = Terminal::open(&home);
    // A title that does not end, marks on one character, and questions whose answers nobody reads.
    let title = "\x1b]0;".to_owned() + &"a title ".repeat(4_000_000);
    home.write("project/title", &title);
    home.write("project/marks", &"\u{301}".repeat(8_000_000));
    home.write("project/questions", &"\x1b[6n".repeat(2_000_000));
    w.number("ready", "stty -echo; echo ready=1");
    let before = kilobytes(home.pid());
    let check = |w: &mut Terminal, what: &str| {
        w.number(
            what,
            &format!("cat {what}; printf '\\007\\n'; echo {what}=1"),
        );
        let more = kilobytes(home.pid()).saturating_sub(before);
        // A Mac keeps up to 7 MB of what the windows below gave back. Any of these would be more than 12 MB.
        assert!(more < 12_000, "{more} KB for {what}");
    };
    check(&mut w, "title");
    check(&mut w, "marks");
    // Each of these windows gets a screen of 200 KB, and leaves.
    let line = ("e".to_owned() + &"\u{301}".repeat(16)).repeat(80);
    home.write("project/full", &line.repeat(24));
    w.run("cat full");
    for _ in 0..100 {
        Terminal::open(&home);
    }
    check(&mut w, "questions");
    drop(w);
    home.stop(false);
}

#[test]
fn a_shell_ends_when_the_daemon_is_killed() {
    let mut home = started();
    let mut w = Terminal::open(&home);
    let shell = w.number("shell", "echo shell=$$");
    let front = w.number("front", "sh -c 'echo front=$$; exec sleep 1000'");
    let agent = home.agent_pid("pid-a");
    home.kill();
    until(WAIT, || {
        [shell, front, agent].into_iter().all(gone).then_some(())
    });
}

#[test]
fn a_shell_ends_with_a_daemon_that_fails() {
    let mut home = started();
    let mut w = Terminal::open(&home);
    let front = w.number("front", &stubborn());
    let db = rusqlite::Connection::open(home.path("state/state.db")).unwrap();
    db.execute_batch("ALTER TABLE threads RENAME TO lost")
        .unwrap();
    let title = "Another".into();
    w.w.request(Call::Rename { thread: T, title });
    w.w.eof();
    let agent = home.agent_pid("pid-a");
    home.kill();
    until(WAIT, || (gone(front) && gone(agent)).then_some(()));
}

#[test]
fn a_client_that_reads_nothing_is_dropped() {
    let mut home = started();
    // Each call is answered with 2 MB.
    let line = ("e".to_owned() + &"\u{301}".repeat(16)).repeat(80) + "\n";
    home.write("project/marks", &line.repeat(500));
    let mut slow = Terminal::open(&home);
    slow.number("done", "cat marks; echo done=1");
    let (from, to) = (0, u64::MAX);
    let lines = Call::Terminal {
        thread: T,
        call: Do::Lines { from, to },
    };
    for _ in 0..100 {
        slow.w.request(lines.clone());
    }
    until(WAIT, || {
        home.read("log").contains("Dropped client").then_some(())
    });
    let mut received = 0;
    while let Ok(n @ 1..) = read(&mut slow.w.reader, &mut [0; 65_536]) {
        received += n;
    }
    assert!(received < 1024 * 1024, "{received}");
    // The shell stays, also for others.
    let mut other = Terminal::open(&home);
    assert_eq!(other.number("still", "echo still=1"), 1);
    home.stop(true);
}
