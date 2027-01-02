//! The cards of the closed threads.
use super::layout::{bounds, refresh, shown};
use super::panel::press;
use super::*;

const MIN: i64 = 60_000;
const DAY: i64 = 24 * 60 * MIN;

fn closed(i: i64, ago: i64, by: Option<i64>) -> Thread {
    Thread {
        closed: Some(crate::format::now() - ago),
        opened_by: by.map(ThreadId),
        ..thread(i)
    }
}

/// 1 and 2 are open. The person opened 3, 4 and 5, the agent of 1 opened 6, 7 and 8, and that of 4 opened 9.
fn some() -> Snapshot {
    let mut data = snapshot(2);
    data.threads.extend([
        closed(3, 0, None),
        closed(4, 9 * DAY, None),
        closed(5, 9 * DAY + 1, None),
        closed(6, 1, Some(1)),
        closed(7, 2, Some(1)),
        closed(8, 3, Some(1)),
        closed(9, 4, Some(4)),
    ]);
    data
}

fn open(
    cx: &mut TestAppContext,
    data: Snapshot,
    width: f32,
    height: f32,
) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, data);
    cx.simulate_resize(size(px(width), px(height)));
    click(cx, "closed threads");
    assert!(app.dialog(cx));
    (app, cx)
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    refresh(cx);
    press(cx, name);
    cx.run_until_parked();
    refresh(cx);
}

fn there(cx: &mut VisualTestContext, name: &'static str) -> bool {
    refresh(cx);
    cx.debug_bounds(name).is_some()
}

#[gpui::test]
fn those_of_the_person_stand_apart_from_those_of_agents(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, some(), 1600., 1000.);
    assert!(there(cx, "closed yours 3 true"));
    assert!(there(cx, "closed by-agents 4 false"));
    assert!(there(cx, "closed on Today"));
    // Those of one day share a row, and another day begins below.
    let [today, first, second] =
        ["closed card 3", "closed card 4", "closed card 5"].map(|name| bounds(cx, name));
    assert_eq!(first.top(), second.top());
    assert!(first.right() < second.left());
    assert!(today.bottom() < first.top());
    assert!(!there(cx, "closed card 6"));

    // The agents' own are folded under the thread that they belong to.
    click(cx, "closed by-agents 4 false");
    assert!(there(cx, "closed family 1 3 false"));
    assert!(there(cx, "closed family 4 1 false"));
    assert!(!there(cx, "closed card 3") && !there(cx, "closed card 6"));
    click(cx, "closed family 1 3 false");
    for name in ["closed card 6", "closed card 7", "closed card 8"] {
        assert!(there(cx, name));
    }
    assert!(!there(cx, "closed card 9"));
    click(cx, "closed family 1 3 true");
    assert!(!there(cx, "closed card 6"));

    // A card leads to what its own agent opened.
    click(cx, "closed yours 3 false");
    click(cx, "closed opened 4 1");
    assert!(there(cx, "closed by-agents 4 true"));
    click(cx, "closed card 9");
    shown(&app, cx, 9);
    assert!(!app.dialog(cx));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn hovering_a_card_tells_the_rest(cx: &mut TestAppContext) {
    let mut data = some();
    let highlight = |text: &str| bc_proto::Highlight {
        at: 1,
        text: text.into(),
    };
    data.threads[2].highlights = vec![highlight("It works"), highlight("It failed")];
    let (_, cx) = open(cx, data, 1600., 1000.);
    let at = bounds(cx, "closed card 3").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    for name in ["thread tip 3", "highlight 3 0", "highlight 3 1"] {
        bounds(cx, name);
    }
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_menu_of_a_card_reopens_and_renames(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, some(), 1600., 1000.);
    super::layout::menu(cx, "closed card 3", "escape");
    assert!(app.dialog(cx), "Escape closes the menu and nothing else");
    super::layout::menu(cx, "closed card 3", "down down enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::ReopenThread {
            thread: ThreadId(3)
        }
    );
    app.push(ServerMsg::Thread(thread(3)), cx);
    app.reply(id, Reply::Done, cx);
    shown(&app, cx, 3);
    assert!(!app.dialog(cx));

    click(cx, "closed threads");
    super::layout::menu(cx, "closed card 4", "down enter");
    focused(cx, context::RENAME);
}

#[gpui::test]
fn escape_leaves_at_once_and_changes_nothing(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, some(), 1600., 1000.);
    let before = app.shown(cx);
    key(cx, "3 escape");
    assert!(!app.dialog(cx));
    assert_eq!(app.shown(cx), before);
    shown(&app, cx, 1);
    focused(cx, context::COMPOSER);
    click(cx, "closed threads");
    click(cx, "leave closed");
    assert!(!app.dialog(cx));
    // Beside it is the way out too.
    click(cx, "closed threads");
    cx.simulate_click(point(px(4.), px(400.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!app.dialog(cx));
}

#[gpui::test]
fn the_filter_looks_at_both_kinds(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, some(), 1600., 1000.);
    key(cx, "7");
    assert!(there(cx, "closed yours 0 true"));
    assert!(there(cx, "closed by-agents 1 false"));
    // It says where the others are, and a family that has one is open.
    click(cx, "closed other kind");
    assert!(there(cx, "closed card 7"));
    assert!(!there(cx, "closed card 6"));
    key(cx, "down enter");
    shown(&app, cx, 7);

    click(cx, "closed threads");
    key(cx, "z z z");
    assert!(there(cx, "closed yours 0 true"));
    assert!(!there(cx, "closed other kind"));
}

#[gpui::test]
fn the_keyboard_goes_over_days_and_into_families(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, some(), 1600., 1000.);
    key(cx, "right right enter");
    shown(&app, cx, 5);
    for (keys, id) in [
        ("down enter", 4),
        ("end enter", 5),
        ("end home enter", 3),
        ("end left up enter", 3),
        ("pagedown right enter", 5),
    ] {
        click(cx, "closed threads");
        key(cx, keys);
        shown(&app, cx, id);
    }
    click(cx, "closed threads");
    key(cx, "ctrl-tab enter down right enter");
    shown(&app, cx, 7);
}

#[gpui::test]
fn only_what_agents_opened_shows_at_once(cx: &mut TestAppContext) {
    let mut data = some();
    data.threads
        .retain(|t| t.closed.is_none() || t.opened_by == Some(ThreadId(1)));
    let (_, cx) = open(cx, data, 1600., 1000.);
    assert!(there(cx, "closed by-agents 3 true"));
    click(cx, "closed yours 0 false");
    assert!(there(cx, "closed other kind"));
}

#[gpui::test]
fn what_happens_meanwhile_shows(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, some(), 1600., 1000.);
    app.push(ServerMsg::Thread(closed(2, 0, None)), cx);
    assert!(there(cx, "closed card 2"));
    app.push(ServerMsg::Thread(thread(3)), cx);
    assert!(!there(cx, "closed card 3"));
    assert!(there(cx, "closed yours 3 true"));
}

#[gpui::test]
fn it_fits_windows_of_any_size_with_thousands(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.threads.extend((2..=3001).map(|i| closed(i, i, None)));
    data.threads
        .extend((3002..=6001).map(|i| closed(i, i, Some(1))));
    let (app, cx) = setup(cx, data);
    for (width, height) in [(2560., 1440.), (1200., 800.), (700., 500.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.run_until_parked();
        if width < 860. {
            key(cx, "ctrl-b");
        }
        click(cx, "closed threads");
        let dialog = bounds(cx, "closed dialog");
        assert!(dialog.left() > px(0.) && dialog.right() < px(width));
        assert!(dialog.top() > px(0.) && dialog.bottom() < px(height));
        let card = bounds(cx, "closed card 2");
        assert!(card.left() > dialog.left() && card.right() < dialog.right());
        assert!(card.size.width >= px(260.), "{:?}", card.size);
        assert!(cx.debug_bounds("closed card 3001").is_none());
        key(cx, "end");
        refresh(cx);
        let last = bounds(cx, "closed card 3001");
        assert!(last.bottom() <= dialog.bottom());
        assert!(cx.debug_bounds("closed card 2").is_none());
        click(cx, "closed by-agents 3000 false");
        click(cx, "closed family 1 3000 false");
        bounds(cx, "closed card 3002");
        key(cx, "end enter");
        shown(&app, cx, 6001);
    }
}
