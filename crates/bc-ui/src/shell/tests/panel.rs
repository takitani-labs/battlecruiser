use super::shortcuts::{ONE, TWO};
use super::*;
use crate::panel::tests::{Filtered, Log, Sample};
use crate::panel::{TABS, Tab, View};
use bc_proto::{
    Activity, Append, Ask, AskId, Change, Content, Item, ItemId, Live, Model, OpenAsk, Pending,
    PendingState, RequestId, Status, Transcript, Turn, TurnId,
};
use gpui::{MouseButton, Pixels};
use std::rc::Rc;
use std::time::Duration;

pub(super) const WIDE: f32 = 1600.;
/// The window beside another one on the same screen.
pub(super) const TILED: f32 = 929.;

pub(super) const SAMPLE: &str = "ctrl-shift-8";
const CONSOLE: &str = "ctrl-shift-9";

fn open(cx: &mut TestAppContext, width: f32) -> (Fixture, Log, &mut VisualTestContext) {
    let log = Log::default();
    cx.update(|cx| cx.set_global(log.clone()));
    let (app, cx) = setup(cx, snapshot(5));
    resize(cx, width);
    app.opened(ONE, long(ONE), cx);
    // What another window did when this one came.
    log.take();
    (app, log, cx)
}

pub(super) fn text(turn: TurnId, id: i64) -> Item {
    Item {
        id: ItemId(id),
        turn: Some(turn),
        at: 1,
        ended: Some(2),
        status: Status::Done,
        content: Content::Text(format!("Line {id}.")),
        parts: vec![],
    }
}

/// More than fits into the window.
pub(super) fn long(thread: ThreadId) -> Transcript {
    let turn = TurnId(thread.0);
    let mut t = Transcript::default();
    t.page.turns.push(Turn {
        id: turn,
        account: Some(AccountId(1)),
        by_agent: false,
        at: 0,
        end: None,
    });
    t.page.items = (1..=200).map(|i| text(turn, thread.0 * 1000 + i)).collect();
    t
}

pub(super) fn resize(cx: &mut VisualTestContext, width: f32) {
    cx.simulate_resize(size(px(width), px(713.)));
    cx.run_until_parked();
}

pub(super) fn width(cx: &mut VisualTestContext, name: &'static str) -> Option<f32> {
    cx.debug_bounds(name).map(|b| b.size.width.into())
}

pub(super) fn press(cx: &mut VisualTestContext, name: &'static str) {
    let at = cx.debug_bounds(name).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
}

pub(super) fn asking(thread: ThreadId) -> Transcript {
    let mut t = long(thread);
    t.live.asks.push(OpenAsk {
        id: AskId(8),
        ask: Ask::Approval {
            title: "Run a command".into(),
            subject: "ls".into(),
            reason: String::new(),
        },
    });
    t
}

fn drag(cx: &mut VisualTestContext, by: f32) {
    let from = cx.debug_bounds("edge").unwrap().center();
    let to = from + point(px(by), px(0.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    // The first move starts it.
    for _ in 0..2 {
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    }
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

mod kept;
mod keyboard;
mod sight;

impl Fixture {
    pub fn tab(&self, cx: &VisualTestContext) -> Option<Tab> {
        self.shell
            .read_with(cx, |s, _| s.panel.made().and(s.panel.tab()))
    }

    fn sample(&self, cx: &VisualTestContext) -> Entity<Sample> {
        let view = self
            .shell
            .read_with(cx, |s, _| s.panel.made().unwrap().view());
        view.downcast().unwrap()
    }

    pub fn draft(&self, cx: &VisualTestContext) -> String {
        self.shell.read_with(cx, |s, cx| s.pane.read(cx).text(cx))
    }

    pub fn fault(&self, cx: &VisualTestContext) -> Option<String> {
        self.shell.read_with(cx, |s, cx| s.pane.read(cx).fault())
    }

    /// The row at the top, and how much of it is above.
    pub fn at(&self, cx: &VisualTestContext) -> (usize, Pixels) {
        self.shell.read_with(cx, |s, cx| s.pane.read(cx).at(cx))
    }

    pub fn live(&self, live: Live, cx: &mut VisualTestContext) {
        let change = Change {
            thread: ONE,
            turns: vec![],
            items: vec![],
            removed: vec![],
            live: Some(live),
        };
        self.push(ServerMsg::Change(change), cx);
    }

    fn put<V: View>(&self, cx: &mut VisualTestContext) {
        cx.update(|w, cx| self.shell.update(cx, |s, cx| s.panel.put::<V>(w, cx)));
        self.shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }

    /// One more in the first thread.
    pub fn say(&self, cx: &mut VisualTestContext) {
        let thread = self.store.update(cx, |s, cx| s.conversation(ONE, cx));
        let count = thread.read_with(cx, |t, _| t.transcript().map_or(0, |t| t.page.items.len()));
        let change = Change {
            thread: ONE,
            turns: vec![],
            items: vec![text(TurnId(1), 5000 + count as i64)],
            removed: vec![],
            live: None,
        };
        self.push(ServerMsg::Change(change), cx);
    }
}

#[gpui::test]
fn it_stands_beside_the_conversation_only_where_both_have_room(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    assert_eq!(width(cx, "panel"), None);
    key(cx, SAMPLE);
    assert_eq!(width(cx, "panel"), Some(540.));
    assert_eq!(width(cx, "transcript"), Some(WIDE - 304. - 540.));
    // The content has exactly 960, and both have what is left of it.
    resize(cx, 304. + 960.);
    assert_eq!(width(cx, "panel"), Some(480.));
    assert_eq!(width(cx, "transcript"), Some(480.));
    resize(cx, 304. + 959.);
    assert_eq!(width(cx, "panel"), Some(959.));
    assert_eq!(width(cx, "transcript"), None);
    assert_eq!(width(cx, "field"), None);
    assert!(cx.debug_bounds("title").is_some());
    // Without its sidebar this window has the room.
    key(cx, "ctrl-b");
    assert_eq!(width(cx, "panel"), Some(540.));
    assert_eq!(width(cx, "transcript"), Some(304. + 959. - 540.));
    key(cx, "ctrl-b");
    assert_eq!(width(cx, "transcript"), None);
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::PANEL);
}

#[gpui::test]
fn its_border_goes_as_far_as_both_can_be_read(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    drag(cx, -40.);
    assert_eq!(width(cx, "panel"), Some(580.));
    focused(cx, "Sample");
    drag(cx, -2000.);
    assert_eq!(width(cx, "transcript"), Some(480.));
    assert_eq!(width(cx, "panel"), Some(WIDE - 304. - 480.));
    drag(cx, 2000.);
    assert_eq!(width(cx, "panel"), Some(400.));
    drag(cx, -300.);
    assert_eq!(width(cx, "panel"), Some(700.));
    // Less room makes it narrower for as long as that lasts.
    resize(cx, 304. + 1000.);
    assert_eq!(width(cx, "panel"), Some(520.));
    resize(cx, TILED);
    assert_eq!(width(cx, "panel"), Some(TILED - 304.));
    assert!(cx.debug_bounds("edge").is_none());
    resize(cx, WIDE);
    assert_eq!(width(cx, "panel"), Some(700.));
    key(cx, SAMPLE);
    assert_eq!(app.tab(cx), None);
    key(cx, "ctrl-2 ctrl-shift-9");
    assert_eq!(width(cx, "panel"), Some(700.));
}

#[gpui::test]
fn a_drag_starts_only_at_the_border_and_ends_with_the_button(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    drag(cx, 40.);
    let edge = cx.debug_bounds("edge").unwrap().center();
    for by in [-200., 100.] {
        cx.simulate_mouse_move(edge + point(px(by), px(0.)), None, Modifiers::none());
    }
    assert_eq!(width(cx, "panel"), Some(500.));
}

#[gpui::test]
fn each_key_opens_goes_to_and_closes_its_tab(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, _, cx) = open(cx, size);
        for (from, part) in [
            ("", context::COMPOSER),
            ("shift-f6", context::TRANSCRIPT),
            ("f6", context::SIDEBAR),
            ("ctrl-k", "Input"),
        ] {
            for (this, tab, inside) in [
                (SAMPLE, Tab::Sample, "Sample"),
                (CONSOLE, Tab::Console, context::TERMINAL),
            ] {
                key(cx, from);
                focused(cx, part);
                key(cx, this);
                assert_eq!(app.tab(cx), Some(tab));
                focused(cx, inside);
                key(cx, this);
                assert_eq!(app.tab(cx), None);
                focused(cx, part);
                key(cx, "ctrl-1");
            }
        }
    }
}

#[gpui::test]
fn a_key_goes_to_a_tab_that_is_open_elsewhere(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, _, cx) = open(cx, size);
        key(cx, &format!("{SAMPLE} ctrl-k"));
        focused(cx, context::SIDEBAR);
        key(cx, SAMPLE);
        focused(cx, "Sample");
        // From inside another tab, a terminal too, it changes the tab.
        key(cx, CONSOLE);
        focused(cx, context::TERMINAL);
        key(cx, SAMPLE);
        focused(cx, "Sample");
        assert_eq!(app.tab(cx), Some(Tab::Sample));
        key(cx, SAMPLE);
        assert_eq!(app.tab(cx), None);
        focused(cx, context::SIDEBAR);
    }
}

#[gpui::test]
fn a_key_that_stays_down_opens_it_once(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    for _ in 0..4 {
        hold(cx, keys::pressed(SAMPLE));
        assert_eq!(app.tab(cx), Some(Tab::Sample));
    }
}

#[gpui::test]
fn escape_goes_back_a_step_then_out(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    let deep = |app: &Fixture, cx: &mut VisualTestContext| {
        app.sample(cx).update(cx, |s, _| s.deep = true);
        key(cx, "escape");
        focused(cx, "Sample");
    };
    key(cx, "shift-f6");
    key(cx, SAMPLE);
    deep(&app, cx);
    key(cx, "escape");
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::COMPOSER);
    resize(cx, TILED);
    focused(cx, context::COMPOSER);
    key(cx, SAMPLE);
    deep(&app, cx);
    key(cx, "escape");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    assert!(app.sent.is_empty(), "it stops no turn");
}

#[gpui::test]
fn a_terminal_gets_every_key_but_those_of_the_tabs(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, log, cx) = open(cx, size);
        key(cx, CONSOLE);
        log.take();
        key(cx, "a escape ctrl-n ctrl-c f6 enter tab shift-tab");
        assert_eq!(
            log.take(),
            ["a", "escape", "n", "c", "f6", "enter", "tab", "tab"].map(|key| format!("key {key}"))
        );
        focused(cx, context::TERMINAL);
        assert_eq!(app.draft(cx), "");
        key(cx, CONSOLE);
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn f6_goes_through_what_is_on_the_screen(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    let round = |cx: &mut VisualTestContext, step: &str, parts: &[&str]| {
        for part in parts {
            key(cx, step);
            focused(cx, part);
        }
    };
    let all = [
        context::SIDEBAR,
        context::TRANSCRIPT,
        context::COMPOSER,
        context::PANEL,
    ];
    round(cx, "f6", &all);
    let back = [
        context::COMPOSER,
        context::TRANSCRIPT,
        context::SIDEBAR,
        context::PANEL,
    ];
    round(cx, "shift-f6", &back);
    key(cx, "ctrl-b");
    round(cx, "f6", &all[1..]);
    key(cx, "ctrl-b");
    resize(cx, TILED);
    for step in ["f6", "shift-f6"] {
        round(cx, step, &[context::SIDEBAR, context::PANEL]);
    }
    // Its sidebar floats, and goes when the focus does.
    resize(cx, 700.);
    round(cx, "f6", &[context::PANEL]);
    key(cx, "ctrl-b");
    focused(cx, context::SIDEBAR);
    round(cx, "f6", &[context::PANEL]);
    assert!(!app.visible(cx));
}

#[gpui::test]
fn the_conversation_comes_back_as_it_was(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, "d r a f t pageup pageup");
    let at = app.at(cx);
    assert!(at.0 > 0 && at.0 < 190, "{at:?}");
    for (to, part) in [("", context::COMPOSER), ("shift-f6", context::TRANSCRIPT)] {
        key(cx, to);
        for close in [SAMPLE, "escape"] {
            key(cx, SAMPLE);
            assert_eq!(width(cx, "transcript"), None);
            // What comes meanwhile stands below.
            app.say(cx);
            key(cx, close);
            assert_eq!(app.at(cx), at);
            assert_eq!(app.draft(cx), "draft");
            focused(cx, part);
        }
    }
    key(cx, "s");
    assert_eq!(app.draft(cx), "drafts");
}

#[gpui::test]
fn it_goes_and_comes_with_the_room(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, &format!("{SAMPLE} f6 f6"));
    focused(cx, context::TRANSCRIPT);
    let at = app.at(cx);
    for (size, tab) in [(TILED, None), (WIDE, Some(Tab::Sample))] {
        resize(cx, size);
        assert_eq!(app.tab(cx), tab);
        focused(cx, context::TRANSCRIPT);
        assert_eq!(app.at(cx), at);
    }
    // Who is in it takes it along over the conversation.
    key(cx, SAMPLE);
    for size in [TILED, WIDE] {
        resize(cx, size);
        focused(cx, "Sample");
    }
    // The sidebar takes the room, and gives it back.
    resize(cx, 1200.);
    for _ in 0..4 {
        key(cx, "ctrl-b");
        focused(cx, "Sample");
    }
    key(cx, "ctrl-b escape ctrl-k");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::SIDEBAR);
    key(cx, "ctrl-b");
    for tab in [Some(Tab::Sample), None, Some(Tab::Sample)] {
        assert_eq!(app.tab(cx), tab);
        focused(cx, context::COMPOSER);
        key(cx, "ctrl-b");
    }
    // In a small window it floats over the panel.
    resize(cx, 700.);
    key(cx, SAMPLE);
    focused(cx, "Sample");
    key(cx, "ctrl-b");
    focused(cx, context::SIDEBAR);
    key(cx, "escape");
    focused(cx, "Sample");
    assert_eq!(app.tab(cx), Some(Tab::Sample));
}

#[gpui::test]
fn the_way_back_is_never_an_old_one(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, &format!("{SAMPLE} f6"));
    focused(cx, context::SIDEBAR);
    key(cx, "f6 escape");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    resize(cx, WIDE);
    key(cx, &format!("ctrl-k {SAMPLE} escape"));
    focused(cx, context::COMPOSER);
    press(cx, "panel");
    focused(cx, "Sample");
    key(cx, SAMPLE);
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn words_that_come_back_under_it_stand_before_the_caret(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    let pending = |state| Live {
        activity: Activity::Working,
        pending: vec![Pending {
            request: RequestId::from_u128(1),
            prompt: "first".to_string().into(),
            state,
        }],
        ..Default::default()
    };
    app.live(pending(PendingState::Waiting), cx);
    key(cx, &format!("s e c o n d {SAMPLE} ctrl-."));
    assert!(matches!(app.call().1, Call::Stop { .. }));
    app.live(pending(PendingState::NotSent), cx);
    let (id, call) = app.call();
    assert!(matches!(call, Call::TakeBack { .. }), "{call:?}");
    app.reply(id, Reply::Done, cx);
    key(cx, "escape s");
    let draft = app.draft(cx);
    assert!(draft.starts_with("first"), "{draft}");
    assert!(draft.ends_with("seconds"), "{draft}");
}

#[gpui::test]
fn it_follows_the_open_thread(cx: &mut TestAppContext) {
    let (app, log, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    assert_eq!(log.take(), ["made 1", "shown 1", "opened 1", "drawn 1"]);
    key(cx, "ctrl-2");
    let after = log.take();
    assert_eq!(after[..3], ["hidden 1", "made 2", "shown 2"]);
    assert!(after[3..].iter().all(|what| what == "drawn 2"));
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::COMPOSER);
    app.opened(TWO, long(TWO), cx);
    // Nothing holds on to the thread before.
    app.say(cx);
    assert!(!log.take().contains(&"heard 1".to_string()));
    // A new thread has nothing to show yet, and once there is one again it is back.
    key(cx, "ctrl-n");
    assert_eq!((app.tab(cx), width(cx, "panel")), (None, None));
    focused(cx, context::COMPOSER);
    key(cx, SAMPLE);
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-1");
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn whoever_chooses_a_thread_sees_its_conversation(cx: &mut TestAppContext) {
    for (go, to) in [
        ("ctrl-tab", TWO),
        ("ctrl-2", TWO),
        ("f6 down enter", TWO),
        ("ctrl-n ctrl-2", TWO),
        ("ctrl-2 ctrl-1", ONE),
        ("click", TWO),
    ] {
        let (app, log, cx) = open(cx, TILED);
        key(cx, SAMPLE);
        log.take();
        if go == "click" {
            click(cx, 50., 220.);
        } else {
            key(cx, go);
        }
        assert_eq!(app.showing(cx), Some(Showing::Thread(to)), "{go}");
        assert_eq!(app.tab(cx), None, "{go}");
        let mut heard = log.take();
        heard.retain(|what| what != "drawn 1");
        assert_eq!(heard, ["hidden 1"], "{go}");
        assert!(width(cx, "transcript").is_some());
        key(cx, "h i");
        assert_eq!(app.draft(cx), "hi");
        // The tab is back with the room, for the thread that is open by then.
        resize(cx, WIDE);
        let shown = [format!("made {}", to.0), format!("shown {}", to.0)];
        assert_eq!(log.take()[..2], shown, "{go}");
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn a_new_thread_starts_with_its_answer_in_sight(cx: &mut TestAppContext) {
    for (size, tab) in [(WIDE, Some(Tab::Sample)), (TILED, None)] {
        let (app, _, cx) = open(cx, size);
        key(cx, &format!("{SAMPLE} ctrl-n g o enter"));
        let (id, call) = app.call();
        assert!(matches!(call, Call::StartInteractive { .. }), "{call:?}");
        app.push(ServerMsg::Thread(thread(9)), cx);
        app.reply(id, Reply::Thread(ThreadId(9)), cx);
        assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(9))));
        assert_eq!(app.tab(cx), tab);
        assert!(width(cx, "transcript").is_some());
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn a_hidden_tab_does_nothing_and_comes_back_as_it_was(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, log, cx) = open(cx, size);
        app.say(cx);
        assert!(log.take().is_empty(), "nobody has opened it");
        key(cx, SAMPLE);
        app.sample(cx).update(cx, |s, _| s.deep = true);
        for (hide, show) in [(CONSOLE, SAMPLE), (SAMPLE, SAMPLE)] {
            log.take();
            key(cx, hide);
            app.say(cx);
            assert_eq!(log.take(), ["hidden 1"]);
            key(cx, show);
            assert_eq!(log.take(), ["shown 1", "opened 1", "drawn 1"]);
            assert!(app.sample(cx).read_with(cx, |s, _| s.deep));
        }
    }
}

#[gpui::test]
fn it_draws_only_what_changed(cx: &mut TestAppContext) {
    let (app, log, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    log.take();
    let conversation = |cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, cx| s.pane.read(cx).last_frame(cx))
    };
    let mut last = conversation(cx);
    for _ in 0..50 {
        app.say(cx);
        let next = conversation(cx);
        assert!(!Rc::ptr_eq(&last, &next));
        last = next;
    }
    assert_eq!(log.take(), vec!["heard 1"; 50]);
    let draw = |cx: &mut VisualTestContext| {
        app.sample(cx).update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    };
    // The conversation looks at itself once more after its last change.
    draw(cx);
    log.take();
    let last = conversation(cx);
    (0..50).for_each(|_| draw(cx));
    assert_eq!(log.take(), vec!["drawn 1"; 50]);
    assert!(Rc::ptr_eq(&last, &conversation(cx)));
}

#[gpui::test]
fn it_draws_nothing_while_nothing_happens(cx: &mut TestAppContext) {
    // The clock of a window that is open counts too, so the quiet one comes first.
    for (size, keys) in [
        (TILED, SAMPLE),
        (1200., "ctrl-b ctrl-shift-8 ctrl-k escape"),
        (WIDE, SAMPLE),
    ] {
        let (app, log, cx) = open(cx, size);
        // The conversation counts the seconds of its turn, but not under the panel.
        let live = Live {
            activity: Activity::Working,
            ..Default::default()
        };
        app.live(live, cx);
        key(cx, keys);
        log.take();
        let before = FRAMES.get();
        for _ in 0..10 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
        assert!(log.take().is_empty());
        assert_eq!(FRAMES.get() > before, size == WIDE);
        let counts = app.shell.read_with(cx, |s, cx| s.pane.read(cx).counts(cx));
        assert_eq!(counts, size == WIDE);
    }
}

#[gpui::test]
fn a_covered_conversation_streams_without_a_frame(cx: &mut TestAppContext) {
    let (app, log, cx) = open(cx, TILED);
    let mut running = text(TurnId(1), 9000);
    running.ended = None;
    running.status = Status::Running;
    let change = Change {
        thread: ONE,
        turns: vec![],
        items: vec![running],
        removed: vec![],
        live: None,
    };
    app.push(ServerMsg::Change(change), cx);
    key(cx, SAMPLE);
    log.take();
    let mut at = "Line 9000.".len();
    let before = FRAMES.get();
    for i in 0..500 {
        let text = format!(" Word {i}.");
        let append = Append {
            thread: ONE,
            item: ItemId(9000),
            at: at as u64,
            text: text.clone(),
        };
        at += text.len();
        app.push(ServerMsg::Append(append), cx);
    }
    assert_eq!(FRAMES.get(), before);
    assert_eq!(log.take(), vec!["heard 1"; 500]);
    // What the tab says is still right.
    app.say(cx);
    assert!(FRAMES.get() > before);
}

#[gpui::test]
fn a_dialog_over_it_gives_the_focus_back(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, _, cx) = open(cx, size);
        key(cx, SAMPLE);
        for dialog in ["ctrl-/", "f2", "ctrl-shift-n", "ctrl-shift-p"] {
            key(cx, dialog);
            assert!(app.dialog(cx));
            key(cx, &format!("{SAMPLE} {CONSOLE} ctrl-shift-p"));
            assert_eq!(app.tab(cx), Some(Tab::Sample));
            key(cx, "escape");
            assert!(!app.dialog(cx));
            focused(cx, "Sample");
        }
        // And leaves the keys of the tabs as they were.
        key(cx, CONSOLE);
        focused(cx, context::TERMINAL);
        key(cx, "ctrl-shift-p");
        assert!(app.dialog(cx));
        key(cx, "escape");
        focused(cx, context::TERMINAL);
        key(cx, CONSOLE);
        assert_eq!(app.tab(cx), None);
        focused(cx, context::COMPOSER);
    }
    // The room goes while the dialog is open.
    let (app, _, cx) = open(cx, WIDE);
    key(cx, &format!("{SAMPLE} ctrl-/"));
    resize(cx, TILED);
    key(cx, "escape");
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, "Sample");
    // It goes and comes.
    for sizes in [&[TILED][..], &[TILED, WIDE]] {
        let (app, _, cx) = open(cx, WIDE);
        key(cx, &format!("{SAMPLE} escape ctrl-/"));
        sizes.iter().for_each(|size| resize(cx, *size));
        key(cx, "escape");
        focused(cx, context::COMPOSER);
        assert_eq!(app.tab(cx).is_some(), sizes.len() == 2);
        resize(cx, WIDE);
        focused(cx, context::COMPOSER);
        assert_eq!(app.tab(cx), Some(Tab::Sample));
    }
}

#[gpui::test]
fn letters_go_to_the_composer_only_when_it_is_there(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, &format!("{SAMPLE} a b"));
    assert_eq!(app.draft(cx), "");
    focused(cx, "Sample");
    key(cx, "f6 c");
    assert_eq!(app.draft(cx), "");
    resize(cx, WIDE);
    key(cx, SAMPLE);
    focused(cx, "Sample");
    key(cx, "d");
    assert_eq!(app.draft(cx), "d");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn what_shows_in_the_conversation_uncovers_it(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, &format!("{SAMPLE} ctrl-shift-a"));
    assert_eq!(app.tab(cx), None);
    focused(cx, context::PICKER);
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    // The next thread that needs somebody, and then its own question.
    app.push(
        ServerMsg::Thread(Thread {
            state: State::Approval,
            ..thread(2)
        }),
        cx,
    );
    key(cx, &format!("{SAMPLE} ctrl-j"));
    assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
    assert_eq!(app.tab(cx), None);
    app.opened(TWO, asking(TWO), cx);
    focused(cx, context::CARD);
    key(cx, SAMPLE);
    focused(cx, "Sample");
    key(cx, "ctrl-j");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::CARD);
    // Beside the conversation it covers nothing.
    resize(cx, WIDE);
    key(cx, &format!("{SAMPLE} ctrl-j"));
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::CARD);
}

#[gpui::test]
fn a_thread_with_news_is_seen_at_once(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    let news = Thread {
        unseen: true,
        ..thread(2)
    };
    app.push(ServerMsg::Thread(news), cx);
    key(cx, &format!("{SAMPLE} ctrl-j"));
    assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn a_question_that_loads_leaves_the_focus_in_the_panel(cx: &mut TestAppContext) {
    for (go, part) in [("", context::CARD), (SAMPLE, "Sample")] {
        let (app, _, cx) = open(cx, WIDE);
        app.push(
            ServerMsg::Thread(Thread {
                state: State::Approval,
                ..thread(2)
            }),
            cx,
        );
        key(cx, &format!("ctrl-j {go}"));
        app.opened(TWO, asking(TWO), cx);
        focused(cx, part);
    }
}

#[gpui::test]
fn a_click_beside_the_tabs_changes_nothing(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    drag(cx, -300.);
    let [last, close] = [
        "tab Console with a name that is far too long",
        "close panel",
    ]
    .map(|name| cx.debug_bounds(name).unwrap());
    let empty = (last.right() + close.left()) / 2.;
    assert!(last.right() < empty && empty < close.left());
    for part in ["Sample", context::COMPOSER] {
        focused(cx, part);
        click(cx, empty.into(), close.center().y.into());
        focused(cx, part);
        key(cx, "escape");
    }
    assert_eq!(app.tab(cx), Some(Tab::Sample));
}

#[gpui::test]
fn the_buttons_open_and_close_it(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, _, cx) = open(cx, size);
        press(cx, "show Sample");
        assert_eq!(app.tab(cx), Some(Tab::Sample));
        focused(cx, "Sample");
        press(cx, "show Console with a name that is far too long");
        focused(cx, context::TERMINAL);
        press(cx, "tab Sample");
        press(cx, "tab Sample");
        assert_eq!(app.tab(cx), Some(Tab::Sample));
        focused(cx, "Sample");
        press(cx, "show Sample");
        assert_eq!(app.tab(cx), None);
        focused(cx, context::COMPOSER);
        press(cx, "show Sample");
        press(cx, "close panel");
        assert_eq!(app.tab(cx), None);
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn a_narrow_panel_keeps_its_buttons(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    let icon = px(32.);
    let console = "tab Console with a name that is far too long";
    drag(cx, -300.);
    assert!(cx.debug_bounds(console).unwrap().size.width > icon);
    drag(cx, 2000.);
    let [panel, open, other, close] =
        ["panel", "tab Sample", console, "close panel"].map(|name| cx.debug_bounds(name).unwrap());
    assert_eq!(panel.size.width, px(400.));
    // Only the tab in sight has a name now.
    assert_eq!(other.size.width, icon);
    assert!(panel.left() < open.left() && open.right() < other.left());
    assert!(other.right() < close.left() && close.right() < panel.right());
}

#[gpui::test]
fn the_path_gives_way_before_the_title(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    let header = |cx: &mut VisualTestContext| {
        let title = cx.debug_bounds("title").unwrap();
        let path = cx.debug_bounds("path").unwrap();
        let button = cx.debug_bounds("show Sample").unwrap();
        assert!(title.right() < button.left());
        // In sight it stands in the line of the title.
        let seen = path.top() < title.bottom();
        assert!(!seen || (title.right() < path.left() && path.right() < button.left()));
        (title.size.width, seen)
    };
    let (short, seen) = header(cx);
    assert!(seen);
    let mut longer = thread(1);
    longer.title = "A title of some length".repeat(3);
    app.push(ServerMsg::Thread(longer.clone()), cx);
    let (long, seen) = header(cx);
    assert!(long > short && !seen);
    longer.title = longer.title.repeat(100);
    app.push(ServerMsg::Thread(longer.clone()), cx);
    assert!(header(cx).0 >= long);
    // Of a path that a few letters are left of, nothing is.
    for letters in 5..90 {
        longer.title = "x".repeat(letters);
        app.push(ServerMsg::Thread(longer.clone()), cx);
        let (_, seen) = header(cx);
        assert!(!seen || width(cx, "path").unwrap() >= 80.);
    }
}

#[gpui::test]
fn the_list_of_keys_has_every_tab(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(1));
    key(cx, "ctrl-/");
    for about in TABS {
        let row = format!("key {}", about.key).leak();
        assert!(cx.debug_bounds(row).is_some(), "{row}");
        let key = about.key.to_ascii_lowercase().replace('+', "-");
        assert!(key.starts_with("ctrl-shift-"), "{key}");
        let key = keys::pressed(&key);
        let bound = cx.read(|cx| cx.all_bindings_for_input(&[key]));
        let [binding] = &bound[..] else {
            panic!("{} has {} meanings", about.key, bound.len())
        };
        assert!(
            binding
                .action()
                .partial_eq(&keys::OpenTab(about.tab) as &dyn gpui::Action)
        );
    }
}

#[gpui::test]
fn tab_names_fit_whole_with_counts_and_with_or_without_the_sidebar(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let open = Transcript {
        subagents: vec![super::subagents::agent(2000, 0, Status::Running)],
        ..Default::default()
    };
    app.opened(ONE, open, cx);
    let tabs: Vec<_> = TABS
        .iter()
        .filter(|about| !matches!(about.tab, Tab::Sample | Tab::Console))
        .map(|about| {
            let button: &'static str = format!("tab {}", about.name).leak();
            let name: &'static str = format!("name {}", about.name).leak();
            (about.tab, button, name)
        })
        .collect();
    let show = |cx: &mut VisualTestContext, shown, hidden| {
        cx.update(|window, cx| {
            app.shell.update(cx, |s, cx| {
                s.hidden = hidden;
                s.panel.width = px(1600.);
                s.open_tab(shown, window, cx);
                s.panel.numbered_tabs();
            })
        });
        cx.run_until_parked();
    };
    resize(cx, 2200.);
    show(cx, Tab::Prompts, true);
    let names: Vec<_> = tabs
        .iter()
        .map(|&(_, _, name)| cx.debug_bounds(name).unwrap().size.width)
        .collect();
    let fits = |cx: &mut VisualTestContext, shown| {
        for width in (640..=1600).step_by(10).chain([1078]) {
            cx.simulate_resize(size(px(width as f32), px(697.)));
            cx.run_until_parked();
            let row = cx.debug_bounds("tab row").unwrap();
            let mut buttons = vec![
                cx.debug_bounds("way out").unwrap(),
                cx.debug_bounds("close panel").unwrap(),
            ];
            let mut named = 0;
            for (&(tab, button, name), &needed) in tabs.iter().zip(&names) {
                let bounds = cx.debug_bounds(button).unwrap();
                buttons.push(bounds);
                if let Some(label) = cx.debug_bounds(name) {
                    named += 1;
                    assert_eq!(label.size.width, needed, "{width} {name}");
                    assert!(label.left() >= bounds.left() && label.right() <= bounds.right());
                } else {
                    assert_ne!(tab, shown, "{width} {name}");
                }
            }
            assert!(named == 1 || named == tabs.len());
            for (i, b) in buttons.iter().enumerate() {
                assert!(
                    b.left() >= row.left()
                        && b.right() <= row.right()
                        && b.top() >= row.top()
                        && b.bottom() <= row.bottom(),
                    "{width} {shown:?} {b:?} outside {row:?}"
                );
                for other in &buttons[..i] {
                    assert!(
                        b.right() <= other.left()
                            || b.left() >= other.right()
                            || b.top() >= other.bottom()
                            || b.bottom() <= other.top(),
                        "{width} {shown:?} {b:?} overlaps {other:?}"
                    );
                }
            }
        }
    };
    for hidden in [false, true] {
        for &(shown, _, _) in &tabs {
            show(cx, shown, hidden);
            fits(cx, shown);
        }
    }
    app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
    cx.update(|window, cx| {
        app.shell.update(cx, |s, cx| {
            s.open_subagent(ItemId(2000), window, cx);
            assert_eq!(s.panel.guest, Some(Tab::Subagents));
            s.panel.numbered_tabs();
        })
    });
    fits(cx, Tab::Subagents);
}
