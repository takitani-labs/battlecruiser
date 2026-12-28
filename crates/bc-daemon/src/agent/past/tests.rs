use super::*;
use bc_engine::Batch;
use std::{fs, path::Path, thread};

struct Script;
impl Teller for Script {
    fn open(&mut self) -> Vec<String> {
        vec!["open".into()]
    }
    fn line(&mut self, line: &[u8], _: Millis) -> io::Result<Batch> {
        let mut batch = Batch::default();
        match line {
            b"event" => batch.events.push((0, Event::Working)),
            b"end" => batch.done = true,
            b"fail" => return Err(io::Error::other("agent failed")),
            _ => {}
        }
        Ok(batch)
    }
}

fn launch(folder: &Path, script: &str) -> Launch {
    Launch {
        program: "/bin/sh".into(),
        cwd: folder.into(),
        args: vec![
            "-c".into(),
            format!("read first; test \"$first\" = open || exit 7; {script}").into(),
        ],
        env: vec![],
    }
}

fn read(folder: &Path, script: &str) -> (watch::Sender<bool>, Reader, u32) {
    let (tx, rx) = watch::channel(false);
    let reader = Reader::new(
        launch(folder, script),
        Box::new(Script),
        rx,
        Duration::from_millis(1000),
        Duration::from_millis(500),
        1024,
    )
    .unwrap();
    let pid = reader.child.id().unwrap();
    (tx, reader, pid)
}

fn gone(pid: u32) {
    assert_ne!(
        unsafe { libc::kill(pid as i32, 0) },
        0,
        "still there: {pid}"
    );
}

#[tokio::test]
async fn errors_end_and_reap_the_agent() {
    tokio::task::spawn_blocking(|| {
        let folder = tempfile::tempdir().unwrap();
        for (script, why) in [
            ("exit 4", "exit status: 4"),
            (
                "head -c 1000000 /dev/zero >&2; printf '\\nreason\\n\\n' >&2; exit 5",
                "reason",
            ),
            ("head -c 2048 /dev/zero; sleep 10", "too long"),
            ("echo fail; sleep 10", "agent failed"),
            ("exec sleep 10", "said nothing"),
        ] {
            let (_tx, mut reader, pid) = read(folder.path(), script);
            let error = reader.next().unwrap().unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
            assert!(reader.tail.len() <= 2048);
            assert!(reader.next().is_none());
            gone(pid);
        }
        let mut launch = launch(folder.path(), "");
        launch.program = folder.path().join("gone");
        let err = start(launch, Box::new(Script), watch::channel(false).1)
            .err()
            .unwrap();
        assert!(err.to_string().contains("gone:"));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn reads_stderr_until_the_answer_and_then_lets_the_agent_end() {
    tokio::task::spawn_blocking(|| {
        let folder = tempfile::tempdir().unwrap();
        let script = "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do sleep .3; echo activity >&2; done
                    echo end; read next || echo closed > done; head -c 1000000 /dev/zero; echo last >&2";
        let (_tx, mut reader, pid) = read(folder.path(), script);
        reader.quiet = Duration::from_secs(3);
        assert!(reader.next().is_none());
        // It ends by itself, however busy the machine is.
        reader.grace = Duration::from_secs(20);
        reader.finish();
        assert!(folder.path().join("done").exists());
        assert!(reader.tail.ends_with(b"last\n"));
        drop(reader);
        gone(pid);
    }).await.unwrap();
}

#[tokio::test]
async fn waits_for_room_without_reading_or_timing_out() {
    tokio::task::spawn_blocking(|| {
        // The timers of the runtime go on meanwhile.
        let pause = || {
            let until = Instant::now() + Duration::from_millis(1200);
            Handle::current().block_on(sleep_until(until));
        };
        let folder = tempfile::tempdir().unwrap();
        let script = "echo event; yes ignored | head -c 2000000; echo; touch sent; echo end";
        let (_tx, mut reader, pid) = read(folder.path(), script);
        assert!(reader.next().unwrap().is_ok());
        pause();
        assert!(!folder.path().join("sent").exists());
        // It ends before all of it is read, however busy the machine is.
        reader.grace = Duration::from_secs(20);
        assert!(reader.next().is_none());
        assert!(folder.path().join("sent").exists());
        drop(reader);
        gone(pid);
        // Also when the agent is over.
        let (_tx, mut reader, pid) = read(folder.path(), "echo event; echo event; echo end");
        for _ in 0..2 {
            assert!(reader.next().unwrap().is_ok());
            pause();
        }
        assert!(reader.next().is_none());
        drop(reader);
        gone(pid);
    })
    .await
    .unwrap();
}

fn helper_gone(folder: &Path, start: Instant) {
    let child = fs::read_to_string(folder.join("child"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    while bc_engine::system::started(child).is_some() && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(bc_engine::system::started(child).is_none());
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn helpers_cannot_keep_the_reader_waiting_after_the_agent_exits() {
    tokio::task::spawn_blocking(|| {
        let folder = tempfile::tempdir().unwrap();
        for (helper, why) in [
            ("(while :; do echo busy >&2; sleep .05; done)", "busy"),
            (
                "sleep 30",
                "The agent ended before answering (exit status: 3).",
            ),
        ] {
            let script = format!("{helper} & echo $! > child; exit 3");
            let start = Instant::now();
            let (_tx, mut reader, pid) = read(folder.path(), &script);
            reader.quiet = Duration::from_secs(20);
            let error = reader.next().unwrap().unwrap_err();
            assert_eq!(error.to_string(), why);
            gone(pid);
            helper_gone(folder.path(), start);
        }
    })
    .await
    .unwrap();
}

/// A Mac has no `setsid`.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn kills_on_drop_on_shutdown_and_after_grace() {
    tokio::task::spawn_blocking(|| {
        let folder = tempfile::tempdir().unwrap();
        for how in ["drop", "stop", "end", "stop after the end"] {
            let start = Instant::now();
            let word = how.rsplit(' ').next().unwrap_or_default();
            let script =
                format!("setsid sleep 20 & echo $! > child; echo event; echo {word}; wait");
            let (tx, mut reader, pid) = read(folder.path(), &script);
            assert!(reader.next().unwrap().is_ok());
            match how {
                "stop" => {
                    tx.send(true).unwrap();
                    assert!(reader.next().unwrap().is_err());
                }
                "end" => {
                    assert!(reader.next().is_none());
                    // It tells all of it before it is over.
                    assert!(bc_engine::system::started(pid as i32).is_some());
                    drop(reader);
                }
                "stop after the end" => {
                    assert!(reader.next().is_none());
                    reader.grace = Duration::from_secs(20);
                    tx.send(true).unwrap();
                    drop(reader);
                }
                _ => drop(reader),
            }
            gone(pid);
            helper_gone(folder.path(), start);
        }
    })
    .await
    .unwrap();
}
