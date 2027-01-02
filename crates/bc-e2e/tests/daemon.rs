#![cfg(test)]
mod acp;
mod agents;
mod browser;
mod budgets;
mod claude;
mod codex;
mod dictation;
mod handover;
mod moves;
/// The system hides the variables of its own programs there, so a script cannot play an agent that somebody else started.
#[cfg(target_os = "linux")]
mod outside;
mod phone;
mod pictures;
mod releases;
mod support;
mod terminal;
mod window;
mod worktree;
use bc_proto::*;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt as _;
use std::time::{Duration, Instant};
use support::*;

fn text(t: &Transcript) -> &str {
    match t.page.items.last().map(|i| &i.content) {
        Some(Content::Text(s)) => s,
        _ => "",
    }
}

#[test]
fn stream_two_subscribers_and_one_joining_mid_character_sequence() {
    let mut home = Home::new(
        "in m1\nout begin\nout read\ngate go\nout text\nout olá\ngate next\nout  mundo\nout finish\nout done\neof",
    );
    let mut a = home.start();
    a.start(&home);
    let mut b = home.window();
    let mut ta = a.open(T);
    let mut tb = b.open(T);
    home.gate("go");
    a.fold(&mut ta, |t| text(t) == "olá");
    b.fold(&mut tb, |t| text(t) == "olá");
    let mut c = home.window();
    let mut tc = c.open(T);
    assert_eq!(ta, tb);
    assert_eq!(tb, tc);
    home.gate("next");
    for (window, t) in [(&mut a, &mut ta), (&mut b, &mut tb), (&mut c, &mut tc)] {
        let ServerMsg::Append(append) = window.message() else {
            panic!()
        };
        assert_eq!(append.at, 4);
        t.append(&append).unwrap();
        window.fold(t, |t| t.live.activity == Activity::Resting);
        assert_eq!(text(t), "olá mundo");
    }
    assert_eq!(ta, tb);
    assert_eq!(tb, tc);
    assert_eq!(tc, c.open(T));
    home.stop(true);
}

#[test]
fn death_signal_and_crash_recovery() {
    let mut home = Home::new("in m1\nout begin\nout read\nout text\nout partial\nin m2\nhold");
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| text(t) == "partial");
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    let pid = home.agent_pid("pid-a");
    home.kill();
    // A Mac leaves this one, which does not look whether anybody reads.
    if cfg!(target_os = "macos") {
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    until(Duration::from_secs(1), || gone(pid).then_some(()));
    let mut w = home.start();
    let t = w.open(T);
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Failed(Failure::DaemonStopped)
    );
    assert_eq!(t.page.items.len(), 1);
    assert_eq!(t.live.pending[0].state, PendingState::Unsure);
    assert_eq!(w.call(send(2, 1)), Reply::Done);
    assert_eq!(w.open(T), t);
    home.stop(true);
}

#[test]
fn configure_waits_for_the_previous_exit_and_resumes() {
    let mut home = Home::new(
        "in m1\nout begin\nout read\nout session\nout done\neof\nout wake\nout done\ngate leave",
    );
    home.write(
        "b/script",
        "resume conversation\nin m2\nout begin\nout read\nout done\neof",
    );
    let mut w = home.start();
    w.start(&home);
    w.ended();
    w.call(Call::Configure {
        thread: T,
        config: config(2),
    });
    w.call(send(2, 2));
    let t = w.open(T);
    assert_eq!(t.live.activity, Activity::Starting);
    assert_eq!(t.live.pending.len(), 1);
    assert!(!home.path("project/pid-b").exists());
    home.gate("leave");
    let t = w.ended();
    assert_eq!(t.page.turns.len(), 2);
    assert_eq!(t.page.turns[1].account, Some(AccountId(2)));
    assert_eq!(
        home.read("project/order"),
        "start a\ninput\neof\nend a\nstart b\ninput\n"
    );
    home.stop(true);
}

fn preparing(script: &str) -> (Home, Window, fs::File) {
    let mut home = Home::new(script);
    let gate = fs::File::create(home.path("a/gate")).unwrap();
    gate.lock().unwrap();
    let mut w = home.start();
    w.start(&home);
    until(WAIT, || home.path("a/preparing").exists().then_some(()));
    (home, w, gate)
}

#[test]
fn retiring_during_preparation_returns_the_message_without_starting_an_agent() {
    let (mut home, mut w, gate) = preparing("in m1");
    w.request(Call::TakeBack {
        thread: T,
        request: RequestId::from_u128(1),
    });
    assert_eq!(w.open(T).live.pending.len(), 1);
    let mut stop = home.greet(ClientMsg::Stop { if_idle: false });
    assert_eq!(stop.message(), ServerMsg::Stopping);
    let ServerMsg::Change(change) = w.message() else {
        panic!("expected the pending message to disappear before the take-back reply");
    };
    assert!(change.live.unwrap().pending.is_empty());
    assert!(matches!(
        w.message(),
        ServerMsg::Reply {
            result: Ok(Reply::Done),
            ..
        }
    ));
    assert_eq!(w.result(Call::Watch).unwrap_err().code, ErrorCode::Stopping);
    gate.unlock().unwrap();
    stop.eof();
    home.wait();
    assert!(!home.read("log").contains("Starting agent"));
}

#[test]
fn force_during_preparation_starts_no_agent() {
    let (mut home, mut w, gate) = preparing("in m1");
    w.call(Call::Stop {
        thread: T,
        force: true,
    });
    gate.unlock().unwrap();
    home.stop(true);
    assert!(!home.read("log").contains("Starting agent"));
}

#[test]
fn commands_queued_during_preparation_reach_the_agent_in_order() {
    let (mut home, mut w, gate) =
        preparing("in m1\nin m2\nin m3\nout begin\nout read\nout read\nout read\nout done\neof");
    w.call(send(2, 1));
    w.call(send(3, 1));
    gate.unlock().unwrap();
    assert_eq!(w.ended().page.items.len(), 3);
    home.stop(true);
}

#[test]
fn a_panic_over_the_output_ends_the_turn_the_agent_and_its_commands() {
    for child in ["child", "child own-group"] {
        let mut home = Home::new(&format!("ignore\n{child}\ngate fail\nout panic\nhold"));
        let mut w = home.start();
        w.start(&home);
        let agent = home.agent_pid("pid-a");
        let child = home.agent_pid("child");
        home.gate("fail");
        until(Duration::from_secs(2), || gone(child).then_some(()));
        let end = w.ended().page.turns.remove(0).end.unwrap();
        assert!(matches!(
            end.outcome,
            Outcome::Failed(Failure::Agent { .. })
        ));
        home.stop(true);
        assert!(gone(agent));
    }
}

#[test]
fn force_ends_a_command_in_a_group_of_its_own_also_when_the_agent_ends_at_once() {
    for hung in ["ignore\n", ""] {
        let script = format!("{hung}child own-group\nin m1\nout begin\nout read\nhold");
        let mut home = Home::new(&script);
        let mut w = home.start();
        w.start(&home);
        let agent = home.agent_pid("pid-a");
        let child = home.agent_pid("child");
        w.call(Call::Stop {
            thread: T,
            force: true,
        });
        until(Duration::from_secs(4), || gone(agent).then_some(()));
        until(Duration::from_secs(1), || gone(child).then_some(()));
        home.stop(true);
    }
}

#[test]
fn an_agent_that_ends_in_order_leaves_no_command_of_its_own() {
    // Like `cargo run`, this command starts its program late: here when the agent is about to end.
    let late = "until [ -e go ]; do sleep 0.01; done; \
                sh -c 'printf %s $$ > new; mv new child; exec sleep 60'; true";
    let turn = "in m1\nout begin\nout read";
    for script in [
        format!("child own-group\ngate child\n{turn}\nout done\neof"),
        format!("run {late}\n{turn}\nout done\neof\ntouch go\ngate child"),
    ] {
        let mut home = Home::new(&script);
        home.write("b/script", "");
        let mut w = home.start();
        w.start(&home);
        w.ended();
        w.call(Call::Configure {
            thread: T,
            config: config(2),
        });
        let child = home.agent_pid("child");
        until(Duration::from_secs(1), || gone(child).then_some(()));
        home.stop(true);
    }
    for script in [
        format!("child own-group\ngate child\n{turn}\nin interrupt\nout done\neof"),
        format!("{turn}\nin interrupt\nchild own-group\ngate child\nout done\neof"),
        // This one does not say that the turn ended.
        format!("{turn}\nin interrupt\nchild own-group\ngate child\neof"),
    ] {
        let mut home = Home::new(&script);
        let mut w = home.start();
        w.start(&home);
        let mut t = w.open(T);
        w.fold(&mut t, |t| t.live.pending.is_empty());
        home.stop(false);
        let child = home.agent_pid("child");
        until(Duration::from_secs(1), || gone(child).then_some(()));
    }
}

#[test]
fn orderly_stop_interrupts_then_closes_then_signals_leader_then_kills_group() {
    let mut home = Home::new(
        "ignore\nchild\nin m1\nout begin\nout read\nout text\nout so far\nin m2\nin interrupt\neof\nhold",
    );
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| text(t) == "so far");
    let child = home.agent_pid("child");
    let agent = home.agent_pid("pid-a");
    w.call(send(2, 1));
    let start = Instant::now();
    let mut stop = home.greet(ClientMsg::Stop { if_idle: false });
    assert_eq!(stop.message(), ServerMsg::Stopping);
    assert_eq!(w.result(Call::Watch).unwrap_err().code, ErrorCode::Stopping);
    stop.eof();
    let elapsed = start.elapsed();
    home.wait();
    assert!((8.9..12.5).contains(&elapsed.as_secs_f32()), "{elapsed:?}");
    assert!(gone(agent));
    until(Duration::from_secs(1), || gone(child).then_some(()));
    assert_eq!(
        home.read("project/order"),
        "start a\ninput\ninput\ninput\neof\nterm\n"
    );
    let t = home.start().open(T);
    assert_eq!(text(&t), "so far");
    assert_eq!(t.page.items.last().unwrap().status, Status::Stopped);
    assert_eq!(t.live.pending[0].state, PendingState::NotSent);
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Failed(Failure::DaemonStopped)
    );
    home.stop(true);
}

#[test]
fn orderly_sigterm_cancels_a_blocked_stdin_write() {
    let mut home =
        Home::new("ignore\nin m1\nout begin\nout read\ngate drain\npartial 1048576\neof");
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.live.pending.is_empty());
    w.call(Call::Send {
        by: None,
        request: RequestId::from_u128(2),
        thread: T,
        account: AccountId(1),
        was: Prompt::default(),
        prompt: "x".repeat(1024 * 1024).into(),
    });
    let mut stop = home.greet(ClientMsg::Stop { if_idle: false });
    assert_eq!(stop.message(), ServerMsg::Stopping);
    until(WAIT, || {
        home.read("project/order").ends_with("term\n").then_some(())
    });
    home.gate("drain");
    stop.eof();
    home.wait();
    assert!(home.read("project/order").ends_with("term\neof\nend a\n"));
}

#[test]
fn force_escalates_and_closes_the_turn_immediately() {
    let mut home = Home::new("ignore\nin m1\nout begin\nout read\nout text\nout force\nhold");
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| text(t) == "force");
    let start = Instant::now();
    w.call(Call::Stop {
        thread: T,
        force: true,
    });
    assert_eq!(
        w.open(T).page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Stopped
    );
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(900));
        w.call(Call::Stop {
            thread: T,
            force: true,
        });
    }
    home.stop(true);
    assert!((1.9..3.).contains(&start.elapsed().as_secs_f32()));
    assert!(home.read("project/order").ends_with("term\n"));
}

#[test]
fn stop_waits_for_a_starting_daemon() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;

    let home = Home::new("");
    fs::create_dir(home.path("state")).unwrap();
    let lock = fs::File::create(home.path("state/lock")).unwrap();
    let socket = home.path("state/socket");
    // Not a real socket: a child that another test starts could keep that one alive.
    // To a Mac that is another error than when nobody answers.
    if cfg!(target_os = "linux") {
        home.write("state/socket", "stale");
    }
    for starts in [false, true] {
        lock.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut cmd = home.command();
        let waiter =
            std::thread::spawn(move || tx.send(cmd.arg("stop").status().unwrap()).unwrap());
        let early = rx.recv_timeout(Duration::from_millis(100));
        assert!(
            matches!(early, Err(mpsc::RecvTimeoutError::Timeout)),
            "{early:?} {}",
            home.read("log")
        );
        if starts {
            let _ = fs::remove_file(&socket);
            let listener = UnixListener::bind(&socket).unwrap();
            listener.set_nonblocking(true).unwrap();
            let (mut client, _) = until(WAIT, || listener.accept().ok());
            let mut line = String::new();
            BufReader::new(&client).read_line(&mut line).unwrap();
            assert_eq!(line.as_bytes(), encode(&ClientMsg::Stop { if_idle: false }));
            client.write_all(&encode(&ServerMsg::Stopping)).unwrap();
        }
        lock.unlock().unwrap();
        assert!(rx.recv_timeout(WAIT).unwrap().success());
        waiter.join().unwrap();
    }
}

#[test]
fn single_instance_permissions_greeting_and_idle_stop() {
    let mut home = Home::new("in m1\nout begin\nout read\ngate end\nout done\neof");
    fs::create_dir(home.path("state")).unwrap();
    fs::set_permissions(home.path("state"), fs::Permissions::from_mode(0o755)).unwrap();
    home.write("state/socket", "stale");
    let mut w = home.start();
    for (name, mode) in [
        ("state", 0o700),
        ("state/socket", 0o600),
        ("state/state.db", 0o600),
    ] {
        assert_eq!(
            fs::metadata(home.path(name)).unwrap().permissions().mode() & 0o777,
            mode
        );
    }
    assert!(home.command().arg("serve").status().unwrap().success());
    assert!(home.read("log").contains("already running"));
    let mut bad = home.greet(ClientMsg::Hello {
        proto: PROTO + 1,
        build: String::new(),
    });
    assert!(matches!(
        bad.message(),
        ServerMsg::Refused {
            proto: PROTO,
            running: 0,
            ..
        }
    ));
    bad.eof();
    w.start(&home);
    let mut stop = home.greet(ClientMsg::Stop { if_idle: true });
    assert!(matches!(
        stop.message(),
        ServerMsg::Refused { running: 1, .. }
    ));
    stop.eof();
    let said = |home: &Home| {
        let mut stop = home.command();
        stop.args(["stop", "--if-idle"]);
        let stop = stop.stderr(std::process::Stdio::piped()).output().unwrap();
        String::from_utf8(stop.stderr).unwrap()
    };
    assert_eq!(said(&home), "Error: Something runs in 1 thread\n");
    home.gate("end");
    w.ended();
    assert_eq!(said(&home), "");
    home.wait();
}

#[test]
fn account_scan_and_canonical_projects() {
    let mut home = Home::new("");
    let mut w = home.start();
    let Reply::Shell(s) = w.call(Call::Watch) else {
        panic!()
    };
    assert_eq!(s.accounts.len(), 2);
    let mut observer = home.window();
    for present in [false, true] {
        if present {
            fs::create_dir(home.path("b")).unwrap();
        } else {
            fs::remove_dir(home.path("b")).unwrap();
        }
        observer.call(Call::Watch);
        let ServerMsg::Account(a) = w.message() else {
            panic!()
        };
        assert_eq!(a.id, AccountId(2));
        assert_eq!(a.present, present);
    }
    let project = w.project(&home);
    symlink(home.path("project"), home.path("shortcut")).unwrap();
    assert_eq!(
        w.call(Call::AddProject {
            path: home.path("shortcut").display().to_string()
        }),
        Reply::Project(project)
    );
    let Reply::Shell(s) = w.call(Call::Watch) else {
        panic!()
    };
    assert_eq!(s.projects.len(), 1);
    assert_eq!(s.projects[0].name, "project");
    w.call(Call::RemoveProject { project });
    home.stop(true);
}

#[test]
fn bad_client_frames_are_dropped_without_logging_text() {
    let mut home = Home::new("");
    home.start();
    let mut bad = home.greet(ClientMsg::Call {
        id: 1,
        call: Call::Watch,
    });
    bad.eof();
    let mut oversized = encode(&ClientMsg::Call {
        id: 1,
        call: Call::Watch,
    });
    oversized.pop();
    oversized.resize(MAX_CALL_BYTES, b' ');
    oversized.push(b'\n');
    for line in [b"secret prompt\n".to_vec(), oversized] {
        let mut w = home.window();
        w.reader.get_mut().write_all(&line).unwrap();
        w.eof();
    }
    assert!(!home.read("log").contains("secret prompt"));
    assert!(home.read("log").contains("oversized line"));
    home.stop(false);
}

#[test]
fn folder_session_and_spawn_failures() {
    for (model, missing, program) in [
        (None, true, AGENT),
        (Some("missing"), false, AGENT),
        (None, false, "/no/such/agent"),
    ] {
        let mut home = Home::new("");
        let mut cmd = home.command();
        cmd.env("TEST_AGENT", program);
        let mut w = home.spawn(cmd);
        let project = w.project(&home);
        if missing {
            fs::remove_dir(home.path("project")).unwrap();
        }
        let mut config = config(1);
        config.model = model.map(String::from);
        w.call(Call::Start {
            request: RequestId::nil(),
            project,
            config,
            was: Prompt::default(),
            prompt: "test".into(),
            worktree: false,
            approach: None,
        });
        let t = w.ended();
        assert_eq!(t.live.pending[0].state, PendingState::NotSent);
        let outcome = &t.page.turns[0].end.as_ref().unwrap().outcome;
        match (missing, model) {
            (true, _) => assert!(matches!(outcome, Outcome::Failed(Failure::NoFolder { .. }))),
            (_, Some(_)) => assert!(matches!(
                outcome,
                Outcome::Failed(Failure::NoProgram { .. })
            )),
            _ => assert!(
                matches!(outcome,Outcome::Failed(Failure::Exited{code:None,signal:None,error}) if error.starts_with("/no/such/agent: "))
            ),
        }
        home.stop(true);
    }
}

#[test]
fn drains_stderr_and_delivers_stdout_before_exit() {
    let mut home = Home::new(&format!(
        "in m1\nerr {}\nraw secret prompt\nout begin\nout read\nout text\nout kept\nexit 17",
        "z".repeat(100_000)
    ));
    let mut w = home.start();
    w.start(&home);
    let t = w.ended();
    assert_eq!(text(&t), "kept");
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Failed(Failure::Exited {
            code: Some(17),
            signal: None,
            error: format!("{}\n", "z".repeat(2047))
        })
    );
    assert!(!home.read("log").contains("secret prompt"));
    home.stop(true);
}

#[test]
fn daemon_signals_are_orderly_stops() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let mut home = Home::new(
            "in m1\nout begin\nout read\nout text\nout keep\nin interrupt\nout done\neof",
        );
        let mut w = home.start();
        w.start(&home);
        let mut t = w.open(T);
        w.fold(&mut t, |t| text(t) == "keep");
        assert_eq!(unsafe { libc::kill(home.pid() as i32, signal) }, 0);
        home.wait();
        assert_eq!(
            home.read("project/order"),
            "start a\ninput\ninput\neof\nend a\n"
        );
        let t = home.start().open(T);
        assert_eq!(text(&t), "keep");
        assert_eq!(
            t.page.turns[0].end.as_ref().unwrap().outcome,
            Outcome::Failed(Failure::DaemonStopped)
        );
        home.stop(true);
    }
}

/// The end of the computer is one of these two: it tells the daemon, or it does not.
#[test]
#[cfg(target_os = "linux")]
fn an_agent_that_was_cut_goes_on_when_the_person_says_so() {
    let go_on = "Battlecruiser or the computer went down while you were working. Your turn was cut, and the commands that you had running ended with it. Check what is done, then go on from there. Answer in the language of this conversation.";
    let cut = |w: &mut Window| match w.call(Call::Watch) {
        Reply::Shell(shell) => shell.interrupted.into_iter().collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let mut home = Home::new(
            "in m1\nout begin\nout read\nout session\nout text\nout keep\nin interrupt\nout done\neof",
        );
        let mut w = home.start();
        w.start(&home);
        let mut t = w.open(T);
        w.fold(&mut t, |t| text(t) == "keep");
        assert!(cut(&mut w).is_empty());
        assert_eq!(unsafe { libc::kill(home.pid() as i32, signal) }, 0);
        match signal {
            libc::SIGTERM => home.wait(),
            _ => home.kill(),
        }
        home.write(
            "a/script",
            &format!("resume conversation\nin {go_on}\nout begin\nout read\nout text\nout more\nout done\neof"),
        );
        let mut w = home.start();
        assert_eq!(cut(&mut w), [T]);
        let go_on = Call::Resume {
            thread: T,
            go_on: true,
        };
        assert_eq!(w.call(go_on), Reply::Done);
        let t = w.ended();
        assert_eq!(text(&t), "more");
        assert_eq!(t.page.turns.len(), 2);
        assert!(cut(&mut w).is_empty());
        home.stop(true);
        assert!(cut(&mut home.start()).is_empty());
        home.stop(true);
    }
}

/// As when a window on a Mac starts it: the threads of the system that run its work block nearly all of them.
#[test]
fn signals_that_were_blocked_at_the_start_are_heard() {
    let mut home = Home::new("in m1\nout begin\nout read\nexit 17");
    let mut command = home.command();
    unsafe {
        command.pre_exec(|| {
            let mut all = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::sigprocmask(libc::SIG_SETMASK, &all, std::ptr::null_mut());
            Ok(())
        });
    }
    let mut w = home.spawn(command);
    w.start(&home);
    assert!(matches!(
        w.ended().page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Failed(Failure::Exited { code: Some(17), .. })
    ));
    assert_eq!(unsafe { libc::kill(home.pid() as i32, libc::SIGTERM) }, 0);
    home.wait();
}

#[test]
fn rejects_a_socket_path_over_the_unix_limit() {
    let home = Home::new("");
    let status = home
        .command()
        .env(home::HOME_VAR, home.path(&"x".repeat(105)))
        .arg("serve")
        .status()
        .unwrap();
    assert!(!status.success());
    let most = if cfg!(target_os = "macos") { 103 } else { 107 };
    assert!(home.read("log").contains(&format!("{most} bytes")));
}

#[test]
fn agent_stderr_goes_to_the_window_and_database_but_never_the_log() {
    let mut home = Home::new("in m1\nerr test-secret\nerr echoed m1\nerr could not start\nexit 1");
    let mut w = home.start();
    w.start(&home);
    let t = w.ended();
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Failed(Failure::Exited {
            code: Some(1),
            signal: None,
            error: "test-secret\nechoed m1\ncould not start\n".into()
        })
    );
    let log = home.read("log");
    assert!(
        log.lines()
            .any(|l| l == "Agent on thread 1 exited with code Some(1), signal None")
    );
    for line in ["test-secret", "echoed m1", "could not start"] {
        assert!(!log.contains(line));
    }
    home.stop(true);
    assert_eq!(home.start().open(T), t);
    home.stop(true);
}

#[test]
fn non_json_lines_reach_the_protocol() {
    let mut home = Home::new(
        "in m1\nout begin\nout read\nout text\nraw plain text\nout finish\nout done\neof",
    );
    let mut w = home.start();
    w.start(&home);
    assert_eq!(text(&w.ended()), "plain text");
    assert!(!home.read("log").contains("invalid JSON"));
    home.stop(true);
}

#[test]
#[cfg(target_os = "linux")]
fn a_full_log_does_not_stop_the_daemon_or_agent() {
    let mut home = Home::new("in m1\nout begin\nout read\nexit 1");
    let mut cmd = home.command();
    cmd.stderr(fs::File::options().write(true).open("/dev/full").unwrap());
    let mut w = home.spawn(cmd);
    w.start(&home);
    assert_eq!(w.ended().page.items.len(), 1);
    home.stop(true);
}

#[test]
fn auto_naming_and_highlights_update_and_survive_restart() {
    let mut home = Home::new(
        "in Add auto naming and highlights settings\nout begin\nout read\nout text\nout Implemented both.\nout finish\nout done\neof",
    );
    home.write(
        "a/brief_script",
        "out begin\nout text\nout {\"title\":\"Auto-naming and highlights\",\"highlight\":\"Implemented auto-naming and highlights settings\"}\nout finish\nout done\neof",
    );
    let mut w = home.start();
    assert!(matches!(w.call(Call::Watch), Reply::Shell(_)));
    let project = match w.call(Call::AddProject {
        path: home.path("project").to_str().unwrap().into(),
    }) {
        Reply::Project(id) => id,
        other => panic!("{other:?}"),
    };
    let reply = w.call(Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(1),
        was: Prompt::default(),
        prompt: "Add auto naming and highlights settings".into(),
        worktree: false,
        approach: None,
    });
    assert_eq!(reply, Reply::Thread(T));

    let mut named = None;
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if let ServerMsg::Thread(t) = w.message()
            && t.id == T
            && t.title == "Auto-naming and highlights"
            && !t.highlights.is_empty()
            // The first name comes while the turn still runs, and a daemon that works does not stop.
            && t.state == bc_proto::State::Idle
        {
            named = Some(t);
            break;
        }
    }
    let named = named.expect("thread was auto-named with a highlight");
    assert_eq!(
        named.highlights[0].text,
        "Implemented auto-naming and highlights settings"
    );

    home.stop(true);
    let mut w = home.start();
    let Reply::Shell(shell) = w.call(Call::Watch) else {
        panic!()
    };
    let stored = shell.threads.iter().find(|t| t.id == T).unwrap();
    assert_eq!(stored.title, "Auto-naming and highlights");
    assert_eq!(stored.highlights.len(), 1);
    assert_eq!(
        stored.highlights[0].text,
        "Implemented auto-naming and highlights settings"
    );
    home.stop(true);
}
