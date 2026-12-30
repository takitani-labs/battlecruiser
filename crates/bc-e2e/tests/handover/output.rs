//! What a command prints while one daemon makes way for the next.

use super::*;
use crate::claude::output::*;
use crate::claude::{WORK, accounts, launch};
use bc_ui::link::Daemon;
use bc_ui::output::Output;
use bc_ui::store::Store;
use gpui::{AppContext as _, Entity, TestAppContext};
use std::fs::File;
use std::io::Write as _;
use std::time::Duration;

fn append(path: &Path, text: &str) {
    let mut file = File::options().append(true).open(path).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

/// The store of a window.
fn store(home: &Home, cx: &mut TestAppContext) -> Entity<Store> {
    cx.executor().allow_parking();
    let socket = home.path("state/socket");
    let daemon = Daemon {
        socket,
        program: None,
        asks: true,
        remote: None,
    };
    cx.new(|cx| Store::new(daemon, cx))
}

fn shows(output: &Entity<Output>, text: &str, cx: &mut TestAppContext) {
    until(WAIT, || {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        output.read_with(cx, |output, _| {
            (output.printed.as_deref() == Some(text)).then_some(())
        })
    });
}

fn follow(item: ItemId, whole: bool) -> Follow {
    Follow { item, whole }
}

#[gpui::test]
fn a_command_that_runs_on_does_so_in_the_next_daemon(cx: &mut TestAppContext) {
    let mut home = accounts("background_command", "resume_other_account");
    let path = printed(&home, "background_command", "one\n");
    let runs = format!("{WORK}/runs");
    home.write(&runs, "");
    let mut w = launch(&mut home);
    w.start(&home);
    let before = work(&mut w, |s| s.status == Status::Running);
    w.ended();
    is_open(&home, &path);
    let store = store(&home, cx);
    let whole = store.update(cx, |s, cx| s.output(follow(before.id, true), cx));
    let last = store.update(cx, |s, cx| s.output(follow(before.id, false), cx));
    shows(&whole, "one\n", cx);

    let mut w = home.hand_over(daemon(), daemon());
    append(&path, "two\n");
    let entry = work(&mut w, |_| true);
    assert_eq!(entry, before);
    assert_eq!(w.open(T).live.activity, Activity::Resting);
    // The window has come back by itself.
    shows(&whole, "one\ntwo\n", cx);
    shows(&last, "two", cx);
    drop((whole, last, store));
    cx.run_until_parked();

    // The next one knows nobody who looks.
    home.hand_over(daemon(), daemon());
    append(&path, "three\n\n[exited with code 0]\n");
    let mut opened = Opened::new(&path);
    let mut w = home.hand_over(daemon(), daemon());
    assert_eq!(work(&mut w, |_| true), before);
    assert_eq!(opened.count(), 0, "it still has it");
    fs::remove_file(home.path(&runs)).unwrap();
    let entry = work(&mut w, |s| !s.line.is_empty());
    assert_eq!((entry.status, &*entry.line), (Status::Done, "three"));
    assert_eq!(opened.count(), 1, "only when it is over");
    fs::remove_file(path).unwrap();
    let kept = Ok(Reply::Body("one\ntwo\nthree\n".into()));
    assert_eq!(output(&mut w, &entry), kept);
    let mut w = home.hand_over(daemon(), daemon());
    assert_eq!(output(&mut w, &entry), kept);
    home.stop(false);
}

#[test]
fn a_command_that_the_agent_waits_for_shows_what_it_prints_in_the_next_daemon() {
    let mut home = accounts("slow_command", "resume_other_account");
    let runs = format!("{WORK}/runs");
    home.write(&runs, "");
    let place = "81d359e6-df61-4cd5-ab13-4d2fc8c3519b/tasks/b1v4nonhv";
    let path = writing(&home, place, "one\n");
    let mut w = launch_with_folder(&mut home);
    w.start(&home);
    let mut t = w.open(T);
    let call = |t: &Transcript| t.page.items.iter().find(|i| i.prints().is_some()).cloned();
    w.fold(&mut t, |t| call(t).is_some());
    let item = call(&t).unwrap().id;

    let mut w = home.hand_over(daemon(), daemon());
    assert_eq!(w.open(T), t);
    assert_eq!(w.call(Call::Follow(follow(item, true))), Reply::Done);
    assert_eq!(news(&mut w).text, "one\n");
    append(&path, "two\n");
    assert_eq!(news(&mut w).text, "two\n");
    fs::remove_file(home.path(&runs)).unwrap();
    let mut ended = w.ended();
    let call = |t: &Transcript| t.page.items.iter().find(|i| i.id == item).cloned().unwrap();
    // Claude has another word for what it printed. The file says more.
    w.fold(&mut ended, |t| call(t).parts[1].bytes == 8);
    assert_eq!(call(&ended).status, Status::Done);
    let kept = w.call(Call::Body { item, part: 1 });
    assert_eq!(kept, Reply::Body("one\ntwo\n".into()));
    assert!(ended.subagents.is_empty());
    home.stop(false);
}

#[test]
fn a_file_that_claude_deleted_goes_to_the_next_daemon() {
    let (mut home, _, item, path) = counting();
    append(&path, "line 2\n");
    // Its command can end while nobody listens, and nobody finds the file any more.
    fs::remove_file(path).unwrap();
    for _ in 0..2 {
        home.hand_over(daemon(), daemon());
    }
    let kept = stopped(&mut home.window(), item);
    assert_eq!(kept, Ok(Reply::Body("line 1\nline 2\n".into())));
    home.stop(false);
}
