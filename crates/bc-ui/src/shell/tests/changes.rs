use super::panel::{TILED, WIDE, long, press, resize, width};
use super::shortcuts::{ONE, TWO};
use super::*;
use crate::panel::Tab;
use crate::panel::changes::{Changes, diff::Diff};
use bc_proto::{
    Activity, CallError, Change, ChangeKind, Changed, ChangedFile, Changes as All, End, ErrorCode,
    FilePath, Format, Live, Outcome, Part, Place, Turn, TurnId, Worktree,
};
use gpui::{MouseButton, Pixels};
use std::time::Duration;

mod kept;
mod lines;

const KEY: &str = "ctrl-shift-d";
/// So long a thread is in sight before git is asked.
const MOMENT: Duration = Duration::from_millis(150);

fn file(kind: ChangeKind, path: &str) -> ChangedFile {
    ChangedFile {
        path: FilePath::from(path.as_bytes()),
        from: None,
        kind,
        lines: Some(Changed {
            added: 2,
            removed: 1,
        }),
        binary: false,
    }
}

pub fn changed(path: &str) -> ChangedFile {
    file(ChangeKind::Changed, path)
}

pub fn all(files: Vec<ChangedFile>) -> Reply {
    Reply::Changes(Some(All {
        files,
        ..All::default()
    }))
}

pub fn diff(text: &str) -> Reply {
    let bytes = text.len() as u64;
    let part = Part {
        format: Format::Diff,
        before: 0,
        bytes,
        total: bytes,
        file: None,
        picture: None,
    };
    let text = text.into();
    Reply::Diff { part, text }
}

pub fn worktree(branch: &str, removed: bool) -> Option<Worktree> {
    Some(Worktree {
        branch: Some(branch.into()),
        base: Some("master".into()),
        folder: format!("/work/zebra--worktrees/{branch}"),
        removed,
    })
}

fn wait(cx: &mut VisualTestContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

impl Fixture {
    fn changes(&self, cx: &VisualTestContext) -> Entity<Changes> {
        let made = |s: &Shell, _: &gpui::App| s.panel.made().unwrap().view();
        self.shell.read_with(cx, made).downcast().unwrap()
    }

    fn see<R>(&self, cx: &VisualTestContext, f: impl FnOnce(&Changes) -> R) -> R {
        self.changes(cx).read_with(cx, |changes, _| f(changes))
    }

    fn lines(&self, cx: &VisualTestContext) -> Entity<Diff> {
        self.see(cx, Changes::diff).unwrap()
    }

    fn asks_all(&self) -> u64 {
        let (id, call) = self.call();
        assert_eq!(call, Call::Changes { thread: ONE });
        id
    }

    fn asks_for(&self, path: &str) -> u64 {
        let (id, call) = self.call();
        let Call::Diff { path: asked, .. } = call else {
            panic!("{call:?}")
        };
        assert_eq!(asked.to_string(), path);
        id
    }

    /// Whether somebody asked for the end of a turn.
    fn stops(&self, stops: bool) {
        let sent: Vec<_> = std::iter::from_fn(|| self.sent.try_recv().ok()).collect();
        let stop = |line: &Vec<u8>| String::from_utf8_lossy(line).contains("{\"stop\":");
        assert_eq!(sent.iter().any(stop), stops);
    }

    fn asks_nothing(&self) {
        while let Ok(line) = self.sent.try_recv() {
            let line = String::from_utf8(line).unwrap();
            let asks = ["changes", "diff", "remove_worktree"];
            let asks = asks
                .iter()
                .any(|name| line.contains(&format!("{{\"{name}\":")));
            assert!(!asks, "{line}");
        }
    }

    fn fails(&self, id: u64, message: &str, cx: &mut VisualTestContext) {
        let error = CallError {
            code: ErrorCode::Busy,
            message: message.into(),
        };
        self.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
        cx.run_until_parked();
    }

    fn turn(&self, end: Option<Outcome>, cx: &mut VisualTestContext) {
        let turn = Turn {
            id: TurnId(7),
            account: Some(AccountId(1)),
            by_agent: false,
            at: 0,
            end: end.map(|outcome| End { at: 1, outcome }),
        };
        let change = Change {
            thread: ONE,
            turns: vec![turn],
            items: vec![],
            removed: vec![],
            live: None,
        };
        self.push(ServerMsg::Change(change), cx);
    }

    pub fn has(&self, worktree: Option<Worktree>, cx: &mut VisualTestContext) {
        let thread = Thread {
            worktree,
            ..thread(1)
        };
        self.push(ServerMsg::Thread(thread), cx);
    }
}

/// The tab of the first thread, before its first answer.
fn open(cx: &mut TestAppContext, width: f32) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(5));
    resize(cx, width);
    app.opened(ONE, long(ONE), cx);
    key(cx, KEY);
    assert_eq!(app.tab(cx), Some(Tab::Changes));
    (app, cx)
}

fn with(cx: &mut TestAppContext, files: Vec<ChangedFile>) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = open(cx, WIDE);
    app.reply(app.asks_all(), all(files), cx);
    (app, cx)
}

fn many(n: usize) -> Vec<ChangedFile> {
    (0..n)
        .map(|i| changed(&format!("src/file-{i:06}.rs")))
        .collect()
}

fn numbered(lines: impl IntoIterator<Item = usize>) -> String {
    let lines: Vec<_> = lines.into_iter().map(|n| format!(" line {n}\n")).collect();
    format!("@@ -1,{0} +1,{0} @@\n{1}", lines.len(), lines.concat())
}

#[gpui::test]
fn it_goes_from_the_list_into_a_file_and_back(cx: &mut TestAppContext) {
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width);
        focused(cx, context::CHANGES);
        let mut moved = file(ChangeKind::Moved, "b.rs");
        moved.from = Some(FilePath::Text("old.rs".into()));
        app.reply(
            app.asks_all(),
            all(vec![changed("a.rs"), moved, changed("c.rs")]),
            cx,
        );
        key(cx, "down");
        assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b.rs");
        key(cx, "enter");
        let (id, call) = app.call();
        let (path, from) = (
            FilePath::Text("b.rs".into()),
            Some(FilePath::Text("old.rs".into())),
        );
        assert_eq!(
            call,
            Call::Diff {
                thread: ONE,
                path,
                from
            }
        );
        app.reply(id, diff("@@ -1 +1 @@\n-one\n+two\n"), cx);
        let shown = app.lines(cx).read_with(cx, |d, _| d.source().to_owned());
        assert!(shown.contains("+two"));
        assert_eq!(
            app.see(cx, Changes::open).unwrap(),
            ("b.rs".into(), "It was old.rs.".into())
        );
        focused(cx, context::CHANGES);
        key(cx, "escape");
        assert_eq!(app.see(cx, Changes::open), None);
        assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b.rs");
        focused(cx, context::CHANGES);
        press(cx, "file 0");
        app.asks_for("a.rs");
        press(cx, "all files");
        focused(cx, context::CHANGES);
        key(cx, "escape");
        focused(cx, context::COMPOSER);
        app.asks_nothing();
    }
}

#[gpui::test]
fn the_keys_and_buttons_go_from_file_to_file(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, ["a", "b", "c"].map(changed).to_vec());
    key(cx, "left right");
    app.asks_nothing();
    key(cx, "enter");
    app.reply(app.asks_for("a"), diff("@@ -1 +1 @@\n-a\n"), cx);
    key(cx, "left");
    assert_eq!(app.see(cx, Changes::open).unwrap().0, "a");
    app.asks_nothing();
    press(cx, "next-file");
    focused(cx, context::CHANGES);
    let b = app.asks_for("b");
    assert_eq!(app.see(cx, Changes::diff), None);
    // The third is asked for once the second has answered, and that answer shows nowhere.
    key(cx, "right right");
    app.asks_nothing();
    app.reply(b, diff("@@ -1 +1 @@\n-b\n"), cx);
    assert_eq!(app.see(cx, Changes::diff), None);
    app.reply(app.asks_for("c"), diff("@@ -1 +1 @@\n-c\n"), cx);
    let shown = app.lines(cx).read_with(cx, |d, _| d.source().to_owned());
    assert!(shown.contains("-c"));
    press(cx, "previous-file");
    app.asks_for("b");
    key(cx, "escape");
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b");
}

#[gpui::test]
fn a_thread_that_only_passes_by_asks_nothing(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "ctrl-tab");
    app.opened(TWO, long(TWO), cx);
    wait(cx, MOMENT / 2);
    app.asks_nothing();
    key(cx, "ctrl-tab");
    wait(cx, MOMENT / 2);
    app.opened(ThreadId(3), long(ThreadId(3)), cx);
    app.asks_nothing();
    wait(cx, MOMENT / 2);
    let (_, call) = app.call();
    let thread = ThreadId(3);
    assert_eq!(call, Call::Changes { thread });
    app.asks_nothing();
}

#[gpui::test]
fn it_reads_again_when_a_turn_ends_and_when_asked(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    press(cx, "read again");
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    app.turn(None, cx);
    app.say(cx);
    app.asks_nothing();
    app.turn(Some(Outcome::Completed), cx);
    let first = app.asks_all();
    // However often it is asked meanwhile, that is one more question.
    key(cx, "ctrl-r ctrl-r");
    app.turn(Some(Outcome::Stopped), cx);
    app.asks_nothing();
    app.reply(first, all(vec![changed("b")]), cx);
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b");
    app.reply(app.asks_all(), all(vec![changed("c")]), cx);
    app.asks_nothing();
    // Its key goes to it from elsewhere, and that reads again too.
    key(cx, &format!("ctrl-k {KEY}"));
    app.reply(app.asks_all(), all(vec![changed("c")]), cx);
    key(cx, KEY);
    assert_eq!(app.tab(cx), None);
    app.turn(Some(Outcome::Completed), cx);
    app.asks_nothing();
}

#[gpui::test]
fn a_list_that_takes_long_has_a_word_beside_the_old_one(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a"), changed("b")]);
    key(cx, "ctrl-r");
    let id = app.asks_all();
    key(cx, "down");
    assert!(cx.debug_bounds("reading").is_none());
    wait(cx, MOMENT);
    assert!(cx.debug_bounds("reading").is_some());
    // Nothing waits for it.
    key(cx, "up enter");
    app.reply(app.asks_for("a"), diff("@@ -1 +1 @@\n-a\n"), cx);
    assert!(app.see(cx, Changes::diff).is_some());
    key(cx, "escape");
    assert!(cx.debug_bounds("file 1").is_some());
    app.reply(id, all(vec![changed("a")]), cx);
    assert!(cx.debug_bounds("reading").is_none());
    assert!(cx.debug_bounds("read again").is_some());
}

#[gpui::test]
fn both_the_list_and_the_open_file_are_read_again(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a"), changed("b")]);
    key(cx, "down enter");
    app.reply(app.asks_for("b"), diff(&numbered(1..500)), cx);
    key(cx, "pagedown pagedown down");
    let place = |app: &Fixture, cx: &mut VisualTestContext| {
        app.lines(cx).read_with(cx, |diff, _| diff.top())
    };
    let before = place(&app, cx);
    assert!(before.0.unwrap() > 20, "{before:?}");
    key(cx, "ctrl-r");
    let old = app.lines(cx);
    app.reply(
        app.asks_all(),
        all(vec![changed("a"), changed("aa"), changed("b")]),
        cx,
    );
    assert_eq!(app.lines(cx), old);
    // Ten new lines above, and its number on the old side is what it was.
    let new = format!("@@ -1,500 +1,510 @@\n{}{}", "+new\n".repeat(10), {
        let text = numbered(1..500);
        text.split_once('\n').unwrap().1.to_owned()
    });
    app.reply(app.asks_for("b"), diff(&new), cx);
    let after = place(&app, cx);
    assert_eq!(after.1, before.1);
    assert_eq!(after.2, before.2);
    assert_eq!(after.0, before.0.map(|n| n + 10));
    // Many came before it meanwhile, and the way back leads to its row.
    let mut files = many(300);
    files.insert(0, changed("b"));
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(files.clone()), cx);
    files.splice(0..0, (0..100).map(|i| changed(&format!("a/{i:03}"))));
    app.reply(app.asks_for("b"), diff(&new), cx);
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(files), cx);
    key(cx, "escape");
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b");
    assert!(cx.debug_bounds("file 100").is_some());
}

#[gpui::test]
fn the_place_in_the_list_stays_with_its_file(cx: &mut TestAppContext) {
    let files = many(20_000);
    let (app, cx) = with(cx, files.clone());
    key(cx, "end pageup");
    let (top, rest) = app.see(cx, Changes::top);
    let chosen = app.see(cx, Changes::chosen);
    assert!(top.as_ref().unwrap().as_str() > "src/file-0199");
    // Some above it are gone, and more came.
    let mut other = files[300..].to_vec();
    other.splice(0..0, (0..5000).map(|i| changed(&format!("lib/{i:05}.rs"))));
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(other.clone()), cx);
    assert_eq!(app.see(cx, Changes::top), (top, rest));
    assert_eq!(app.see(cx, Changes::chosen), chosen);
    // The file is not there any more: the next one has its place.
    let at = other
        .iter()
        .position(|f| Some(f.path.to_string()) == chosen);
    let next = other[at.unwrap() + 1].path.to_string();
    other.remove(at.unwrap());
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(other), cx);
    assert_eq!(app.see(cx, Changes::chosen), Some(next));
    // Its row is in sight also when a screenful comes above it at the top of the list.
    key(cx, "home down down ctrl-r");
    let chosen = app.see(cx, Changes::chosen).unwrap();
    let mut more = (0..100)
        .map(|i| changed(&format!("a/{i:03}")))
        .collect::<Vec<_>>();
    more.extend(many(200));
    more.push(changed(&chosen));
    more.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let row = more.iter().position(|f| f.path.to_string() == chosen);
    app.reply(app.asks_all(), all(more), cx);
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), chosen);
    assert!(row.unwrap() >= 100);
    let name = format!("file {}", row.unwrap()).leak();
    assert!(cx.debug_bounds(name).is_some());
    // What is on the screen stays, also when most of it goes.
    key(cx, "end ctrl-r");
    app.reply(app.asks_all(), all(many(3)), cx);
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "src/file-000002.rs");
    assert_eq!(app.see(cx, Changes::top).0.unwrap(), "src/file-000000.rs");
}

#[gpui::test]
fn a_file_that_has_no_changes_any_more_says_so(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, ["a", "b", "c"].map(changed).to_vec());
    key(cx, "down enter");
    app.reply(app.asks_for("b"), diff("@@ -1 +1 @@\n-b\n"), cx);
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a"), changed("c")]), cx);
    // Of a file without changes there is nothing to ask.
    app.asks_nothing();
    assert_eq!(
        app.see(cx, Changes::open).unwrap(),
        ("b".into(), "This file has no changes any more.".into())
    );
    assert_eq!(app.see(cx, Changes::diff), None);
    // It comes back with the next change.
    key(cx, "ctrl-r");
    app.reply(
        app.asks_all(),
        all(["a", "b", "c"].map(changed).to_vec()),
        cx,
    );
    app.reply(app.asks_for("b"), diff("@@ -1 +1 @@\n-b2\n"), cx);
    assert!(app.see(cx, Changes::diff).is_some());
    // It has its own place again, not that of the one that took it meanwhile.
    key(cx, "right");
    app.reply(app.asks_for("c"), diff("@@ -1 +1 @@\n-c\n"), cx);
    key(cx, "left");
    app.reply(app.asks_for("b"), diff("@@ -1 +1 @@\n-b2\n"), cx);
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a"), changed("c")]), cx);
    key(cx, "right");
    app.reply(app.asks_for("c"), diff("@@ -1 +1 @@\n-c\n"), cx);
    // Behind the last one there is nothing, and before it is the one that was.
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    key(cx, "right");
    app.asks_nothing();
    key(cx, "left");
    app.asks_for("a");
    key(cx, "escape");
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "a");
}

#[gpui::test]
fn what_was_read_stays_when_git_fails_later(cx: &mut TestAppContext) {
    let files = many(1000);
    let (app, cx) = with(cx, files.clone());
    key(cx, "end pageup");
    let place = (app.see(cx, Changes::top), app.see(cx, Changes::chosen));
    key(cx, "ctrl-r");
    app.fails(app.asks_all(), "Git took too long.", cx);
    assert_eq!(app.see(cx, Changes::says), "Git took too long.");
    assert!(cx.debug_bounds("failed").is_some());
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(files.clone()), cx);
    assert!(cx.debug_bounds("failed").is_none());
    assert_eq!(
        (app.see(cx, Changes::top), app.see(cx, Changes::chosen)),
        place
    );
    // The same in a file.
    key(cx, "enter");
    let path = place.1.unwrap();
    app.reply(app.asks_for(&path), diff(&numbered(1..500)), cx);
    key(cx, "pagedown");
    let top = app.lines(cx).read_with(cx, |diff, _| diff.top());
    key(cx, "ctrl-r");
    app.fails(app.asks_all(), "Git took too long.", cx);
    app.fails(app.asks_for(&path), "Git took too long.", cx);
    assert_eq!(app.see(cx, Changes::open).unwrap().1, "Git took too long.");
    assert_eq!(app.lines(cx).read_with(cx, |diff, _| diff.top()), top);
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(files), cx);
    app.reply(app.asks_for(&path), diff(&numbered(1..500)), cx);
    assert_eq!(app.see(cx, Changes::open).unwrap().1, "");
    assert_eq!(app.lines(cx).read_with(cx, |diff, _| diff.top()), top);
}

#[gpui::test]
fn each_state_without_files_is_a_sentence(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE);
    let says = |app: &Fixture, cx: &VisualTestContext| app.see(cx, Changes::says);
    assert_eq!(says(&app, cx), "");
    wait(cx, MOMENT);
    assert_eq!(says(&app, cx), "Reading the changes");
    app.reply(app.asks_all(), Reply::Changes(None), cx);
    assert_eq!(
        says(&app, cx),
        "The folder of this thread is in no git repository."
    );
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![]), cx);
    assert_eq!(says(&app, cx), "Everything is committed.");
    app.has(worktree("x", false), cx);
    app.reply(app.asks_all(), all(vec![]), cx);
    assert_eq!(says(&app, cx), "Nothing has changed since master.");
    key(
        cx,
        "up down pageup pagedown home end enter ctrl-c left right ctrl-r",
    );
    app.fails(app.asks_all(), "The folder /work/zebra is gone.", cx);
    assert_eq!(says(&app, cx), "The folder /work/zebra is gone.");
    focused(cx, context::CHANGES);
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    key(cx, "enter");
    app.fails(app.asks_for("a"), "Git says: fatal: no.", cx);
    assert_eq!(
        app.see(cx, Changes::open).unwrap(),
        ("a".into(), "Git says: fatal: no.".into())
    );
}

#[gpui::test]
fn it_asks_again_when_the_connection_is_back(cx: &mut TestAppContext) {
    let (mut app, cx) = with(cx, vec![changed("a")]);
    key(cx, "ctrl-r");
    app.asks_all();
    let down = vec![Event::Down(Down::Lost(String::new()))];
    app.store.update(cx, |s, cx| s.receive(down, cx));
    cx.run_until_parked();
    // What it had is still there.
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "a");
    let (send, sent) = smol::channel::unbounded();
    app.sent = sent;
    let up = vec![Event::Up { send }];
    app.store.update(cx, |s, cx| s.receive(up, cx));
    cx.run_until_parked();
    let (id, call) = app.call();
    assert_eq!(call, Call::Watch);
    app.reply(id, Reply::Shell(snapshot(5)), cx);
    app.reply(app.asks_all(), all(vec![changed("b")]), cx);
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b");
}

#[gpui::test]
fn a_worktree_is_removed_at_once_or_the_daemon_says_why_not(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    assert!(cx.debug_bounds("remove worktree").is_none());
    app.has(worktree("x", false), cx);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    let remove = |app: &Fixture, cx: &mut VisualTestContext| {
        press(cx, "remove worktree");
        let (id, call) = app.call();
        assert_eq!(call, Call::RemoveWorktree { thread: ONE });
        focused(cx, context::CHANGES);
        press(cx, "remove worktree");
        app.asks_nothing();
        id
    };
    let id = remove(&app, cx);
    app.fails(id, "Some of it is not committed: a.", cx);
    assert_eq!(
        app.see(cx, |c| c.refused().map(str::to_owned)).unwrap(),
        "Some of it is not committed: a."
    );
    assert!(cx.debug_bounds("refused").is_some());
    // What was in the way can be gone when the tab comes back, and after the next turn.
    key(cx, &format!("{KEY} {KEY}"));
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    assert!(cx.debug_bounds("refused").is_none());
    app.fails(remove(&app, cx), "Some of it is not committed: a.", cx);
    assert!(cx.debug_bounds("refused").is_some());
    app.turn(Some(Outcome::Completed), cx);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    assert!(cx.debug_bounds("refused").is_none());
    // The answer can come while the tab is not in sight.
    let id = remove(&app, cx);
    key(cx, KEY);
    app.fails(id, "Some of it is not committed: a.", cx);
    key(cx, KEY);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    assert!(cx.debug_bounds("refused").is_none());
    assert!(app.fault(cx).is_some());
    let id = remove(&app, cx);
    assert_eq!(app.fault(cx), None);
    app.has(worktree("x", true), cx);
    app.reply(id, Reply::Done, cx);
    assert!(cx.debug_bounds("removed").is_some());
    assert!(cx.debug_bounds("remove worktree").is_none());
    // Its branch has what was committed.
    app.reply(app.asks_all(), all(vec![changed("b")]), cx);
    focused(cx, context::CHANGES);
    // The next message brings it back, maybe on another branch.
    app.has(worktree("y", false), cx);
    app.reply(app.asks_all(), all(vec![changed("b")]), cx);
    assert!(cx.debug_bounds("remove worktree").is_some());
    assert_eq!(app.see(cx, |c| c.worktree().cloned()), worktree("y", false));
    // What happens to it out of sight is one question with the next look.
    key(cx, KEY);
    app.has(worktree("y", true), cx);
    app.asks_nothing();
    key(cx, KEY);
    app.reply(app.asks_all(), all(vec![changed("b")]), cx);
    app.asks_nothing();
}

#[gpui::test]
fn why_a_removed_worktree_cannot_be_read_stands_alone(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, WIDE);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    app.has(worktree("x", true), cx);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    assert!(cx.debug_bounds("removed").is_some());
    key(cx, "ctrl-r");
    app.fails(app.asks_all(), "The worktree of this thread is gone.", cx);
    assert!(cx.debug_bounds("failed").is_some());
    // It says that the next message brings the folder back.
    assert!(cx.debug_bounds("removed").is_none());
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    assert!(cx.debug_bounds("removed").is_some());
}

#[gpui::test]
fn it_says_when_everything_is_committed(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    assert!(cx.debug_bounds("committed").is_none());
    key(cx, "ctrl-r");
    let committed = All {
        files: vec![changed("a")],
        committed: true,
        ..All::default()
    };
    app.reply(app.asks_all(), Reply::Changes(Some(committed)), cx);
    assert!(cx.debug_bounds("committed").is_some());
}

#[gpui::test]
fn the_buttons_can_be_reached_and_pressed_with_keys(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a"), changed("b")]);
    app.has(worktree("x", false), cx);
    app.reply(app.asks_all(), all(vec![changed("a"), changed("b")]), cx);
    key(cx, "tab");
    focused(cx, context::BUTTON);
    key(cx, "enter");
    app.asks_all();
    key(cx, "tab enter");
    assert_eq!(app.call().1, Call::RemoveWorktree { thread: ONE });
    // The button does nothing now, so the list has the keys again.
    focused(cx, context::CHANGES);
    // A key of the list leads out of a button.
    key(cx, "tab down");
    focused(cx, context::CHANGES);
    key(cx, "enter");
    app.asks_for("b");
    key(cx, "tab enter");
    assert_eq!(app.see(cx, Changes::open), None);
    focused(cx, context::CHANGES);
}

#[gpui::test]
fn only_what_is_in_sight_is_drawn(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, many(20_000));
    assert!(cx.debug_bounds("file 0").is_some());
    assert!(cx.debug_bounds("file 40").is_none());
    key(cx, "end");
    assert!(cx.debug_bounds("file 19999").is_some());
    assert!(cx.debug_bounds("file 19900").is_none());
    key(cx, "enter");
    app.reply(
        app.asks_for("src/file-019999.rs"),
        diff(&numbered(1..50_001)),
        cx,
    );
    let drawn = app.lines(cx).read_with(cx, |diff, _| diff.drawn());
    assert!((10..60).contains(&drawn), "{drawn}");
    key(cx, "end");
    let (number, text, _) = app.lines(cx).read_with(cx, |diff, _| diff.top());
    assert!(number.unwrap() > 49_900, "{text}");
}

#[gpui::test]
fn it_is_drawn_only_when_it_changed(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, many(100));
    // A view that a frame takes over from the last one leaves no bounds.
    let drawn = |cx: &mut VisualTestContext| cx.debug_bounds("read again").is_some();
    key(cx, "down");
    assert!(drawn(cx));
    app.say(cx);
    assert!(!drawn(cx));
    let mut other = thread(2);
    other.state = State::Working;
    app.push(ServerMsg::Thread(other), cx);
    assert!(!drawn(cx));
    key(cx, "down");
    assert!(drawn(cx));
    // It covers the conversation, which counts the seconds of its turn.
    resize(cx, TILED);
    let before = FRAMES.get();
    wait(cx, Duration::from_secs(10));
    assert_eq!(FRAMES.get(), before);
}

#[gpui::test]
fn the_header_and_the_sidebar_show_a_worktree(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    app.opened(ONE, long(ONE), cx);
    assert!(cx.debug_bounds("branch").is_none());
    assert!(cx.debug_bounds("worktree of 1").is_none());
    let path = cx.debug_bounds("path").unwrap().size.width;
    let title = cx.debug_bounds("title").unwrap().size.width;
    app.has(worktree("x", false), cx);
    assert!(cx.debug_bounds("branch").is_some());
    assert!(cx.debug_bounds("worktree of 1").is_some());
    assert!(cx.debug_bounds("worktree of 2").is_none());
    assert!(cx.debug_bounds("agent of 2").is_some());
    assert!(cx.debug_bounds("path").unwrap().size.width < path);
    // Which threads still have a folder shows in the sidebar.
    app.has(worktree("x", true), cx);
    assert!(cx.debug_bounds("branch").is_some());
    assert!(cx.debug_bounds("worktree of 1").is_none());
    // The branch has what the title leaves.
    app.has(worktree(&"a-branch-that-goes-on-".repeat(20), false), cx);
    assert_eq!(cx.debug_bounds("title").unwrap().size.width, title);
    // A title that fills the line leaves room for a word of the branch.
    let mut long = thread(1);
    long.title = "A title that goes on ".repeat(20);
    long.worktree = worktree(&"a-branch-that-goes-on-".repeat(5), false);
    app.push(ServerMsg::Thread(long), cx);
    let (title, branch) = (
        cx.debug_bounds("title").unwrap(),
        cx.debug_bounds("branch").unwrap(),
    );
    assert_eq!(branch.size.width, px(80.));
    assert!(title.right() <= branch.left());
}

#[gpui::test]
fn whoever_points_at_a_branch_sees_all_of_its_name(cx: &mut TestAppContext) {
    const WHOLE: &str = "whole let-people-sign-in-with-a-link-retry";
    let (app, cx) = open(cx, TILED);
    app.has(worktree("let-people-sign-in-with-a-link-retry", false), cx);
    let at = cx.debug_bounds("branch").unwrap().center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    wait(cx, Duration::from_secs(1));
    assert!(cx.debug_bounds(WHOLE).is_some());
}

#[gpui::test]
fn the_header_says_that_a_worktree_is_removed_whatever_the_title(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, TILED);
    app.has(worktree("x", false), cx);
    assert!(cx.debug_bounds("worktree removed").is_none());
    app.has(worktree("x", true), cx);
    assert!(cx.debug_bounds("path").is_none());
    let whole = cx.debug_bounds("worktree removed").unwrap().size;
    let mut long = thread(1);
    long.title = "A title that goes on ".repeat(20);
    long.worktree = worktree(&"a-branch-that-goes-on-".repeat(5), true);
    app.push(ServerMsg::Thread(long), cx);
    let [branch, words, button] =
        ["branch", "worktree removed", "show Changes"].map(|name| cx.debug_bounds(name).unwrap());
    assert_eq!(words.size, whole);
    assert!(branch.right() <= words.left() && words.right() <= button.left());
}

#[gpui::test]
fn why_a_worktree_stayed_reaches_who_has_gone_on(cx: &mut TestAppContext) {
    const WHY: &str = "Some of it is not committed: a.";
    let note = Some(format!("Remove worktree: {WHY}"));
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width);
        app.reply(app.asks_all(), all(vec![changed("a")]), cx);
        app.has(worktree("x", false), cx);
        app.reply(app.asks_all(), all(vec![changed("a")]), cx);
        let remove = |app: &Fixture, cx: &mut VisualTestContext| {
            press(cx, "remove worktree");
            let (id, call) = app.call();
            assert_eq!(call, Call::RemoveWorktree { thread: ONE });
            id
        };
        // Who sees the tab reads it there.
        app.fails(remove(&app, cx), WHY, cx);
        assert_eq!(app.fault(cx), None);
        assert!(cx.debug_bounds("refused").is_some());

        let id = remove(&app, cx);
        key(cx, "ctrl-2");
        app.opened(TWO, long(TWO), cx);
        app.fails(id, WHY, cx);
        assert_eq!(app.fault(cx), None);
        // It stays for the next time, with a draft or without.
        for _ in 0..2 {
            key(cx, "ctrl-1");
            assert_eq!(app.fault(cx), note);
            key(cx, "ctrl-2");
        }
        key(cx, "ctrl-1");
        // The daemon has a draft for this thread.
        let draft = ServerMsg::Draft {
            place: Place::Thread(ONE),
            prompt: "a draft".to_string().into(),
        };
        app.push(draft, cx);
        assert_eq!(app.draft(cx), "a draft");
        key(cx, "end s ctrl-2 ctrl-1");
        assert_eq!(app.fault(cx), note);

        while app.sent.try_recv().is_ok() {}
        key(cx, KEY);
        app.reply(app.asks_all(), all(vec![changed("a")]), cx);
        let id = remove(&app, cx);
        key(cx, KEY);
        app.fails(id, WHY, cx);
        assert_eq!(app.fault(cx), note);
        key(cx, KEY);
        assert!(cx.debug_bounds("refused").is_none());
        assert_eq!(app.fault(cx), note);
        app.reply(app.asks_all(), all(vec![changed("a")]), cx);
        let id = remove(&app, cx);
        assert_eq!(app.fault(cx), None);
        app.reply(id, Reply::Done, cx);
        assert_eq!(app.fault(cx), None);
    }
}

#[gpui::test]
fn many_escapes_lead_out_of_a_file_and_stop_no_turn(cx: &mut TestAppContext) {
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx, width);
        app.reply(app.asks_all(), all(vec![changed("a")]), cx);
        let working = Live {
            activity: Activity::Working,
            ..Default::default()
        };
        app.live(working, cx);
        app.turn(None, cx);
        key(cx, "enter");
        app.reply(app.asks_for("a"), diff("@@ -1 +1 @@\n-one\n+two\n"), cx);
        let lines = app.lines(cx);
        let word = cx.update(|window, cx| lines.read(cx).place(1, 2, window, cx));
        cx.simulate_event(gpui::MouseDownEvent {
            position: word,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        let selected = |cx: &mut VisualTestContext| lines.read_with(cx, |d, _| d.selection());
        assert!(selected(cx).is_some());
        key(cx, "escape");
        assert_eq!(selected(cx), None);
        assert!(app.see(cx, Changes::open).is_some());
        key(cx, "escape");
        assert_eq!(app.see(cx, Changes::open), None);
        focused(cx, context::CHANGES);
        key(cx, "escape");
        focused(cx, context::COMPOSER);
        key(cx, "escape");
        app.stops(false);
        key(cx, "a backspace escape");
        app.stops(true);
    }
}

#[gpui::test]
fn another_thread_shows_its_conversation_and_the_tab_is_back_with_the_room(
    cx: &mut TestAppContext,
) {
    let (app, cx) = open(cx, TILED);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    key(cx, "enter ctrl-2");
    app.asks_for("a");
    app.opened(TWO, long(TWO), cx);
    assert_eq!(app.tab(cx), None);
    assert!(width(cx, "transcript").is_some());
    focused(cx, context::COMPOSER);
    wait(cx, MOMENT);
    app.asks_nothing();
    resize(cx, WIDE);
    assert_eq!(app.tab(cx), Some(Tab::Changes));
    focused(cx, context::COMPOSER);
    // It is the one of this thread, which nobody has read yet.
    assert_eq!(app.see(cx, Changes::open), None);
    app.asks_nothing();
    wait(cx, MOMENT);
    let (id, call) = app.call();
    assert_eq!(call, Call::Changes { thread: TWO });
    app.reply(id, all(vec![changed("b")]), cx);
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b");
    assert!(cx.debug_bounds("file 0").is_some());
}

fn remove_from(row: &'static str, closed: bool, cx: &mut VisualTestContext) {
    let at = super::grid::place(cx, row).unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    key(
        cx,
        if closed {
            "down down down enter"
        } else {
            "down down down down enter"
        },
    );
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn removing_from_the_list_shows_the_thread_and_says_why_it_stayed(cx: &mut TestAppContext) {
    for (width, closed, other) in [
        (WIDE, false, false),
        (WIDE, false, true),
        (800., true, true),
    ] {
        let mut data = snapshot(2);
        data.off.insert(Feature::Changes);
        let id = if other { TWO } else { ONE };
        let row = data.threads.iter_mut().find(|t| t.id == id).unwrap();
        row.worktree = worktree("here", false);
        row.closed = closed.then_some(1);
        let (app, cx) = setup(cx, data);
        resize(cx, width);
        app.opened(ONE, Default::default(), cx);
        if closed {
            key(cx, "ctrl-b");
            press(cx, "closed threads");
        }
        let card = if closed { "closed card 2" } else { "row 2" };
        remove_from(if other { card } else { "row 1" }, closed, cx);
        assert_eq!(app.showing(cx), Some(Showing::Thread(id)));
        if other {
            app.opened(id, Default::default(), cx);
        }
        let (request, call) = app.call();
        assert_eq!(call, Call::RemoveWorktree { thread: id });
        focused(cx, context::COMPOSER);
        assert!(super::grid::place(cx, "Removing the worktree").is_some());
        app.fails(request, "Keep a.txt.", cx);
        assert_eq!(
            app.fault(cx).as_deref(),
            Some("Remove worktree: Keep a.txt.")
        );
        assert!(super::grid::place(cx, "Removing the worktree").is_none());
        assert!(super::grid::place(cx, "show Changes").is_none());
    }
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn either_place_can_start_the_one_removal_of_a_thread(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    resize(cx, WIDE);
    app.opened(ONE, Default::default(), cx);
    key(cx, KEY);
    app.reply(app.asks_all(), all(vec![]), cx);
    app.has(worktree("here", false), cx);
    app.reply(app.asks_all(), all(vec![]), cx);
    press(cx, "remove worktree");
    let (id, call) = app.call();
    assert_eq!(call, Call::RemoveWorktree { thread: ONE });
    assert!(super::grid::place(cx, "Removing the worktree").is_some());
    key(cx, "ctrl-2");
    app.opened(TWO, Default::default(), cx);
    assert!(super::grid::place(cx, "Removing the worktree").is_none());
    key(cx, "ctrl-1");
    app.opened(ONE, Default::default(), cx);
    assert!(super::grid::place(cx, "Removing the worktree").is_some());
    press(cx, "remove worktree");
    app.asks_nothing();
    app.fails(id, "Keep it.", cx);
    assert!(super::grid::place(cx, "refused").is_some());
    assert_eq!(app.fault(cx), None);
    remove_from("row 1", false, cx);
    let (id, again) = app.call();
    assert_eq!(again, call);
    assert!(super::grid::place(cx, "refused").is_none());
    app.fails(id, "The folder is left.", cx);
    assert!(super::grid::place(cx, "refused").is_none());
    assert_eq!(
        app.fault(cx).as_deref(),
        Some("Remove worktree: The folder is left.")
    );
    remove_from("row 1", false, cx);
    let (id, again) = app.call();
    assert_eq!(again, call);
    assert_eq!(app.fault(cx), None);
    app.has(worktree("here", true), cx);
    app.reply(id, Reply::Done, cx);
    assert_eq!(app.fault(cx), None);
    assert!(super::grid::place(cx, "removed").is_some());
    assert!(super::grid::place(cx, "Removing the worktree").is_none());
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_menu_uncovers_even_the_open_thread_and_a_lost_answer_reaches_it(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, TILED);
    app.reply(app.asks_all(), all(vec![]), cx);
    app.has(worktree("here", false), cx);
    app.reply(app.asks_all(), all(vec![]), cx);
    assert!(cx.update(|w, cx| app.shell.read(cx).covered(w)));
    remove_from("row 1", false, cx);
    assert_eq!(app.tab(cx), None);
    assert_eq!(app.call().1, Call::RemoveWorktree { thread: ONE });
    focused(cx, context::COMPOSER);
    app.store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("gone".into()))], cx)
    });
    cx.run_until_parked();
    assert_eq!(
        app.fault(cx).as_deref(),
        Some("Remove worktree: The connection was lost before the daemon answered.")
    );
    assert!(!app.store.read_with(cx, |s, _| s.removing(ONE)));
}
