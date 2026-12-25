//! What a tab hears, what the frame says around it, and what it must not hide.

use super::*;
use crate::link::{Down, Event};
use bc_proto::{End, Outcome, Place, Prompt};

fn says(app: &Fixture, cx: &VisualTestContext) -> Option<String> {
    app.shell.read_with(cx, |s, _| {
        let (_, says) = s.panel.tabs().find(|(tab, _)| tab.tab == Tab::Sample)?;
        Some(says?.to_string())
    })
}

/// The frames of ten seconds in which nothing happens.
fn idle(cx: &mut VisualTestContext) -> usize {
    let before = FRAMES.get();
    for _ in 0..20 {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    }
    FRAMES.get() - before
}

/// Somebody writes to the first thread in another window.
fn written_elsewhere(app: &Fixture, cx: &mut VisualTestContext) {
    let prompt = Prompt {
        text: "from another window".into(),
        ..Default::default()
    };
    let place = Place::Thread(ONE);
    app.push(
        ServerMsg::Draft {
            place,
            prompt: prompt.into(),
        },
        cx,
    );
}

#[gpui::test]
fn a_tab_hears_who_went_to_it(cx: &mut TestAppContext) {
    let (_, log, cx) = open(cx, TILED);
    let opened = |log: &Log| log.take().iter().any(|what| what.starts_with("opened"));
    key(cx, SAMPLE);
    assert!(opened(&log));
    // It only comes along.
    key(cx, "ctrl-tab");
    assert!(!opened(&log));
    key(cx, &format!("f6 {SAMPLE}"));
    assert!(opened(&log));
    key(cx, SAMPLE);
    assert!(!opened(&log));
    for button in ["show Sample", "tab Sample"] {
        press(cx, button);
        assert!(opened(&log), "{button}");
    }
}

#[gpui::test]
fn what_stands_below_a_field_is_drawn_only_when_it_changed(cx: &mut TestAppContext) {
    let (app, log, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    app.put::<Filtered>(cx);
    app.say(cx);
    log.take();
    let before = FRAMES.get();
    for _ in 0..50 {
        app.say(cx);
    }
    assert!(FRAMES.get() >= before + 50);
    assert!(log.take().is_empty());
}

#[gpui::test]
fn a_conversation_that_a_resize_covers_stops_counting(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    let live = Live {
        activity: Activity::Working,
        ..Default::default()
    };
    app.live(live, cx);
    key(cx, SAMPLE);
    let counts =
        |cx: &VisualTestContext| app.shell.read_with(cx, |s, cx| s.pane.read(cx).counts(cx));
    assert!(counts(cx));
    resize(cx, TILED);
    assert!(!counts(cx));
}

#[gpui::test]
fn the_same_thread_again_tells_the_tab_nothing(cx: &mut TestAppContext) {
    let (_, log, cx) = open(cx, TILED);
    key(cx, SAMPLE);
    log.take();
    key(cx, "ctrl-1");
    assert!(!log.take().iter().any(|what| what.starts_with("hidden")));
}

#[gpui::test]
fn a_count_follows_the_open_thread(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    assert_eq!(says(&app, cx).as_deref(), Some("200"));
    app.say(cx);
    assert_eq!(says(&app, cx).as_deref(), Some("201"));
    key(cx, "ctrl-2");
    assert_eq!(says(&app, cx), None);
}

#[gpui::test]
fn a_question_under_the_panel_stands_below_the_tab(cx: &mut TestAppContext) {
    let mut widths = vec![];
    for tab in [SAMPLE, CONSOLE] {
        let (app, _, cx) = open(cx, TILED);
        key(cx, &format!("ctrl-b {tab}"));
        assert!(cx.debug_bounds("answer").is_none());
        app.live(asking(ONE).live, cx);
        let answer = cx.debug_bounds("answer").unwrap();
        assert!(cx.debug_bounds("panel").unwrap().contains(&answer.center()));
        widths.push(answer.size.width);
        press(cx, "answer");
        assert_eq!(app.tab(cx), None);
        focused(cx, context::CARD);
        // Also when the question was there before the tab. The line goes with it.
        key(cx, tab);
        let again = cx.debug_bounds("answer").unwrap();
        assert_eq!(again.size.width, answer.size.width);
        app.live(Live::default(), cx);
        assert!(app.tab(cx).is_some());
        assert!(cx.debug_bounds("answer").is_none());
    }
    assert!(widths[1] < widths[0], "a terminal keeps Ctrl+J: {widths:?}");
}

#[gpui::test]
fn a_question_beside_a_tab_stands_only_in_the_conversation(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    app.live(asking(ONE).live, cx);
    let answer = cx.debug_bounds("answer").unwrap();
    assert!(!cx.debug_bounds("panel").unwrap().contains(&answer.center()));
}

#[gpui::test]
fn an_approval_leaves_the_composer_the_whole_column(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    let mut live = asking(ONE).live;
    if let Ask::Approval { subject, .. } = &mut live.asks[0].ask {
        *subject = "rm --recursive /srv/releases/1 ".repeat(20);
    }
    app.live(live, cx);
    // The column and its padding are 792 px: wider than the pane, just as wide, narrower.
    for size in 780..=800 {
        resize(cx, size as f32);
        let [card, field] = ["card", "field"].map(|name| cx.debug_bounds(name).unwrap());
        assert_eq!(field.left() - card.left(), px(13.), "{size}");
        assert_eq!(card.right() - field.right(), px(13.), "{size}");
    }
}

#[gpui::test]
fn a_question_under_a_tab_waits_without_a_frame(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    assert!(idle(cx) > 0);
    key(cx, SAMPLE);
    idle(cx);
    app.live(asking(ONE).live, cx);
    written_elsewhere(&app, cx);
    assert!(cx.debug_bounds("answer").is_some());
    idle(cx);
    assert_eq!(idle(cx), 0);
}

#[gpui::test]
#[ignore = "the component library blinks in a field without the keyboard once its text is set"]
fn a_draft_from_another_window_does_not_blink(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    let mut t = long(ONE);
    // No clock counts.
    t.page.turns[0].end = Some(End {
        at: 1,
        outcome: Outcome::Completed,
    });
    app.opened(ONE, t, cx);
    idle(cx);
    key(cx, "shift-f6 shift-f6");
    focused(cx, context::SIDEBAR);
    idle(cx);
    assert_eq!(idle(cx), 0);
    written_elsewhere(&app, cx);
    idle(cx);
    assert_eq!(idle(cx), 0);
}

#[gpui::test]
fn ctrl_j_shows_the_news_that_a_tab_covers(cx: &mut TestAppContext) {
    let news = |id, state| {
        ServerMsg::Thread(Thread {
            unseen: true,
            state,
            ..thread(id)
        })
    };
    // Those of the open thread.
    let (app, _, cx) = open(cx, TILED);
    key(cx, SAMPLE);
    app.push(news(1, State::Idle), cx);
    key(cx, "ctrl-j");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ONE)));
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    // Those of another one, from a new thread that has no panel.
    for state in [State::Idle, State::Approval] {
        let (app, _, cx) = open(cx, TILED);
        key(cx, &format!("{SAMPLE} ctrl-n"));
        app.push(news(2, state), cx);
        key(cx, "ctrl-j");
        assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
        assert_eq!(app.tab(cx), None);
    }
}

#[gpui::test]
fn a_window_that_does_not_close_shows_why(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    let lost = Event::Down(Down::Lost("gone".into()));
    app.store.update(cx, |s, cx| s.receive(vec![lost], cx));
    // With and without a dialog over it.
    for (over, back) in [("", ""), (" f2", "escape")] {
        key(cx, &format!("a {SAMPLE}{over}"));
        assert!(app.tab(cx).is_some());
        assert!(!cx.simulate_close());
        cx.run_until_parked();
        assert_eq!(app.tab(cx), None);
        key(cx, back);
        focused(cx, context::COMPOSER);
    }
    // Who has read it can open the tab again.
    key(cx, SAMPLE);
    app.say(cx);
    assert_eq!(app.tab(cx), Some(Tab::Sample));
}

#[gpui::test]
fn the_key_that_leads_out_is_always_in_sight(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, WIDE);
    key(cx, CONSOLE);
    drag(cx, 2000.);
    for size in [WIDE, TILED, 500.] {
        resize(cx, size);
        let [panel, way, close] =
            ["panel", "way out", "close panel"].map(|name| cx.debug_bounds(name).unwrap());
        assert!(panel.left() < way.left() && way.right() < close.left());
        assert!(close.right() < panel.right());
    }
}

#[gpui::test]
fn the_composer_is_as_wide_as_the_card_of_a_long_command(cx: &mut TestAppContext) {
    let mut world = snapshot(5);
    world.accounts[0].models = vec![Model {
        id: "plain".into(),
        name: "Plain".into(),
        efforts: vec![],
        efforts_later: false,
    }];
    let (app, cx) = setup(cx, world);
    let mut t = asking(ONE);
    let Ask::Approval { subject, .. } = &mut t.live.asks[0].ask else {
        panic!()
    };
    *subject = "rm --recursive --one-file-system /srv/releases/1 /srv/releases/2\n".repeat(60);
    resize(cx, TILED);
    app.opened(ONE, t, cx);
    for wide in (560..1100).step_by(20) {
        resize(cx, wide as f32);
        let [send, card] = ["send", "card"].map(|name| cx.debug_bounds(name).unwrap().right());
        assert_eq!(card - send, px(13.), "{wide}");
    }
}
