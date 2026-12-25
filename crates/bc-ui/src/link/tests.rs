use super::*;
use std::io::{BufRead as _, BufReader as StdReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream as StdStream};

/// Plays the daemon: `serve` gets every connection with its first line already read.
fn daemon(
    serve: impl Fn(usize, ClientMsg, StdStream) + Send + 'static,
) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("socket");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for (nth, stream) in listener.incoming().enumerate() {
            let stream = stream.unwrap();
            let mut line = String::new();
            StdReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            serve(nth, serde_json::from_str(&line).unwrap(), stream);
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
    let (events, heard) = super::events();
    // The program is never started here: every daemon of these tests listens.
    let program = Some((PathBuf::from("/nowhere/battlecruiserd"), build.to_string()));
    let link = run(Daemon { socket, program }, events.clone(), events, restart);
    let mut out = Vec::new();
    let mut held = Vec::new();
    let hear = async {
        while out.len() < count {
            out.push(match heard.recv().await.unwrap() {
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
        ["OtherVersion { running: 2 }", "up"]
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
    assert_eq!(heard[0], "OtherVersion { running: 2 }");
    assert_eq!(heard[1], "up");
    assert_eq!(&heard[3..], ["OtherVersion { running: 5 }"; 2]);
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
        ["OtherVersion { running: 1 }", "up"]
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
fn a_daemon_has_its_time_to_come_up() {
    let mut wait = Wait::new();
    assert!(wait.may_start());
    let none = Path::new("/nowhere/battlecruiserd");
    smol::block_on(wait.start(none, none));
    assert_eq!(wait.failure, None);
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
    let program = None;
    let link = run(Daemon { socket, program }, events.clone(), events, restart);
    let mut said = Vec::new();
    let hear = async {
        while let Event::Down(down) = heard.recv().await.unwrap() {
            said.push(format!("{down:?}"));
        }
    };
    smol::block_on(future::or(link, hear));
    said.dedup();
    assert_eq!(said, ["OtherVersion { running: 2 }"]);
}

#[test]
fn the_daemon_that_a_restart_brings_has_its_time() {
    after_a_busy_daemon_of_another_version(true);
}

#[test]
fn the_daemon_after_an_older_one_that_came_to_rest_has_its_time() {
    after_a_busy_daemon_of_another_version(false);
}
