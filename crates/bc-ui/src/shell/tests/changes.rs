use super::panel::{TILED, WIDE, long, press, resize};
use super::shortcuts::{ONE, TWO};
use super::*;
use crate::panel::Tab;
use crate::panel::changes::{Changes, diff::Diff};
use bc_proto::{
    CallError, Change, ChangeKind, Changed, ChangedFile, Changes as All, End, ErrorCode, FilePath,
    Format, Outcome, Part, Turn, TurnId, Worktree,
};
use gpui::{MouseButton, Pixels};
use std::time::Duration;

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

fn changed(path: &str) -> ChangedFile {
    file(ChangeKind::Changed, path)
}

fn all(files: Vec<ChangedFile>) -> Reply {
    let lines = Changed::default();
    Reply::Changes(Some(All { files, lines }))
}

fn diff(text: &str) -> Reply {
    let bytes = text.len() as u64;
    let part = Part {
        format: Format::Diff,
        bytes,
        total: bytes,
        file: None,
    };
    let text = text.into();
    Reply::Diff { part, text }
}

fn worktree(branch: &str, removed: bool) -> Option<Worktree> {
    Some(Worktree {
        branch: branch.into(),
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
            account: AccountId(1),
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

    fn has(&self, worktree: Option<Worktree>, cx: &mut VisualTestContext) {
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
    key(cx, "escape");
    assert_eq!(app.see(cx, Changes::chosen).unwrap(), "b");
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
    // What is on the screen stays, also when most of it goes.
    key(cx, "ctrl-r");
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
    app.reply(app.asks_for("b"), diff(""), cx);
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
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a"), changed("c")]), cx);
    app.reply(app.asks_for("b"), diff(""), cx);
    key(cx, "right");
    app.asks_for("c");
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
    let id = remove(&app, cx);
    assert!(cx.debug_bounds("refused").is_none());
    app.has(worktree("x", true), cx);
    app.reply(id, Reply::Done, cx);
    assert!(cx.debug_bounds("removed").is_some());
    assert!(cx.debug_bounds("remove worktree").is_none());
    // Its branch has what was committed.
    app.reply(app.asks_all(), all(vec![changed("b")]), cx);
    focused(cx, context::CHANGES);
    // The next message brings it back, maybe on another branch.
    app.has(worktree("y", false), cx);
    app.asks_all();
    assert!(cx.debug_bounds("remove worktree").is_some());
    assert_eq!(app.see(cx, |c| c.worktree().cloned()), worktree("y", false));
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
    key(cx, "down enter");
    app.asks_for("b");
    key(cx, "tab enter");
    assert_eq!(app.see(cx, Changes::open), None);
    focused(cx, context::CHANGES);
}

#[gpui::test]
fn text_can_be_selected_and_copied(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("src/a.rs"), changed("src/b.rs")]);
    let copied = |cx: &mut VisualTestContext| {
        key(cx, "ctrl-c");
        cx.read_from_clipboard().and_then(|item| item.text())
    };
    key(cx, "down");
    assert_eq!(copied(cx).unwrap(), "src/b.rs");
    key(cx, "enter");
    let text = "@@ -1,2 +1,2 @@\n fn maçã() {\n-    old(one)\n+    new(one)\n }\n";
    app.reply(app.asks_for("src/b.rs"), diff(text), cx);
    assert_eq!(copied(cx).unwrap(), text);
    let lines = app.lines(cx);
    let place = |row, at, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        lines.read_with(cx, |diff, _| diff.place(row, at))
    };
    let drag = |from, to, cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    };
    // Backwards and forwards, over the end of a line.
    let (from, to) = (place(1, 6, cx), place(2, 8, cx));
    for (from, to) in [(from, to), (to, from)] {
        drag(from, to, cx);
        assert_eq!(copied(cx).unwrap(), "çã() {\n-    old");
    }
    let old = place(2, 6, cx);
    cx.simulate_event(gpui::MouseDownEvent {
        position: old,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    assert_eq!(copied(cx).unwrap(), "old");
    // The first press takes back the selection, the second one leaves the file.
    key(cx, "escape");
    assert_eq!(copied(cx).unwrap(), text);
    key(cx, "escape");
    assert_eq!(app.see(cx, Changes::open), None);
}

#[gpui::test]
fn a_selection_outlives_an_answer_that_brings_nothing_new(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    let text = numbered(1..9);
    app.reply(app.asks_for("a"), diff(&text), cx);
    let lines = app.lines(cx);
    let at = lines.read_with(cx, |diff, _| diff.place(3, 2));
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    let selected = |cx: &mut VisualTestContext| lines.read_with(cx, |diff, _| diff.selection());
    assert_eq!(selected(cx).unwrap(), "line");
    app.turn(Some(Outcome::Completed), cx);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    app.reply(app.asks_for("a"), diff(&text), cx);
    assert_eq!(selected(cx).unwrap(), "line");
}

#[gpui::test]
fn long_lines_go_aside_as_far_as_they_reach(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a"), changed("b")]);
    key(cx, "enter");
    let text = format!("@@ -1 +1 @@\n+{}\n+short\n", "word ".repeat(100_000));
    app.reply(app.asks_for("a"), diff(&text), cx);
    let left =
        |app: &Fixture, cx: &VisualTestContext| app.lines(cx).read_with(cx, |diff, _| diff.left());
    key(cx, "shift-left");
    assert_eq!(left(&app, cx), px(0.));
    key(cx, "shift-right shift-right");
    assert_eq!(left(&app, cx), px(2. * 8. * 7.2));
    key(cx, "shift-left");
    assert_eq!(left(&app, cx), px(8. * 7.2));
    key(cx, "right");
    app.reply(app.asks_for("b"), diff("@@ -1 +1 @@\n+short\n"), cx);
    key(cx, "shift-right");
    assert_eq!(left(&app, cx), px(0.));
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
fn dragging_the_scroll_bar_selects_nothing(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    app.reply(app.asks_for("a"), diff(&numbered(1..2000)), cx);
    let panel = cx.debug_bounds("panel").unwrap();
    let from = point(panel.right() - px(6.), panel.top() + px(140.));
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for by in [100., 200.] {
        let to = from + point(px(0.), px(by));
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    }
    let lines = app.lines(cx);
    assert_eq!(lines.read_with(cx, |diff, _| diff.selection()), None);
    let top: (_, _, Pixels) = lines.read_with(cx, |diff, _| diff.top());
    assert!(top.0.unwrap() > 10, "{top:?}");
}

#[gpui::test]
fn the_header_and_the_sidebar_show_a_worktree(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    app.opened(ONE, long(ONE), cx);
    assert!(cx.debug_bounds("branch").is_none());
    assert!(cx.debug_bounds("worktree of 1").is_none());
    let path = cx.debug_bounds("path").unwrap().size.width;
    app.has(worktree("x", false), cx);
    assert!(cx.debug_bounds("branch").is_some());
    assert!(cx.debug_bounds("worktree of 1").is_some());
    assert!(cx.debug_bounds("worktree of 2").is_none());
    assert!(cx.debug_bounds("path").unwrap().size.width < path);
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
