use super::panel::{TILED, WIDE, long, press, resize};
use super::shortcuts::{ONE, TWO};
use super::*;
use crate::keys::context::{COMPOSER, FIND, PANEL, SIDEBAR, TRANSCRIPT};
use bc_proto::{Activity, End, Live, Outcome, Transcript};
use std::time::Duration;

/// Two hundred lines, from "Line 1001." on.
pub(super) fn open(
    cx: &mut TestAppContext,
    width: f32,
    activity: Activity,
) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, width);
    let live = Live {
        activity,
        ..Default::default()
    };
    let mut t = Transcript { live, ..long(ONE) };
    if t.live.activity == Activity::Resting {
        t.page.turns[0].end = Some(End {
            at: 2,
            outcome: Outcome::Completed,
        });
    }
    app.opened(ONE, t, cx);
    (app, cx)
}

fn there(cx: &mut VisualTestContext, name: &'static str) -> bool {
    cx.debug_bounds(name).is_some()
}

#[gpui::test]
fn it_opens_from_every_part_and_leads_back(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, 1200., Activity::Resting);
    for (way, back) in [
        ("", COMPOSER),
        ("f6", COMPOSER),
        ("ctrl-k", COMPOSER),
        ("shift-f6", TRANSCRIPT),
    ] {
        app.shell
            .update_in(cx, |s, window, cx| s.focus_main(window, cx));
        key(cx, &format!("{way} ctrl-f"));
        focused(cx, FIND);
        key(cx, "1 0 0 7");
        assert!(there(cx, "found 1 of 1"), "from {way}");
        let line = cx.debug_bounds("find").unwrap();
        press(cx, "find next");
        assert!(there(cx, "found 1 of 1"));
        // The words are chosen again, and the next ones replace them.
        key(cx, "ctrl-f l i n e space 1 0 0 enter");
        assert!(there(cx, "found 9 of 9"));
        press(cx, "find previous");
        assert!(there(cx, "found 8 of 9"));
        assert_eq!(cx.debug_bounds("find"), Some(line));
        focused(cx, FIND);
        key(cx, "escape");
        focused(cx, back);
        cx.update(|window, _| assert!(!in_part(window, FIND)));
        assert!(!there(cx, "find"));
        assert_eq!(app.draft(cx), "");
    }
    // It covers nothing that belongs to a thread.
    key(cx, "ctrl-n ctrl-f x");
    assert!(!there(cx, "find"));
    assert_eq!(app.draft(cx), "x");
}

#[gpui::test]
fn an_escape_for_the_bar_stops_no_turn(cx: &mut TestAppContext) {
    const WHY: &str = "That Esc stopped nothing. Ctrl+. stops.";
    for way in ["ctrl-f escape", "ctrl-f f6 escape"] {
        let (app, cx) = open(cx, 1200., Activity::Working);
        key(cx, way);
        assert!(!there(cx, "find"), "{way}");
        focused(cx, COMPOSER);
        key(cx, "escape escape");
        assert!(app.sent.is_empty(), "{way}");
        assert!(there(cx, WHY), "{way}");
        key(cx, "left escape");
        let stop = Call::Stop {
            thread: ONE,
            force: false,
        };
        assert_eq!(app.call().1, stop);
    }
}

#[gpui::test]
fn it_goes_with_the_thread_and_comes_back_with_the_words(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, 1200., Activity::Resting);
    key(cx, "ctrl-f 1 0 0 7 ctrl-tab");
    app.opened(TWO, long(TWO), cx);
    assert!(!there(cx, "find"));
    focused(cx, COMPOSER);
    key(cx, "ctrl-f");
    assert!(there(cx, "found 0") || there(cx, "not found"));
    key(cx, "2 0 0 7");
    assert!(there(cx, "found 1 of 1"));
}

#[gpui::test]
fn it_uncovers_the_conversation(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, TILED, Activity::Resting);
    key(cx, "ctrl-shift-s");
    focused(cx, PANEL);
    // Somebody who is in the tab stays there.
    key(cx, "ctrl-f");
    focused(cx, PANEL);
    assert!(app.tab(cx).is_some());
    key(cx, "f6");
    focused(cx, SIDEBAR);
    key(cx, "ctrl-f 1 0 0 7");
    focused(cx, FIND);
    assert_eq!(app.tab(cx), None);
    assert!(there(cx, "found 1 of 1"));
}

#[gpui::test]
fn it_costs_no_frame_while_nothing_happens(cx: &mut TestAppContext) {
    let (_, cx) = open(cx, WIDE, Activity::Resting);
    let frames = |cx: &mut VisualTestContext| {
        let before = FRAMES.get();
        for _ in 0..20 {
            cx.executor().advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
        }
        FRAMES.get() - before
    };
    frames(cx);
    // The caret of the composer.
    let caret = frames(cx);
    key(cx, "ctrl-f l i n e");
    frames(cx);
    assert!(frames(cx) <= caret, "more than {caret}");
    key(cx, "shift-f6");
    focused(cx, SIDEBAR);
    frames(cx);
    assert!(there(cx, "find"));
    // The ages in the sidebar change once a minute.
    let minute: usize = (0..6).map(|_| frames(cx)).sum();
    assert_eq!(minute, 1);
}
