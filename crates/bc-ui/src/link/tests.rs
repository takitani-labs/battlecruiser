use super::*;
use std::io::{BufRead as _, BufReader as StdReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream as StdStream};

#[test]
fn systemd_gets_the_chrome_directory_only_when_set() {
    let exe = Path::new("/bin/battlecruiserd");
    for (chrome, expected) in [
        (None, None),
        (Some(""), None),
        (
            Some("/my Chrome"),
            Some("--setenv=BATTLECRUISER_CHROME=/my Chrome"),
        ),
    ] {
        let command = systemd_command(exe, Path::new("/data"), chrome.map(OsString::from));
        let args: Vec<_> = command.get_args().map(|s| s.to_str().unwrap()).collect();
        assert!(args.contains(&"--setenv=BATTLECRUISER_HOME=/data"));
        assert!(args.iter().any(|arg| arg.starts_with("--setenv=PATH=")));
        assert!(args.ends_with(&["/bin/battlecruiserd", "serve"]));
        let passed = args
            .into_iter()
            .find(|arg| arg.starts_with("--setenv=BATTLECRUISER_CHROME="));
        assert_eq!(passed, expected);
    }
}

/// Plays a daemon that makes way for no other, as before it could: it hangs up when somebody asks for that. `serve` gets
/// all other connections.
fn daemon(
    serve: impl Fn(usize, ClientMsg, StdStream) + Send + 'static,
) -> (tempfile::TempDir, PathBuf) {
    let nth = std::cell::Cell::new(0);
    newer_daemon(move |msg, stream| {
        if !matches!(msg, ClientMsg::HandOver { .. }) {
            serve(nth.replace(nth.get() + 1), msg, stream);
        }
    })
}

/// `serve` gets every connection with its first line already read.
fn newer_daemon(
    serve: impl Fn(ClientMsg, StdStream) + Send + 'static,
) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("socket");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            let mut line = String::new();
            StdReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            serve(serde_json::from_str(&line).unwrap(), stream);
        }
    });
    (dir, socket)
}

fn put(mut stream: &StdStream, msg: ServerMsg) {
    stream.write_all(&encode(&msg)).unwrap();
}

fn welcome(build: &str) -> ServerMsg {
    ServerMsg::Welcome {
        proto: PROTO,
        build: build.into(),
    }
}

fn refused(running: u32) -> ServerMsg {
    ServerMsg::Refused {
        proto: PROTO - 1,
        build: "theirs".into(),
        running,
    }
}

/// Runs the link until it has said this many things.
fn listen(socket: PathBuf, build: &str, count: usize, restart: Receiver<()>) -> Vec<String> {
    let mut daemon = beside(socket, "true");
    daemon.program.as_mut().unwrap().1 = build.into();
    daemon.asks = false;
    listen_to(daemon, count, restart)
}

fn listen_to(daemon: Daemon, count: usize, restart: Receiver<()>) -> Vec<String> {
    let (events, heard) = super::events();
    let link = run(daemon, events.clone(), events, restart);
    let mut out = Vec::new();
    let mut held = Vec::new();
    let hear = async {
        while out.len() < count {
            out.push(match heard.recv().await.unwrap() {
                Event::Met { log: Some(_), .. } => "stayed".into(),
                Event::Met { .. } => continue,
                Event::Up { send } => {
                    held.push(send);
                    "up".into()
                }
                Event::Message(msg) => format!("{msg:?}"),
                Event::Down(down) => format!("{down:?}"),
            });
        }
    };
    smol::block_on(future::or(link, hear));
    out
}

#[test]
fn a_lost_connection_comes_back() {
    let (_dir, socket) = daemon(|_, hello, stream| {
        assert_eq!(
            hello,
            ClientMsg::Hello {
                proto: PROTO,
                build: "ours".into()
            }
        );
        put(&stream, welcome("ours"));
        put(&stream, ServerMsg::ProjectGone(bc_proto::ProjectId(1)));
    });
    let heard = listen(socket, "ours", 5, bounded(1).1);
    let lost = r#"Lost("The daemon closed the connection.")"#;
    assert_eq!(
        heard,
        [
            "up",
            "ProjectGone(ProjectId(1))",
            lost,
            "up",
            "ProjectGone(ProjectId(1))"
        ]
    );
}

/// A daemon that makes way for another one, which it names. It greets with `first` before that and with `then` after it.
fn hands_over(
    first: ServerMsg,
    then: ServerMsg,
) -> (
    tempfile::TempDir,
    PathBuf,
    std::sync::mpsc::Receiver<String>,
) {
    let (tell, asked) = std::sync::mpsc::channel();
    let over = std::cell::Cell::new(false);
    let (dir, socket) = newer_daemon(move |msg, stream| match msg {
        ClientMsg::HandOver { program } if program.is_empty() => put(&stream, refused(2)),
        ClientMsg::HandOver { program } => {
            put(&stream, ServerMsg::Stopping);
            over.set(true);
            tell.send(program).unwrap();
        }
        ClientMsg::Hello { .. } if over.get() => put(&stream, then.clone()),
        ClientMsg::Hello { .. } => put(&stream, first.clone()),
        ClientMsg::Stop { if_idle } => {
            assert!(if_idle);
            put(&stream, refused(2));
        }
        ClientMsg::Call { .. } => panic!("nobody calls"),
    });
    (dir, socket, asked)
}

#[test]
fn ours_takes_over_from_a_busy_daemon_of_another_build_or_protocol() {
    for first in [welcome("theirs"), refused(2)] {
        let (_dir, socket, asked) = hands_over(first, welcome("ours"));
        assert_eq!(listen(socket, "ours", 1, bounded(1).1), ["up"]);
        let asked: Vec<_> = asked.try_iter().collect();
        assert_eq!(asked, [program("true").to_str().unwrap()]);
    }
}

#[test]
fn a_daemon_that_does_not_fit_this_window_takes_over_from_none() {
    // Of a build that has not written its window yet. That one works with the next daemon and this one does not.
    let (_dir, socket, asked) = hands_over(welcome("theirs"), refused(2));
    for asks in [true, false] {
        let mut half = beside(socket.clone(), "false");
        half.asks = asks;
        assert_eq!(listen_to(half, 1, bounded(1).1), ["up"]);
    }
    assert_eq!(asked.try_iter().count(), 0);

    // The other half is missing.
    let (_dir, socket, asked) = hands_over(refused(2), refused(2));
    let heard = listen_to(beside(socket, "false"), 1, bounded(1).1);
    assert_eq!(
        heard,
        [r#"Unreachable { why: "exit status: 1", log: None }"#]
    );
    assert_eq!(asked.try_iter().count(), 0);
}

#[test]
fn a_daemon_from_which_ours_cannot_take_over_is_asked_once() {
    let (_dir, socket, asked) = hands_over(welcome("theirs"), welcome("theirs"));
    let heard = listen(socket, "ours", 5, bounded(1).1);
    for up in [&heard[..2], &heard[3..]] {
        assert_eq!(up, ["stayed", "up"]);
    }
    assert_eq!(asked.try_iter().count(), 1);

    let (_dir, socket, asked) = hands_over(refused(2), refused(2));
    let busy = "OtherVersion { running: 2, backup: None }";
    assert_eq!(listen(socket, "ours", 1, bounded(1).1), [busy]);
    assert_eq!(asked.try_iter().count(), 1);
}

#[test]
fn an_upgrade_that_ours_takes_over_for_stops_nothing() {
    for first in [welcome("theirs"), refused(2)] {
        let (_dir, socket, asked) = hands_over(first, welcome("ours"));
        let (tell, restart) = bounded(1);
        tell.try_send(()).unwrap();
        let heard = listen_to(beside(socket, "echo"), 2, restart);
        assert_eq!(heard, [&*upgrade(0), "up"]);
        let asked: Vec<_> = asked.try_iter().collect();
        assert_eq!(asked, [program("echo").to_str().unwrap()]);
    }
}

#[test]
fn an_idle_daemon_of_another_build_is_replaced_once() {
    let stops = std::sync::Arc::new(std::sync::Mutex::new(0));
    let count = stops.clone();
    let (_dir, socket) = daemon(move |_, msg, stream| match msg {
        ClientMsg::Stop { if_idle } => {
            assert!(if_idle);
            *count.lock().unwrap() += 1;
            put(&stream, ServerMsg::Stopping);
        }
        // The next one is not ours either, as when two windows of different builds are open.
        _ => put(&stream, welcome("theirs")),
    });
    let heard = listen(socket, "ours", 3, bounded(1).1);
    assert_eq!(heard[0], "up");
    assert_eq!(heard[2], "up");
    assert_eq!(*stops.lock().unwrap(), 1);
}

#[test]
fn a_window_that_had_its_own_daemon_leaves_the_one_that_replaced_it_alone() {
    let (_dir, socket) = daemon(|nth, msg, stream| match msg {
        ClientMsg::Stop { .. } => panic!("it belongs to a newer window"),
        _ => put(&stream, welcome(if nth == 0 { "ours" } else { "theirs" })),
    });
    let heard = listen(socket, "ours", 5, bounded(1).1);
    assert_eq!([&heard[0], &heard[2], &heard[4]], ["up"; 3]);
}

#[test]
fn a_busy_daemon_of_another_build_stays() {
    let (_dir, socket) = daemon(|_, msg, stream| match msg {
        ClientMsg::Stop { .. } => put(&stream, refused(2)),
        _ => put(&stream, welcome("theirs")),
    });
    assert_eq!(listen(socket, "ours", 1, bounded(1).1), ["up"]);
}

#[test]
fn a_busy_daemon_of_another_protocol_stops_only_when_told() {
    let (tell, restart) = bounded(1);
    let old = std::sync::Mutex::new(true);
    let (_dir, socket) = daemon(move |_, msg, stream| match msg {
        ClientMsg::Stop { if_idle: true } => {
            put(&stream, refused(2));
            tell.try_send(()).unwrap();
        }
        ClientMsg::Stop { if_idle: false } => {
            *old.lock().unwrap() = false;
            put(&stream, ServerMsg::Stopping);
        }
        _ if *old.lock().unwrap() => put(&stream, refused(2)),
        _ => put(&stream, welcome("ours")),
    });
    assert_eq!(
        listen(socket, "ours", 2, restart),
        ["OtherVersion { running: 2, backup: None }", "up"]
    );
}

#[test]
fn a_second_click_cannot_restart_a_later_daemon() {
    let (tell, restart) = bounded(1);
    let (stops, received) = std::sync::mpsc::channel();
    let (_dir, socket) = daemon(move |n, msg, stream| {
        if let ClientMsg::Stop { if_idle } = msg {
            stops.send(if_idle).unwrap();
        }
        match n {
            0 => put(&stream, refused(2)),
            1 => {
                tell.try_send(()).unwrap();
                put(&stream, refused(2));
            }
            2 => {
                tell.try_send(()).unwrap();
                put(&stream, ServerMsg::Stopping);
            }
            3 => put(&stream, welcome("ours")),
            _ => put(&stream, refused(5)),
        }
    });
    let heard = listen(socket, "ours", 5, restart);
    assert_eq!(heard[0], "OtherVersion { running: 2, backup: None }");
    assert_eq!(heard[1], "up");
    assert_eq!(
        &heard[3..],
        ["OtherVersion { running: 5, backup: None }"; 2]
    );
    assert_eq!(
        received.try_iter().collect::<Vec<_>>(),
        [true, false, true, true]
    );
}

#[test]
fn a_newer_daemon_is_left_alone() {
    let (_dir, socket) = daemon(|_, msg, stream| match msg {
        ClientMsg::Stop { .. } => panic!("it belongs to a newer window"),
        _ => put(
            &stream,
            ServerMsg::Refused {
                proto: PROTO + 1,
                build: "newer".into(),
                running: 0,
            },
        ),
    });
    assert_eq!(listen(socket, "ours", 1, bounded(1).1), ["OldWindow"]);
}

#[test]
fn a_busy_daemon_of_another_protocol_goes_by_itself_when_its_threads_end() {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let (_dir, socket) = daemon(move |_, msg, stream| {
        let done = asked.load(std::sync::atomic::Ordering::Relaxed) > 0;
        match msg {
            ClientMsg::Stop { if_idle: true } => {
                asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                put(
                    &stream,
                    if done {
                        ServerMsg::Stopping
                    } else {
                        refused(1)
                    },
                );
            }
            ClientMsg::Stop { if_idle: false } => panic!("nobody asked for it"),
            _ if asked.load(std::sync::atomic::Ordering::Relaxed) > 1 => {
                put(&stream, welcome("ours"))
            }
            _ => put(&stream, refused(1)),
        }
    });
    let (_tell, restart) = bounded(1);
    assert_eq!(
        listen(socket, "ours", 2, restart),
        ["OtherVersion { running: 1, backup: None }", "up"]
    );
}

#[test]
fn the_error_a_daemon_ended_with_is_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("daemon.log");
    let log = Log::File(path.clone());
    assert_eq!(log.error(), None);
    let mut text = "é".repeat(4001) + "\nStopped battlecruiserd\nError: no space left\n\n";
    std::fs::write(&path, &text).unwrap();
    assert_eq!(log.error().unwrap(), "no space left");
    text.push_str("Starting battlecruiserd\nStopped battlecruiserd\n");
    std::fs::write(&path, &text).unwrap();
    assert_eq!(log.error(), None);
}

#[test]
fn a_daemon_that_ends_after_each_greeting_is_asked_less_and_less() {
    let (seen, count) = std::sync::mpsc::channel();
    let (_dir, socket) = daemon(move |_, _, stream| {
        seen.send(()).unwrap();
        put(&stream, welcome("ours"));
    });
    let (events, _heard) = super::events();
    let link = run(
        Daemon {
            socket,
            program: None,
            asks: true,
            remote: None,
        },
        events.clone(),
        events,
        bounded(1).1,
    );
    let end = async {
        smol::Timer::after(Duration::from_secs(2)).await;
    };
    smol::block_on(future::or(link, end));
    let count = count.try_iter().count();
    assert!((2..=10).contains(&count), "{count} connections in 2 s");
}

#[test]
fn remote_retries_back_off_without_slowing_local_reconnections() {
    let mut remote = Wait::new();
    let mut local = Wait::new();
    assert_eq!(remote.retry_delay(true), Duration::from_secs(1));
    assert_eq!(local.retry_delay(false), Duration::from_millis(20));
    for _ in 0..10 {
        remote.retry_delay(true);
        local.retry_delay(false);
    }
    assert_eq!(remote.retry_delay(true), Duration::from_secs(60));
    assert_eq!(local.retry_delay(false), Duration::from_secs(2));
}

#[test]
fn a_daemon_has_its_time_to_come_up() {
    let mut wait = Wait::new();
    assert!(wait.may_start());
    assert!(!wait.may_start());
}

#[test]
fn a_daemon_that_does_not_answer_is_named() {
    let held = std::sync::Mutex::new(Vec::new());
    let (_dir, socket) = daemon(move |_, _, stream| held.lock().unwrap().push(stream));
    assert_eq!(
        listen(socket, "ours", 1, bounded(1).1),
        [r#"Unreachable { why: "The daemon runs, but it does not answer.", log: None }"#]
    );
}

fn after_a_busy_daemon_of_another_version(restart_it: bool) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("socket");
    let (tell, restart) = bounded(1);
    let path = socket.clone();
    std::thread::spawn(move || {
        let ask = |listener: &UnixListener| {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            let mut reader = StdReader::new(stream.try_clone().unwrap());
            reader.read_line(&mut line).unwrap();
            (serde_json::from_str::<ClientMsg>(&line).unwrap(), stream)
        };
        let old = UnixListener::bind(&path).unwrap();
        let start = Instant::now();
        loop {
            let (msg, stream) = ask(&old);
            let late = start.elapsed() > PATIENCE;
            let ends = match msg {
                ClientMsg::Stop { if_idle } => !if_idle || late && !restart_it,
                _ => false,
            };
            if ends {
                std::fs::remove_file(&path).unwrap();
                put(&stream, ServerMsg::Stopping);
                break;
            }
            put(&stream, refused(2));
            if late && restart_it {
                let _ = tell.try_send(());
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        let new = UnixListener::bind(&path).unwrap();
        let (_, stream) = ask(&new);
        put(&stream, welcome("ours"));
        std::thread::sleep(PATIENCE);
    });
    let (events, heard) = super::events();
    let daemon = Daemon {
        socket,
        program: None,
        asks: true,
        remote: None,
    };
    let link = run(daemon, events.clone(), events, restart);
    let mut said = Vec::new();
    let hear = async {
        while let Event::Down(down) = heard.recv().await.unwrap() {
            said.push(format!("{down:?}"));
        }
    };
    smol::block_on(future::or(link, hear));
    said.dedup();
    assert_eq!(said, ["OtherVersion { running: 2, backup: None }"]);
}

#[test]
fn the_daemon_that_a_restart_brings_has_its_time() {
    after_a_busy_daemon_of_another_version(true);
}

#[test]
fn the_daemon_after_an_older_one_that_came_to_rest_has_its_time() {
    after_a_busy_daemon_of_another_version(false);
}

fn program(name: &str) -> PathBuf {
    let folders = ["/bin", "/usr/bin"].map(Path::new).into_iter();
    let program = folders.map(|folder| folder.join(name)).find(|p| p.exists());
    program.unwrap()
}

/// What the daemon beside the window says when it is asked whether it upgrades the data. `echo` says that it does and
/// leaves a copy with the name of what it was asked, `true` says nothing, and `false` cannot read it or does not fit.
fn beside(socket: PathBuf, says: &str) -> Daemon {
    Daemon {
        socket,
        program: Some((program(says), "ours".into())),
        asks: true,
        remote: None,
    }
}

fn upgrade(running: u32) -> String {
    format!(r#"OtherVersion {{ running: {running}, backup: Some("upgrades {PROTO}") }}"#)
}

/// An older daemon that runs so many threads. It says when it is told to stop.
fn older(
    proto: u32,
    running: u32,
) -> (tempfile::TempDir, PathBuf, std::sync::mpsc::Receiver<bool>) {
    let (stops, stopped) = std::sync::mpsc::channel();
    let gone = std::sync::Mutex::new(false);
    let (dir, socket) = daemon(move |_, msg, stream| {
        let mut gone = gone.lock().unwrap();
        let refused = ServerMsg::Refused {
            proto,
            build: "theirs".into(),
            running,
        };
        match msg {
            ClientMsg::Stop { if_idle } => {
                stops.send(if_idle).unwrap();
                *gone = !if_idle || running == 0;
                let answer = if *gone { ServerMsg::Stopping } else { refused };
                put(&stream, answer);
            }
            _ if *gone => put(&stream, welcome("ours")),
            ClientMsg::Hello { proto: asked, .. } if asked != proto => put(&stream, refused),
            _ => put(&stream, welcome("theirs")),
        }
    });
    (dir, socket, stopped)
}

#[test]
fn a_daemon_is_not_replaced_before_somebody_agrees_to_the_upgrade() {
    for proto in [PROTO, PROTO - 1] {
        let (_dir, socket, stopped) = older(proto, 0);
        let nobody = bounded(1);
        let heard = listen_to(beside(socket, "echo"), 2, nobody.1);
        assert_eq!(
            heard,
            [upgrade(0), upgrade(0)],
            "it asks for as long as nobody answers"
        );
        assert!(stopped.try_recv().is_err());

        let (_dir, socket, stopped) = older(proto, 0);
        let (tell, restart) = bounded(1);
        tell.try_send(()).unwrap();
        let heard = listen_to(beside(socket, "echo"), 2, restart);
        assert_eq!(heard, [&*upgrade(0), "up"]);
        assert_eq!(stopped.try_iter().collect::<Vec<_>>(), [true]);
    }
}

#[test]
fn nobody_is_asked_about_data_that_stays_as_it_is() {
    for proto in [PROTO, PROTO - 1] {
        let (_dir, socket, stopped) = older(proto, 0);
        let nobody = bounded(1);
        assert_eq!(listen_to(beside(socket, "true"), 1, nobody.1), ["up"]);
        assert_eq!(stopped.try_iter().collect::<Vec<_>>(), [true]);

        let (_dir, socket, _stopped) = older(proto, 0);
        let mut apart = beside(socket, "echo");
        apart.asks = false;
        assert_eq!(listen_to(apart, 1, bounded(1).1), ["up"]);
    }
}

#[test]
fn an_upgrade_that_stops_something_says_so_and_a_daemon_that_works_with_this_window_stays() {
    let (_dir, socket, stopped) = older(PROTO - 1, 2);
    let (tell, restart) = bounded(1);
    tell.try_send(()).unwrap();
    let heard = listen_to(beside(socket, "echo"), 2, restart);
    assert_eq!(heard, [&*upgrade(2), "up"]);
    assert_eq!(stopped.try_iter().collect::<Vec<_>>(), [false]);

    let (_dir, socket, stopped) = older(PROTO, 2);
    let nobody = bounded(1);
    assert_eq!(listen_to(beside(socket, "echo"), 1, nobody.1), ["up"]);
    assert!(stopped.try_recv().is_err());
}

#[test]
fn nothing_is_started_for_data_that_nobody_agreed_to_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("socket");
    let nobody = bounded(1);
    let heard = listen_to(beside(socket, "echo"), 1, nobody.1);
    assert_eq!(heard, [upgrade(0)]);
    // It says why nothing starts, and leaves a daemon that runs where it is.
    let socket = dir.path().join("socket");
    let heard = listen_to(beside(socket, "false"), 1, bounded(1).1);
    assert_eq!(
        heard,
        [r#"Unreachable { why: "exit status: 1", log: None }"#]
    );
    let (_dir, socket, stopped) = older(PROTO, 0);
    assert_eq!(listen_to(beside(socket, "false"), 1, bounded(1).1), ["up"]);
    assert!(stopped.try_recv().is_err());
}

#[test]
fn a_remote_window_only_greets_an_incompatible_daemon() {
    for proto in [PROTO - 1, PROTO + 1] {
        let (seen, messages) = std::sync::mpsc::channel();
        let (_dir, socket) = newer_daemon(move |msg, stream| {
            seen.send(msg).unwrap();
            put(
                &stream,
                ServerMsg::Refused {
                    proto,
                    build: "remote".into(),
                    running: 0,
                },
            );
        });
        let mut daemon = beside(socket, "true");
        daemon.remote = Some(Remote::Forwarded);
        let (events, heard) = events();
        let (restart, requests) = bounded(1);
        restart.try_send(()).unwrap();
        let link = run(daemon, events.clone(), events, requests);
        let check = async {
            assert!(
                matches!(heard.recv().await, Ok(Event::Down(Down::RemoteVersion { daemon })) if daemon == proto)
            );
            smol::Timer::after(Duration::from_millis(80)).await;
            assert!(heard.is_empty());
            assert_eq!(
                messages.try_iter().collect::<Vec<_>>(),
                [ClientMsg::Hello {
                    proto: PROTO,
                    build: String::new()
                }]
            );
            heard.close();
        };
        smol::block_on(future::zip(link, check));
    }
}

#[test]
fn a_remote_window_never_starts_a_missing_daemon() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir()?;
    let exe = dir.path().join("battlecruiserd");
    std::fs::write(&exe, "#!/bin/sh\ntouch \"$BATTLECRUISER_HOME/started\"\n")?;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700))?;
    let mut daemon = Daemon::forwarded(dir.path().join("socket"));
    daemon.program = Some((exe, "ours".into()));
    let (events, heard) = events();
    let link = run(daemon, events.clone(), events, bounded(1).1);
    let check = async {
        assert!(matches!(
            heard.recv().await,
            Ok(Event::Down(Down::Unreachable { log: None, .. }))
        ));
        heard.close();
    };
    smol::block_on(future::or(link, check));
    assert!(!dir.path().join("started").exists());
    Ok(())
}

#[test]
fn machines_probe_only_requests_load_after_a_compatible_greeting() {
    use bc_proto::machines::Load;
    let load = Load {
        cpus: 4,
        busy: 20.,
        available: 100,
        total: 200,
    };
    let (_dir, socket) = daemon(move |_, msg, stream| {
        assert!(matches!(msg, ClientMsg::Hello { proto: PROTO, .. }));
        put(&stream, welcome("other build"));
        let mut line = String::new();
        StdReader::new(&stream).read_line(&mut line).unwrap();
        let ClientMsg::Call {
            id,
            call: bc_proto::Call::MachineLoad,
        } = serde_json::from_str(&line).unwrap()
        else {
            panic!("expected only a load request")
        };
        put(
            &stream,
            ServerMsg::Reply {
                id,
                result: Ok(Reply::MachineLoad(load)),
            },
        );
    });
    assert_eq!(
        smol::block_on(Daemon::forwarded(socket).probe()).unwrap(),
        load
    );
    let (_dir, socket) = daemon(|_, _, stream| put(&stream, refused(0)));
    let error = smol::block_on(Daemon::forwarded(socket).probe()).unwrap_err();
    assert!(error.to_string().contains("incompatible"));
}
