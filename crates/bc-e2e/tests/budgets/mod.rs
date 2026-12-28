use super::*;
use rusqlite::{Connection, params};
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::ffi::OsStringExt;

fn pressure() -> String {
    fs::read_to_string("/proc/pressure/cpu")
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .into()
}

#[test]
fn a_window_can_open_one_turn_larger_than_the_queue_limit() {
    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    let mut w = home.start();
    w.start(&home);
    w.ended();
    home.stop(true);
    let large = Content::Text("x".repeat(2 * MAX_CALL_BYTES + 1));
    Connection::open(home.path("state/state.db"))
        .unwrap()
        .execute(
            "UPDATE items SET content=?",
            [serde_json::to_string(&large).unwrap()],
        )
        .unwrap();
    let mut w = home.start();
    assert_eq!(w.open(T).page.items[0].content, large);
    home.stop(true);
}

#[test]
fn unresponsive_window_does_not_delay_a_reader() {
    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    let mut fast = home.start();
    fast.start(&home);
    fast.ended();
    let mut slow = home.window();
    slow.call(Call::Watch);
    fast.call(Call::Watch);
    let start = Instant::now();
    for i in 0..80 {
        let title = format!("{i}{}", "a".repeat(1024 * 1024));
        fast.request(Call::Rename {
            thread: T,
            title: title.clone(),
        });
        let ServerMsg::Thread(thread) = fast.message() else {
            panic!()
        };
        assert_eq!(thread.title, title);
        assert!(matches!(
            fast.message(),
            ServerMsg::Reply {
                result: Ok(Reply::Done),
                ..
            }
        ));
    }
    assert!(start.elapsed() < WAIT);
    let mut received = vec![];
    slow.reader.read_to_end(&mut received).unwrap();
    assert!(received.len() < 1024 * 1024);
    assert!(home.read("log").contains("Dropped client"));
    assert_eq!(fast.call(Call::Close { thread: T }), Reply::Done);
    home.stop(true);
}

fn disk(home: &Home) -> u64 {
    ["state/state.db", "state/state.db-wal"]
        .iter()
        .map(|name| fs::metadata(home.path(name)).map_or(0, |m| m.len()))
        .sum()
}

/// The most memory that it had.
#[cfg(target_os = "linux")]
fn peak(pid: u32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let peak = peak.unwrap().split_whitespace().next().unwrap();
    peak.parse::<u64>().unwrap() * 1024
}

/// A Mac tells only what it has now.
#[cfg(target_os = "macos")]
fn peak(pid: u32) -> u64 {
    kilobytes(pid) * 1024
}

#[test]
fn ten_thousand_small_appends() {
    let word = "word and a space ";
    let mut home = Home::new(&format!(
        "in m1\nout begin\nout read\nout text\nout _\ngate go\nrepeat 10000 {word}\ngate finish\nout finish\nout done\neof"
    ));
    let mut w = home.start();
    w.start(&home);
    let mut t = w.open(T);
    w.fold(&mut t, |t| text(t) == "_");
    let disk_before = disk(&home);
    let log_before = home.read("log");
    home.gate("go");
    let expected = format!("_{}", word.repeat(10000));
    w.fold(&mut t, |t| text(t) == expected);
    assert_eq!(t.page.items.last().unwrap().status, Status::Running);
    home.gate("finish");
    w.fold(&mut t, |t| t.live.activity == Activity::Resting);
    let bytes = text(&t).len() as u64;
    assert_eq!(text(&t), expected);
    let growth = disk(&home).saturating_sub(disk_before);
    let peak = peak(home.pid());
    eprintln!(
        "10000 appends, {bytes} text bytes, {growth} database and WAL bytes, {peak} peak RSS bytes, {}",
        pressure()
    );
    let log = home.read("log");
    let mut new = log[log_before.len()..].lines();
    // The daemon says so when a busy machine holds it up.
    assert!(new.all(|l| l.starts_with("Slow batch")), "{log}");
    assert!(growth < bytes * 3 / 2 + 100_000);
    assert!(peak < 30_000_000);
    home.stop(true);
}

#[test]
fn all_folders_and_links() {
    let mut home = Home::new("");
    fs::create_dir(home.path(".codex")).unwrap();
    home.write(".codex/auth.json", "{}");
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CODEX", env!("CARGO_BIN_EXE_fake-codex"));
    let mut w = home.spawn(cmd);
    let base = home.path("project");
    for i in 0..10000 {
        fs::create_dir(base.join(i.to_string())).unwrap();
    }
    let path = base.display().to_string();
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        let Reply::Folder(f) = w.call(Call::ListFolder { path: path.clone() }) else {
            panic!()
        };
        best = best.min(start.elapsed());
        assert_eq!(f.folders.len(), 10000);
        let mut found = f
            .folders
            .iter()
            .map(|e| e.name.parse::<u32>().unwrap())
            .collect::<Vec<_>>();
        found.sort_unstable();
        assert!(found.into_iter().eq(0..10_000));
    }
    eprintln!("10000 folders over socket {best:?}, {}", pressure());
    assert!(best < Duration::from_millis(100));
    symlink("0", base.join("link")).unwrap();
    symlink("nowhere", base.join("broken")).unwrap();
    home.write("project/file", "file");
    symlink("file", base.join("to-file")).unwrap();
    // The disk of a Mac takes only names in Unicode.
    let garbled = cfg!(target_os = "linux");
    if garbled {
        fs::create_dir(base.join(OsString::from_vec(vec![0xff]))).unwrap();
    }
    fs::create_dir(base.join("2/.git")).unwrap();
    // A worktree has a file there.
    fs::write(base.join("3/.git"), "gitdir: elsewhere").unwrap();
    fs::set_permissions(base.join("1"), fs::Permissions::from_mode(0o000)).unwrap();
    let Reply::Folder(f) = w.call(Call::ListFolder { path: path.clone() }) else {
        panic!()
    };
    assert_eq!(f.folders.len(), 10002 + usize::from(garbled));
    for name in ["link", "broken"] {
        assert!(f.folders.iter().any(|e| e.name == name && e.link));
    }
    assert_eq!(f.folders.iter().any(|e| e.garbled), garbled);
    let repos = f.folders.iter().filter(|e| e.repo);
    let mut repos: Vec<_> = repos.map(|e| e.name.as_str()).collect();
    repos.sort_unstable();
    assert_eq!(repos, ["2", "3"]);
    assert!(!f.repo);
    assert!(f.folders.iter().any(|e| e.name == "1"));
    for (path, code) in [
        (format!("{path}/file"), ErrorCode::NotAFolder),
        (format!("{path}/1"), ErrorCode::Denied),
        (format!("{path}/broken"), ErrorCode::NotFound),
        ("relative".into(), ErrorCode::NotFound),
    ] {
        assert_eq!(w.result(Call::ListFolder { path }).unwrap_err().code, code);
    }
    fs::set_permissions(base.join("1"), fs::Permissions::from_mode(0o700)).unwrap();

    // Where an agent worked comes with all repositories beside it.
    let session = format!("{{\"payload\":{{\"cwd\":\"{path}/2\"}}}}");
    fs::create_dir_all(home.path(".codex/sessions/2026/12/24")).unwrap();
    home.write(".codex/sessions/2026/12/24/a.jsonl", &session);
    fs::create_dir(base.join("4/.git")).unwrap();
    let Reply::Recent(found) = w.call(Call::Recent) else {
        panic!()
    };
    let found: Vec<_> = found
        .iter()
        .map(|r| r.path.rsplit_once('/').unwrap())
        .collect();
    assert_eq!(found, [(path.as_str(), "2"), (path.as_str(), "4")]);
    home.stop(true);
}

#[test]
fn thousand_threads_fifty_items_each() {
    let mut home = Home::new("");
    let project = home.start().project(&home);
    home.stop(true);
    let mut db = Connection::open(home.path("state/state.db")).unwrap();
    let tx = db.transaction().unwrap();
    {
        let mut thread=tx.prepare("INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(?,?,?,'An existing conversation',1,'\"idle\"',1,1,0)").unwrap();
        let mut turn = tx
            .prepare("INSERT INTO turns VALUES(?,?,1,0,1,2,'\"completed\"')")
            .unwrap();
        let mut item = tx
            .prepare(
                "INSERT INTO items(id,thread,turn,at,ended,status,content,parts)
            VALUES(?,?,?,1,2,'\"done\"',?,'[]')",
            )
            .unwrap();
        let content = serde_json::to_string(&Content::Text("text ".repeat(200))).unwrap();
        let cwd = home.path("project").display().to_string();
        for n in 0..1000 {
            let id = n * 52 + 1;
            thread.execute(params![id, project.0, cwd]).unwrap();
            turn.execute(params![id + 1, id]).unwrap();
            for k in 2..52 {
                item.execute(params![id + k, id, id + 1, content]).unwrap();
            }
        }
    }
    tx.execute("UPDATE ids SET reserved=52000", []).unwrap();
    tx.commit().unwrap();
    drop(db);
    let mut best = [Duration::MAX; 3];
    for _ in 0..5 {
        let start = Instant::now();
        let mut w = home.start();
        let startup = start.elapsed();
        let start = Instant::now();
        let Reply::Shell(shell) = w.call(Call::Watch) else {
            panic!()
        };
        let watch = start.elapsed();
        assert_eq!(shell.threads.len(), 1000);
        let start = Instant::now();
        let t = w.open(T);
        let open = start.elapsed();
        assert_eq!(t.page.items.len(), 50);
        for (slot, sample) in best.iter_mut().zip([startup, watch, open]) {
            *slot = (*slot).min(sample);
        }
        home.stop(true);
    }
    eprintln!(
        "1000 x 50, launch + Hello, Watch, Open {best:?}, {}",
        pressure()
    );
    if !cfg!(debug_assertions) {
        assert!(best[0] < Duration::from_millis(200));
        assert!(best[1] < Duration::from_millis(20));
        assert!(best[2] < Duration::from_millis(20));
    }
}
