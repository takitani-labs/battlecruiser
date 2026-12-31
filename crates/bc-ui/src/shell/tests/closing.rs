use super::layout::{BOTH, GROUP, TABS, menu, p, rows, t, tabs};
use super::shortcuts::{ONE, TWO};
use super::*;
use bc_proto::{CallError, ErrorCode, Transcript};
use gpui::MouseButton;

const THREE: ThreadId = ThreadId(3);
const FOUR: ThreadId = ThreadId(4);

fn closed(i: i64) -> Thread {
    Thread {
        closed: Some(-i),
        ..thread(i)
    }
}

fn snoozed(i: i64) -> Thread {
    Thread {
        snoozed: Some(-i),
        ..thread(i)
    }
}

fn snooze(i: i64) -> Call {
    let thread = ThreadId(i);
    Call::SnoozeThread { thread }
}

fn unsnooze(i: i64) -> Call {
    let thread = ThreadId(i);
    Call::UnsnoozeThread { thread }
}

/// The first ones are open.
fn some_closed(open: i64, all: i64) -> Snapshot {
    let mut data = snapshot(all);
    data.threads = (1..=open)
        .map(thread)
        .chain((open + 1..=all).map(closed))
        .collect();
    data
}

impl Fixture {
    /// What it asked about closing or snoozing since the last time.
    pub(super) fn asks(&self) -> Vec<(u64, Call)> {
        let mut asked = vec![];
        while !self.sent.is_empty() {
            let (id, call) = next_call(&self.sent);
            if matches!(
                call,
                Call::CloseThread { .. }
                    | Call::ReopenThread { .. }
                    | Call::SnoozeThread { .. }
                    | Call::UnsnoozeThread { .. }
            ) {
                asked.push((id, call));
            }
        }
        asked
    }

    fn asked_to(&self, expected: Call) -> u64 {
        let asked = self.asks();
        let [(id, call)] = &asked[..] else {
            panic!("{asked:?}")
        };
        assert_eq!(*call, expected);
        *id
    }

    /// The daemon does what the window has to ask of it now.
    fn closes(&self, thread: ThreadId, stop: bool, cx: &mut VisualTestContext) {
        let id = self.asked_to(Call::CloseThread { thread, stop });
        self.push(ServerMsg::Thread(closed(thread.0)), cx);
        self.reply(id, Reply::Done, cx);
    }

    fn snoozes(&self, thread: ThreadId, cx: &mut VisualTestContext) {
        let id = self.asked_to(Call::SnoozeThread { thread });
        self.push(ServerMsg::Thread(snoozed(thread.0)), cx);
        self.reply(id, Reply::Done, cx);
    }

    fn unsnoozes(&self, thread_id: ThreadId, cx: &mut VisualTestContext) {
        let id = self.asked_to(Call::UnsnoozeThread { thread: thread_id });
        self.push(ServerMsg::Thread(thread(thread_id.0)), cx);
        self.reply(id, Reply::Done, cx);
    }

    /// The daemon snoozes and unsnoozes what it was asked to, one after the other, and the window hears it all at once.
    fn does_all(&self, cx: &mut VisualTestContext) -> Vec<Call> {
        let (mut calls, mut news) = (vec![], vec![]);
        for (id, call) in self.asks() {
            let (thread, snoozed) = match call {
                Call::SnoozeThread { thread } => (thread, Some(id as i64)),
                Call::UnsnoozeThread { thread } => (thread, None),
                _ => panic!("{call:?}"),
            };
            let row = (self.store).read_with(cx, |s, _| s.thread(thread).cloned().unwrap());
            let result = Ok(Reply::Done);
            news.push(ServerMsg::Thread(Thread { snoozed, ..row }));
            news.push(ServerMsg::Reply { id, result });
            calls.push(call);
        }
        let news = news.into_iter().map(|msg| Event::Message(msg.into()));
        self.store.update(cx, |s, cx| s.receive(news.collect(), cx));
        cx.run_until_parked();
        calls
    }

    fn refuses(&self, thread: ThreadId, code: ErrorCode, cx: &mut VisualTestContext) {
        let id = self.asked_to(Call::CloseThread {
            thread,
            stop: false,
        });
        let error = CallError {
            code,
            message: "Its agent still works.".into(),
        };
        let result = Err(error);
        self.push(ServerMsg::Reply { id, result }, cx);
    }

    fn shows(&self, thread: ThreadId, cx: &VisualTestContext) -> bool {
        self.showing(cx) == Some(Showing::Thread(thread))
    }

    /// A frame that takes the list from the last one does not know its rows.
    fn part(&self, name: &'static str, cx: &mut VisualTestContext) -> Option<Point> {
        let threads = self.shell.read_with(cx, |s, _| s.threads.clone());
        threads.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        Some(cx.debug_bounds(name)?.center())
    }

    fn presses(&self, name: &'static str, cx: &mut VisualTestContext) {
        let at = self.part(name, cx).unwrap();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    /// Opens the menu of a row and chooses an entry with keys.
    fn menu_pick(&self, row: &'static str, keys: &str, cx: &mut VisualTestContext) {
        let at = self.part(row, cx).unwrap();
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        key(cx, keys);
    }

    /// Opens the menu of an open row and takes Close thread (third entry, after Rename and Snooze).
    fn menu(&self, row: &'static str, cx: &mut VisualTestContext) {
        self.menu_pick(row, "down down down enter", cx);
    }
}

type Point = gpui::Point<gpui::Pixels>;

#[gpui::test]
fn the_next_thread_comes_when_the_open_one_closes(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, "ctrl-2 ctrl-w");
    app.closes(TWO, false, cx);
    assert!(app.shows(THREE, cx));
    focused(cx, context::COMPOSER);
    assert_eq!(app.shown(cx), [ONE, THREE, FOUR]);
    // After the last one there is only the one before it.
    key(cx, "ctrl-3 ctrl-w");
    app.closes(FOUR, false, cx);
    assert!(app.shows(THREE, cx));
    key(cx, "ctrl-w");
    app.closes(THREE, false, cx);
    assert!(app.shows(ONE, cx));
    key(cx, "ctrl-w");
    app.closes(ONE, false, cx);
    assert_eq!(app.showing(cx), Some(Showing::New(thread(1).project)));
    assert!(app.shown(cx).is_empty());
    key(cx, "ctrl-w");
    assert_eq!(app.showing(cx), None);
    assert_eq!(app.asks(), []);
    key(cx, "ctrl-w");
    assert_eq!(app.showing(cx), None);
    assert_eq!(app.asks(), []);
    assert!(app.part("closed threads", cx).is_some());
}

#[gpui::test]
fn a_key_that_stays_down_closes_one_thread(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    let press = keys::pressed("ctrl-w");
    hold(cx, press.clone());
    app.closes(ONE, false, cx);
    assert!(app.shows(TWO, cx));
    hold(cx, press.clone());
    hold(cx, press.clone());
    assert_eq!(app.asks(), []);
    cx.simulate_event(gpui::KeyUpEvent { keystroke: press });
    key(cx, "ctrl-w");
    app.closes(TWO, false, cx);
}

#[gpui::test]
fn what_runs_is_stopped_only_when_the_person_agrees(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    for (i, keys) in [(1, "enter"), (2, "")] {
        let thread = ThreadId(i);
        key(cx, "ctrl-w");
        app.refuses(thread, ErrorCode::Busy, cx);
        assert!(app.dialog(cx));
        key(cx, "escape");
        assert!(!app.dialog(cx));
        assert!(app.shows(thread, cx));
        assert_eq!(app.asks(), []);

        key(cx, "ctrl-w");
        app.refuses(thread, ErrorCode::Busy, cx);
        // It is for the dialog now.
        key(cx, "ctrl-w");
        assert_eq!(app.asks(), []);
        if keys.is_empty() {
            app.presses("agree", cx);
        } else {
            key(cx, keys);
        }
        app.closes(thread, true, cx);
        assert!(!app.dialog(cx));
        assert!(app.shows(ThreadId(i + 1), cx));
    }
}

#[gpui::test]
fn a_thread_that_does_not_close_says_why(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, "ctrl-w");
    app.refuses(ONE, ErrorCode::Internal, cx);
    assert!(app.dialog(cx));
    // Nobody agreed to stop anything.
    key(cx, "enter");
    app.refuses(ONE, ErrorCode::Busy, cx);
    key(cx, "enter");
    app.closes(ONE, true, cx);
    assert!(!app.dialog(cx));

    let down = vec![Event::Down(Down::Lost("gone".into()))];
    app.store.update(cx, |s, cx| s.receive(down, cx));
    key(cx, "ctrl-w");
    assert!(app.dialog(cx));
    assert!(app.shows(TWO, cx));
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_menu_of_a_row_closes_that_one(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    app.opened(ONE, Transcript::default(), cx);
    app.menu("row 3", cx);
    app.closes(THREE, false, cx);
    assert!(app.shows(ONE, cx));
    assert_eq!(app.shown(cx), [ONE, TWO, FOUR]);
    assert_eq!(app.cursor(cx), Some(FOUR));
    app.menu("row 1", cx);
    app.closes(ONE, false, cx);
    assert!(app.shows(TWO, cx));
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn closed_threads_show_when_somebody_wants_them(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, some_closed(3, 5000));
    assert_eq!(app.shown(cx), [ONE, TWO, THREE]);
    app.presses("closed threads", cx);
    let all: Vec<_> = (1..=5000).map(ThreadId).collect();
    assert_eq!(app.shown(cx), all);
    assert!(app.part("row 4", cx).is_some(), "the first of them");
    app.menu_pick("row 4", "down down enter", cx);
    let reopens = |thread| Call::ReopenThread { thread };
    let id = app.asked_to(reopens(FOUR));
    app.push(ServerMsg::Thread(thread(4)), cx);
    app.reply(id, Reply::Done, cx);
    assert!(app.shows(FOUR, cx));
    app.presses("closed threads", cx);
    assert_eq!(app.shown(cx), [ONE, TWO, THREE, FOUR]);

    // The filter skips closed threads by default until Show closed is checked.
    key(cx, "ctrl-k 5 0 0 0");
    assert!(app.shown(cx).is_empty());
    assert!(app.part("show closed false", cx).is_some());
    assert!(app.part("filter count 0 of 4", cx).is_some());
    assert!(app.part("show closed matches", cx).is_some());
    app.presses("show closed false", cx);
    focused(cx, "Input");
    assert_eq!(app.shown(cx), [ThreadId(5000)]);
    assert!(app.part("show closed true", cx).is_some());
    assert!(app.part("filter count 1 of 5,000", cx).is_some());
    key(cx, "enter");
    assert!(app.shows(ThreadId(5000), cx));
    key(cx, "ctrl-k escape");
    assert_eq!(app.shown(cx), [ONE, TWO, THREE, FOUR]);
    assert!(app.part("show closed false", cx).is_some());
    key(cx, "ctrl-w");
    assert_eq!(app.asks(), [], "it is closed");
    app.presses("reopen", cx);
    let id = app.asked_to(reopens(ThreadId(5000)));
    app.push(ServerMsg::Thread(thread(5000)), cx);
    app.reply(id, Reply::Done, cx);
    assert!(app.part("reopen", cx).is_none());
    assert_eq!(app.shown(cx).last(), Some(&ThreadId(5000)));
}

#[gpui::test]
fn filter_show_closed_defaults_off_toggles_and_resets_on_escape(cx: &mut TestAppContext) {
    // Without closed threads, no Show closed toggle appears.
    let (app, cx) = setup(cx, snapshot(3));
    key(cx, "ctrl-k");
    assert!(app.part("show closed false", cx).is_none());
    key(cx, "i s s");
    assert!(app.part("show closed false", cx).is_none());
    assert!(app.part("filter count 3 of 3", cx).is_some());

    // With closed threads, Ctrl+K shows the toggle unchecked and hides closed threads by default.
    let (app, cx) = setup(cx, some_closed(2, 6));
    assert!(app.part("show closed false", cx).is_none());
    key(cx, "ctrl-k");
    assert!(app.part("show closed false", cx).is_some());
    key(cx, "i s s");
    assert_eq!(app.shown(cx), [ONE, TWO]);
    assert!(app.part("filter count 2 of 2", cx).is_some());
    assert!(app.part("show closed matches", cx).is_none());

    // Checking Show closed reveals closed matches without stealing focus from the filter input.
    app.presses("show closed false", cx);
    focused(cx, "Input");
    assert_eq!(
        app.shown(cx),
        [ONE, TWO, THREE, FOUR, ThreadId(5), ThreadId(6)]
    );
    assert!(app.part("filter count 6 of 6", cx).is_some());

    // Moving the cursor onto a closed thread and unchecking Show closed restores a valid cursor.
    key(cx, "down down down");
    assert_eq!(app.cursor(cx), Some(FOUR));
    app.presses("show closed true", cx);
    assert_eq!(app.shown(cx), [ONE, TWO]);
    assert_eq!(app.cursor(cx), Some(ONE));

    // When only closed threads match, the empty-state button enables Show closed and selects the first match.
    key(cx, "ctrl-a 6");
    assert!(app.shown(cx).is_empty());
    assert!(app.part("filter count 0 of 2", cx).is_some());
    assert!(app.part("show closed matches", cx).is_some());
    app.presses("show closed matches", cx);
    assert_eq!(app.shown(cx), [ThreadId(6)]);
    assert_eq!(app.cursor(cx), Some(ThreadId(6)));
    assert!(app.part("show closed true", cx).is_some());

    // When neither open nor closed threads match, no closed-matches button appears.
    app.presses("show closed true", cx);
    key(cx, "ctrl-a z z z");
    assert!(app.shown(cx).is_empty());
    assert!(app.part("show closed matches", cx).is_none());

    // Checking Show closed before typing includes closed threads as soon as the person types,
    // and backspacing to empty keeps it checked while editing.
    key(cx, "escape");
    assert!(app.part("show closed false", cx).is_some());
    app.presses("show closed false", cx);
    assert!(app.part("show closed true", cx).is_some());
    key(cx, "5");
    assert_eq!(app.shown(cx), [ThreadId(5)]);
    key(cx, "backspace 6");
    assert_eq!(app.shown(cx), [ThreadId(6)]);
    assert!(app.part("show closed true", cx).is_some());

    // Tabbing to Show closed lets the keyboard toggle it, and Escape clears and resets it.
    key(cx, "tab");
    focused(cx, context::BUTTON);
    key(cx, "space");
    assert!(app.part("show closed false", cx).is_some());
    assert!(app.shown(cx).is_empty());
    key(cx, "space");
    assert!(app.part("show closed true", cx).is_some());
    assert_eq!(app.shown(cx), [ThreadId(6)]);
    key(cx, "escape");
    focused(cx, "Input");
    assert!(app.part("show closed false", cx).is_some());
    assert_eq!(app.shown(cx), [ONE, TWO]);

    // Checking Show closed on an empty filter and pressing Escape resets it and hides the row.
    app.presses("show closed false", cx);
    assert!(app.part("show closed true", cx).is_some());
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    assert!(app.part("show closed true", cx).is_none());
    assert!(app.part("show closed false", cx).is_none());
    key(cx, "ctrl-k");
    assert!(app.part("show closed false", cx).is_some());
}

#[gpui::test]
fn reopening_the_last_closed_thread_resets_filter_show_closed(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, some_closed(1, 2));
    key(cx, "ctrl-k 2");
    assert!(app.shown(cx).is_empty());
    app.presses("show closed false", cx);
    assert_eq!(app.shown(cx), [TWO]);
    app.push(ServerMsg::Thread(thread(2)), cx);
    assert_eq!(app.shown(cx), [TWO]);
    assert!(app.part("show closed true", cx).is_none());
    assert!(app.part("show closed false", cx).is_none());
    // Closing another thread later starts with Show closed off again.
    app.push(ServerMsg::Thread(closed(2)), cx);
    assert!(app.shown(cx).is_empty());
    assert!(app.part("show closed false", cx).is_some());
}

#[gpui::test]
fn a_thread_that_somebody_else_closes_stays_in_view(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    app.push(ServerMsg::Thread(closed(1)), cx);
    assert!(app.shows(ONE, cx));
    assert_eq!(app.shown(cx), [TWO, THREE, FOUR]);
    key(cx, "ctrl-tab");
    assert!(app.shows(TWO, cx));
}

#[gpui::test]
fn only_closed_threads_are_there(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, some_closed(0, 3));
    assert_eq!(app.showing(cx), None);
    assert!(app.shown(cx).is_empty());
    app.presses("closed threads", cx);
    app.presses("row 2", cx);
    assert!(app.shows(TWO, cx));
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn rename_works_from_sidebar_menu_and_header_double_click(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    assert!(app.shows(ONE, cx));

    // Right-click a non-selected thread and pick the first menu entry (Rename thread).
    let at = app.part("row 2", cx).unwrap();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    key(cx, "down enter");
    focused(cx, context::RENAME);
    key(cx, "N e w enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Rename {
            thread: TWO,
            title: "New".into(),
        }
    );
    app.reply(id, Reply::Done, cx);
    assert!(!app.dialog(cx));

    // Double-click the header title to rename the open thread.
    let title = cx.debug_bounds("title").unwrap().center();
    cx.simulate_event(gpui::MouseDownEvent {
        position: title,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: title,
        click_count: 2,
        ..Default::default()
    });
    cx.run_until_parked();
    focused(cx, context::RENAME);
    key(cx, "O n e enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Rename {
            thread: ONE,
            title: "One".into(),
        }
    );
    app.reply(id, Reply::Done, cx);
    assert!(!app.dialog(cx));
}

#[gpui::test]
fn hovering_a_row_shows_highlights_newest_first_until_feature_is_off(cx: &mut TestAppContext) {
    let mut data = snapshot(2);
    data.threads[0].highlights = vec![
        bc_proto::Highlight {
            at: 2_000,
            text: "Newest highlight".into(),
        },
        bc_proto::Highlight {
            at: 1_000,
            text: "Older highlight".into(),
        },
    ];
    data.threads[0].highlights_more = 2;
    let (app, cx) = setup(cx, data);
    let at = app.part("row 1", cx).unwrap();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds("thread tip 1").is_some());
    assert!(cx.debug_bounds("highlight 1 0").is_some());
    let first = cx.debug_bounds("highlight 1 0").unwrap();
    let second = cx.debug_bounds("highlight 1 1").unwrap();
    assert!(first.top() < second.top());

    // Turning off Highlights keeps the tip without the highlights list.
    let mut off = std::collections::BTreeSet::new();
    off.insert(Feature::Highlights);
    app.push(ServerMsg::Off(off), cx);
    cx.simulate_mouse_move(gpui::point(px(0.), px(0.)), None, Modifiers::none());
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds("thread tip 1").is_some());
    assert!(cx.debug_bounds("highlight 1 0").is_none());
}

#[gpui::test]
fn closing_a_new_thread_returns_without_putting_it_in_closed(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, "ctrl-2 ctrl-n");
    assert_eq!(app.showing(cx), Some(Showing::New(thread(2).project)));
    key(cx, "ctrl-w");
    assert!(app.shows(TWO, cx));
    focused(cx, context::COMPOSER);
    assert_eq!(app.asks(), []);
    assert!(app.part("closed threads", cx).is_none());

    // Closing a new thread opened in another (even empty) project returns where the person came from.
    key(cx, "ctrl-shift-n e m p enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(3))));
    key(cx, "ctrl-w");
    assert!(app.shows(TWO, cx));
    assert_eq!(app.asks(), []);

    // Holding Ctrl+W closes the new thread only, not the thread underneath.
    key(cx, "ctrl-n");
    let press = keys::pressed("ctrl-w");
    hold(cx, press.clone());
    assert!(app.shows(TWO, cx));
    hold(cx, press.clone());
    hold(cx, press.clone());
    assert_eq!(app.asks(), []);
    cx.simulate_event(gpui::KeyUpEvent { keystroke: press });

    // If the thread before it closed meanwhile, fall back to an open thread of the project.
    key(cx, "ctrl-n");
    app.push(ServerMsg::Thread(closed(2)), cx);
    key(cx, "ctrl-w");
    assert!(app.shows(FOUR, cx));
    assert_eq!(app.asks(), []);
}

#[gpui::test]
fn closing_a_new_thread_when_all_threads_are_closed_returns_to_empty(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, some_closed(0, 3));
    assert_eq!(app.showing(cx), None);
    key(cx, "ctrl-shift-n enter");
    assert!(matches!(app.showing(cx), Some(Showing::New(_))));
    key(cx, "ctrl-w");
    assert_eq!(app.showing(cx), None);
    assert_eq!(app.asks(), []);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn closing_another_thread_from_its_menu_leaves_a_new_thread_open(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, "ctrl-n");
    let new = Some(Showing::New(thread(1).project));
    assert_eq!(app.showing(cx), new);
    app.menu("row 3", cx);
    app.closes(THREE, false, cx);
    assert_eq!(app.showing(cx), new);
    assert_eq!(app.shown(cx), [ONE, TWO, FOUR]);
}

#[gpui::test]
fn closing_a_new_thread_discards_its_draft_and_keeps_it_unsent(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    key(cx, "ctrl-n");
    let place = bc_proto::Place::NewIn(thread(1).project);
    let mut draft_id = None;
    while !app.sent.is_empty() {
        let (id, call) = next_call(&app.sent);
        if call == (Call::Draft { place }) {
            draft_id = Some(id);
        }
    }
    app.reply(draft_id.unwrap(), Reply::Draft(Default::default()), cx);
    key(cx, "h e l l o");
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
    let mut saved = false;
    while !app.sent.is_empty() {
        let (id, call) = next_call(&app.sent);
        if let Call::SaveDraft {
            place: p, prompt, ..
        } = call
            && p == place
            && prompt.prompt.text == "hello"
        {
            saved = true;
            app.reply(id, Reply::Done, cx);
        }
    }
    assert!(saved);

    key(cx, "ctrl-w");
    assert!(app.shows(ONE, cx));
    let mut kept = false;
    let mut cleared = false;
    while !app.sent.is_empty() {
        let (id, call) = next_call(&app.sent);
        match call {
            Call::CloseThread { .. } => panic!("must not close a thread"),
            Call::KeepUnsent { place: p, prompt } if p == place && prompt.text == "hello" => {
                kept = true;
                app.reply(id, Reply::Done, cx);
            }
            Call::SaveDraft {
                place: p, prompt, ..
            } if p == place && prompt.prompt.is_empty() => {
                cleared = true;
                app.reply(id, Reply::Done, cx);
            }
            _ => {}
        }
    }
    assert!(kept && cleared);

    // Reopening a new thread starts clean.
    key(cx, "ctrl-n");
    while !app.sent.is_empty() {
        let (id, call) = next_call(&app.sent);
        if call == (Call::Draft { place }) {
            app.reply(id, Reply::Draft(Default::default()), cx);
        }
    }
    let text = app.shell.read_with(cx, |s, cx| s.pane.read(cx).text(cx));
    assert_eq!(text, "");
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn snoozed_threads_move_to_snoozed_and_can_be_found_or_woken(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    assert!(app.part("snoozed threads", cx).is_none());
    assert!(app.part("closed threads", cx).is_none());

    // Ctrl+S snoozes the open thread and advances to the next open one.
    key(cx, "ctrl-2 ctrl-s");
    app.snoozes(TWO, cx);
    assert!(app.shows(THREE, cx));
    focused(cx, context::COMPOSER);
    assert_eq!(app.shown(cx), [ONE, THREE, FOUR]);
    assert!(app.part("snoozed threads", cx).is_some());

    // Holding Ctrl+S snoozes only one thread.
    let press = keys::pressed("ctrl-s");
    hold(cx, press.clone());
    app.snoozes(THREE, cx);
    assert!(app.shows(FOUR, cx));
    hold(cx, press.clone());
    assert_eq!(app.asks(), []);
    cx.simulate_event(gpui::KeyUpEvent { keystroke: press });

    // Snoozing from the row hover button works on the open thread.
    let at = app.part("row 4", cx).unwrap();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    app.presses("snooze row 4", cx);
    app.snoozes(FOUR, cx);
    assert!(app.shows(ONE, cx));
    assert_eq!(app.shown(cx), [ONE]);

    // Ctrl+J skips snoozed threads that finished in the background.
    let mut quiet = snoozed(2);
    quiet.unseen = true;
    app.push(ServerMsg::Thread(quiet), cx);
    key(cx, "ctrl-j");
    assert!(app.shows(ONE, cx));

    // Expanding Snoozed shows snoozed rows below open threads; clicking opens one with Unsnooze in header.
    app.presses("snoozed threads", cx);
    assert_eq!(app.shown(cx), [ONE, TWO, THREE, FOUR]);
    app.presses("row 2", cx);
    assert!(app.shows(TWO, cx));
    assert!(app.part("unsnooze", cx).is_some());

    // Pressing Ctrl+S on a snoozed thread unsnoozes it.
    key(cx, "ctrl-s");
    app.unsnoozes(TWO, cx);
    assert!(app.shows(TWO, cx));
    assert!(app.part("unsnooze", cx).is_none());

    // Collapsing Snoozed hides the remaining snoozed rows again.
    app.presses("snoozed threads", cx);
    assert_eq!(app.shown(cx), [ONE, TWO]);

    // Ctrl+K finds snoozed threads by default without needing Show closed.
    key(cx, "ctrl-k 4");
    assert!(app.part("snoozed threads", cx).is_none());
    assert_eq!(app.shown(cx), [FOUR]);
    key(cx, "enter");
    assert!(app.shows(FOUR, cx));
    key(cx, "ctrl-k escape");
    app.presses("unsnooze", cx);
    app.unsnoozes(FOUR, cx);
    assert_eq!(app.shown(cx), [ONE, TWO, FOUR]);

    // Right-click menu snoozes another thread and unsnoozes it from Snoozed.
    app.menu_pick("row 1", "down down enter", cx);
    app.snoozes(ONE, cx);
    assert!(app.shows(FOUR, cx));
    app.presses("snoozed threads", cx);
    app.menu_pick("row 1", "down down enter", cx);
    app.unsnoozes(ONE, cx);
    assert!(app.shows(ONE, cx));
}

#[gpui::test]
fn thousands_of_snoozed_and_closed_threads_work_in_flat_and_grouped_layouts(
    cx: &mut TestAppContext,
) {
    let mut data = snapshot(5000);
    for t in &mut data.threads[3..2500] {
        t.snoozed = Some(-t.id.0);
    }
    for t in &mut data.threads[2500..] {
        t.closed = Some(-t.id.0);
    }
    let (app, cx) = setup(cx, data);
    assert_eq!(app.shown(cx), [ONE, TWO, THREE]);
    assert!(app.part("snoozed threads", cx).is_some());
    assert!(app.part("closed threads", cx).is_some());

    // Expanding Snoozed reveals all 2,497 snoozed threads and scrolls to the first one.
    app.presses("snoozed threads", cx);
    assert_eq!(app.shown(cx).len(), 2500);
    assert!(app.part("row 4", cx).is_some());

    // Expanding Closed via the footer trash icon adds the 2,500 closed threads below them.
    app.presses("closed threads", cx);
    assert_eq!(app.shown(cx).len(), 5000);
    assert!(app.part("row 2501", cx).is_some());

    // Collapsing both leaves only the 3 open threads.
    app.presses("snoozed threads", cx);
    assert_eq!(app.shown(cx).len(), 2503);
    app.presses("closed threads", cx);
    assert_eq!(app.shown(cx), [ONE, TWO, THREE]);

    // Filter finds snoozed threads immediately, and footer trash toggles Show closed while filtering.
    key(cx, "ctrl-k 2 5 0 0");
    assert_eq!(app.shown(cx), [ThreadId(2500)]);
    key(cx, "ctrl-a 5 0 0 0");
    assert!(app.shown(cx).is_empty());
    app.presses("closed threads", cx);
    assert_eq!(app.shown(cx), [ThreadId(5000)]);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_project_is_snoozed_and_comes_back_with_all_its_threads(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(6));
    key(cx, GROUP);
    let all = [p(1), t(2), t(4), t(6), p(2), t(1), t(3), t(5)];
    assert_eq!(rows(&app, cx), all);
    key(cx, "ctrl-5");
    assert!(app.shows(THREE, cx));

    // The open thread is one of them, so the nearest one outside takes its place.
    menu(cx, "project 2", "down down enter");
    assert!(app.shows(THREE, cx));
    assert_eq!(app.does_all(cx), [5, 3, 1].map(snooze));
    assert!(app.shows(ThreadId(6), cx));
    focused(cx, context::COMPOSER);
    assert_eq!(rows(&app, cx), all[..4]);

    // With no thread left to show, the project gets a new one.
    menu(cx, "project 1", "down down enter");
    assert_eq!(app.does_all(cx), [6, 4, 2].map(snooze));
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1))));
    assert!(rows(&app, cx).is_empty());

    // In Snoozed they stay together and in their order.
    app.presses("snoozed threads", cx);
    assert_eq!(rows(&app, cx), [2, 4, 6, 1, 3, 5].map(t));

    // Any of them brings its project back, and the window shows the one that was open there last.
    menu(cx, "row 5", "down down down enter");
    assert_eq!(app.does_all(cx), [1, 3, 5].map(unsnooze));
    assert!(app.shows(THREE, cx));
    assert_eq!(rows(&app, cx), [p(2), t(1), t(3), t(5), t(2), t(4), t(6)]);

    // A question brings one back alone, and then the menu of its project has the others.
    let mut asks = thread(4);
    asks.state = State::Question;
    app.push(ServerMsg::Thread(asks), cx);
    assert!(app.shows(THREE, cx));
    menu(cx, "project 1", "down down down enter");
    assert_eq!(app.does_all(cx), [2, 6].map(unsnooze));
    assert!(app.shows(ThreadId(6), cx));
    assert_eq!(
        rows(&app, cx),
        [p(1), t(4), t(2), t(6), p(2), t(1), t(3), t(5)]
    );

    // What is not open stays out of it, and one that is snoozed alone has no entry for its project.
    menu(cx, "row 1", "down down enter");
    assert_eq!(app.does_all(cx), [snooze(1)]);
    menu(cx, "project 2", "down down enter");
    assert_eq!(app.asks().len(), 2);
    app.presses("snoozed threads", cx);
    menu(cx, "row 1", "down down down enter");
    app.asked_to(Call::CloseThread {
        thread: ONE,
        stop: false,
    });
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_snoozed_project_makes_way_for_the_next_one_in_every_layout(cx: &mut TestAppContext) {
    for (layout, next) in [(GROUP, 7), (TABS, 8), (BOTH, 7)] {
        let mut data = snapshot(9);
        for thread in &mut data.threads {
            thread.project = ProjectId(1 + (thread.id.0 - 1) / 3);
        }
        let (app, cx) = setup(cx, data);
        key(cx, layout);
        for id in [8, 2] {
            cx.dispatch_action(keys::OpenThread(ThreadId(id)));
            cx.run_until_parked();
        }
        menu(cx, "project 1", "down down enter");
        assert_eq!(app.does_all(cx), [3, 2, 1].map(snooze));
        assert!(app.shows(ThreadId(next), cx));
        assert!(!rows(&app, cx).contains(&p(1)));
        let open = if layout == GROUP {
            vec![]
        } else {
            vec![7, 8, 9]
        };
        assert_eq!(tabs(&app, cx), open);

        // Another one stays where it is while a project is snoozed beside it.
        menu(cx, "project 2", "down down enter");
        assert_eq!(app.does_all(cx), [6, 5, 4].map(snooze));
        assert!(app.shows(ThreadId(next), cx));
    }
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn thousands_of_threads_of_one_project_are_snoozed_together(cx: &mut TestAppContext) {
    let mut data = snapshot(5000);
    for thread in &mut data.threads {
        thread.project = ProjectId(if thread.id.0 > 5 { 2 } else { 1 });
    }
    let (app, cx) = setup(cx, data);
    key(cx, GROUP);
    let all = rows(&app, cx);
    assert_eq!(all.len(), 5002);
    menu(cx, "project 2", "down down enter");
    let calls = app.does_all(cx);
    assert!(calls.into_iter().eq((6..=5000).rev().map(snooze)));
    assert_eq!(rows(&app, cx), all[..6]);
    app.presses("snoozed threads", cx);
    assert!(rows(&app, cx)[6..].iter().copied().eq((6..=5000).map(t)));
    menu(cx, "row 6", "down down down enter");
    assert_eq!(app.does_all(cx).len(), 4995);
    assert!(rows(&app, cx) == all);
}
