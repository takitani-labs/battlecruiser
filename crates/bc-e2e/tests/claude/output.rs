//! What a command prints that Claude left running.

use super::*;
use std::fs::File;
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::fd::{AsRawFd as _, FromRawFd as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

/// Tells how often a file was opened.
pub struct Opened(File);

impl Opened {
    pub fn new(path: &std::path::Path) -> Self {
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        let events = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        assert!(events >= 0);
        let events = unsafe { File::from_raw_fd(events) };
        let watch =
            unsafe { libc::inotify_add_watch(events.as_raw_fd(), path.as_ptr(), libc::IN_OPEN) };
        assert!(watch >= 0);
        Self(events)
    }

    /// Since the last time.
    pub fn count(&mut self) -> usize {
        let mut events = [0; 4096];
        match self.0.read(&mut events) {
            // No event of a file itself has a name.
            Ok(len) => len / size_of::<libc::inotify_event>(),
            Err(error) if error.kind() == ErrorKind::WouldBlock => 0,
            Err(error) => panic!("{error}"),
        }
    }
}

/// The path of the only output that a recording names, somewhere under `home`, with this in it.
pub fn printed(home: &Home, fixture: &str, text: &str) -> PathBuf {
    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../bc-engine-claude/tests/fixtures"
    );
    let recording = fs::read_to_string(format!("{fixtures}/{fixture}.ndjson")).unwrap();
    let named = recording.split('"').find(|word| word.ends_with(".output"));
    let place = named
        .unwrap()
        .strip_prefix("/tmp/claude-1000/-home-dev-demo/");
    let path = home.path("tasks").join(place.unwrap());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    home.write(
        &format!("{WORK}/tasks"),
        &home.path("tasks").display().to_string(),
    );
    path
}

pub fn work(w: &mut Window, ready: impl Fn(&Subagent) -> bool) -> Subagent {
    let mut t = w.open(T);
    w.fold(&mut t, |t| t.subagents.iter().any(&ready));
    t.subagents.into_iter().find(ready).unwrap()
}

/// Claude names the file of a program a moment after it says that the program runs.
pub fn writes_into(w: &mut Window, entry: &Subagent, path: &std::path::Path) {
    until(WAIT, || {
        let t = w.open(entry.thread());
        let named = t.page.items.first().and_then(Item::in_file);
        let named = named.and_then(|(_, part)| part.file.as_deref());
        (named == path.to_str()).then_some(())
    });
}

/// Where the program of a call that Claude waits for writes, with this in it. Claude's `TMPDIR` is the folder of `home`.
pub fn writing(home: &Home, place: &str, text: &str) -> PathBuf {
    let person = unsafe { libc::getuid() };
    let path = home.path(&format!("claude-{person}/-home-dev-demo/{place}.output"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

pub fn launch_with_folder(home: &mut Home) -> Window {
    let mut cmd = home.command();
    cmd.env("BATTLECRUISER_CLAUDE", CLAUDE)
        .env("TMPDIR", home.root.path());
    home.spawn(cmd)
}

/// A command that Claude waits for in a folder below its own, and that prints. The daemon has the file.
pub fn counting() -> (Home, Window, ItemId, PathBuf) {
    let mut home = accounts("command_stopped", "resume_other_account");
    let place = "e9b2c260-1dcd-4f48-ba8e-8707de25f38d/tasks/bq8f9kmmh";
    let path = writing(&home, place, "line 1\n");
    let mut w = launch_with_folder(&mut home);
    w.start(&home);
    w.ended();
    w.call(send(2, 1));
    let mut t = w.open(T);
    let call = |t: &Transcript| t.page.items.iter().find(|i| i.prints().is_some()).cloned();
    w.fold(&mut t, |t| call(t).is_some());
    let files = format!("/proc/{}/fd", home.pid());
    until(WAIT, || {
        let mut files = fs::read_dir(&files).unwrap().flatten();
        let is_open = files.any(|fd| fs::read_link(fd.path()).is_ok_and(|open| open == path));
        is_open.then_some(())
    });
    (home, w, call(&t).unwrap().id, path)
}

/// Stops the command, and has what is kept of its output.
pub fn stopped(w: &mut Window, item: ItemId) -> Result<Reply, CallError> {
    w.call(Call::Stop {
        thread: T,
        force: false,
    });
    let mut t = w.open(T);
    let call = |t: &Transcript| t.page.items.iter().find(|i| i.id == item).cloned().unwrap();
    w.fold(&mut t, |t| call(t).parts[1].bytes > 0);
    assert_eq!(call(&t).status, Status::Stopped);
    w.result(Call::Body { item, part: 1 })
}

pub fn news(w: &mut Window) -> Printed {
    loop {
        if let ServerMsg::Printed(news) = w.message() {
            return news;
        }
    }
}

pub fn output(w: &mut Window, entry: &Subagent) -> Result<Reply, CallError> {
    let t = w.open(entry.thread());
    let (part, _) = t.page.items[0].in_file().unwrap();
    let item = entry.id;
    w.result(Call::Body { item, part })
}

#[test]
fn what_a_command_prints_is_followed_and_kept_when_the_daemon_is_killed() {
    let mut home = accounts("background_survives_interrupt", "resume_other_account");
    let path = printed(&home, "background_survives_interrupt", "one\n");
    let mut opened = Opened::new(&path);
    let mut w = launch(&mut home);
    w.start(&home);
    let entry = work(&mut w, |s| s.status == Status::Running);
    let sort = entry.work.as_ref().map(|work| &work.sort);
    assert_eq!(sort, Some(&Sort::Command));
    writes_into(&mut w, &entry, &path);
    let append = |text: &str| {
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(text.as_bytes()).unwrap();
    };
    append("two\n");
    assert_eq!(opened.count(), 1, "the one of this test");

    let whole = Follow {
        item: entry.id,
        whole: true,
    };
    let last = Follow {
        whole: false,
        ..whole
    };
    assert_eq!(w.call(Call::Follow(whole)), Reply::Done);
    let first = news(&mut w);
    assert_eq!(
        (&*first.text, first.keep, first.before),
        ("one\ntwo\n", 0, 0)
    );
    let mut other = home.window();
    assert_eq!(other.call(Call::Follow(last)), Reply::Done);
    assert_eq!(news(&mut other).text, "two");
    append("three\n");
    let next = news(&mut w);
    assert_eq!((&*next.text, next.keep), ("three\n", 8));
    let mut line = "two".to_owned();
    assert!(news(&mut other).apply(&mut line));
    assert_eq!(line, "three");
    // No path that a client names is read, and this has none.
    let nothing = Follow {
        item: ItemId(entry.id.0 + 1000),
        whole: true,
    };
    assert_eq!(w.call(Call::Follow(nothing)), Reply::Done);

    home.kill();
    let mut w = launch(&mut home);
    let entry = work(&mut w, |s| !s.line.is_empty());
    assert_eq!((entry.status, &*entry.line), (Status::Stopped, "three"));
    let all = Ok(Reply::Body("one\ntwo\nthree\n".into()));
    assert_eq!(output(&mut w, &entry), all);
    fs::remove_file(&path).unwrap();
    home.stop(false);
    let mut w = launch(&mut home);
    assert_eq!(output(&mut w, &entry), all);
    home.stop(false);
}

#[test]
fn the_end_of_a_command_says_how_it_went_and_what_was_last() {
    for (fixture, text, status, note) in [
        (
            "background_command",
            "a\nb\n\n[exited with code 0]\n",
            Status::Done,
            "",
        ),
        (
            "background_command_fails",
            "a\nb\n\n[exited with code 3]\n",
            Status::Failed,
            "exit 3",
        ),
    ] {
        let mut home = accounts(fixture, "resume_other_account");
        printed(&home, fixture, text);
        let mut w = launch(&mut home);
        w.start(&home);
        let entry = work(&mut w, |s| !s.line.is_empty());
        let work = entry.work.as_ref().unwrap();
        assert_eq!(
            (entry.status, &*work.note, &*entry.line),
            (status, note, "b"),
            "{fixture}"
        );
        let Ok(Reply::Body(kept)) = output(&mut w, &entry) else {
            panic!()
        };
        assert_eq!(kept.trim_end(), "a\nb");
        home.stop(false);
    }
}

#[test]
fn a_command_whose_file_is_gone_says_so() {
    let mut home = accounts("background_command", "resume_other_account");
    let path = printed(&home, "background_command", "");
    fs::remove_file(&path).unwrap();
    let mut w = launch(&mut home);
    w.start(&home);
    let entry = work(&mut w, |s| s.status == Status::Done);
    let said = until(WAIT, || {
        let said = output(&mut w, &entry).unwrap_err().message;
        said.starts_with("The output is lost").then_some(said)
    });
    assert_eq!(
        said,
        format!("The output is lost. It was in {}", path.display())
    );
    home.stop(false);
}

#[test]
fn what_a_stopped_command_printed_is_kept_although_claude_deletes_it() {
    let (mut home, mut w, item, path) = counting();
    let mut file = File::options().append(true).open(&path).unwrap();
    file.write_all(b"line 2\n").unwrap();
    let deleted = format!("{} (deleted)", path.display());
    fs::remove_file(path).unwrap();
    assert_eq!(open_files(&home, &deleted), 1);
    let kept = stopped(&mut w, item);
    assert_eq!(kept, Ok(Reply::Body("line 1\nline 2\n".into())));
    until(WAIT, || (open_files(&home, &deleted) == 0).then_some(()));
    home.stop(false);
}
