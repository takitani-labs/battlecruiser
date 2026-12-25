//! What a tab hears, what the frame says around it, and what it must not hide.

use super::*;
use crate::link::{Down, Event};

fn says(app: &Fixture, cx: &VisualTestContext) -> Option<String> {
    app.shell.read_with(cx, |s, _| {
        let (_, says) = s.panel.tabs().find(|(tab, _)| tab.tab == Tab::Sample)?;
        Some(says?.to_string())
    })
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
        // The first frame of a terminal names no key that it takes. The line goes with the question.
        key(cx, tab);
        let again = cx.debug_bounds("answer").unwrap().size.width;
        if tab == CONSOLE {
            assert_eq!(again, answer.size.width);
        }
        app.live(Live::default(), cx);
        assert!(app.tab(cx).is_some());
        assert!(cx.debug_bounds("answer").is_none());
    }
    assert!(widths[1] < widths[0], "a terminal keeps Ctrl+J: {widths:?}");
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
