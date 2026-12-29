//! What is selected can be copied, wherever the focus is.

use super::panel::{TILED, WIDE, long, resize};
use super::shortcuts::ONE;
use super::subagents::{agent, inside};
use super::*;
use crate::panel::Tab;
use crate::transcript::Transcript as View;
use bc_proto::{ItemId, Status};
use gpui::{ClipboardItem, MouseButton};

const COPY: [&str; 2] = ["ctrl-c", "ctrl-shift-c"];

fn select(view: &Entity<View>, item: i64, to: usize, cx: &mut VisualTestContext) {
    let place = |at, cx: &VisualTestContext| view.read_with(cx, |v, _| v.place(ItemId(item), at));
    let (from, to) = (place(0, cx), place(to, cx));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

/// What a key puts into the clipboard, if anything.
fn copied(keys: &str, cx: &mut VisualTestContext) -> Option<String> {
    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    key(cx, keys);
    let text = cx.read_from_clipboard().and_then(|item| item.text());
    text.filter(|text| text != "before")
}

fn conversation(app: &Fixture, cx: &VisualTestContext) -> Entity<View> {
    let pane = |s: &Shell, cx: &gpui::App| s.pane.read(cx).transcript().clone();
    app.shell.read_with(cx, pane)
}

#[gpui::test]
fn the_selection_is_copied_from_anywhere(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    resize(cx, WIDE);
    app.opened(ONE, long(ONE), cx);
    for copy in COPY {
        key(cx, "end");
        assert_eq!(copied(copy, cx), None, "the empty field has nothing");
    }
    let view = conversation(&app, cx);
    select(&view, 1200, 4, cx);
    for copy in COPY {
        focused(cx, context::TRANSCRIPT);
        assert_eq!(copied(copy, cx).unwrap(), "Line");
    }
    key(cx, "a");
    focused(cx, context::COMPOSER);
    for copy in COPY {
        assert_eq!(copied(copy, cx).unwrap(), "Line");
    }
    key(cx, "ctrl-k");
    focused(cx, context::SIDEBAR);
    assert_eq!(copied("ctrl-c", cx).unwrap(), "Line");
    key(cx, "escape");
    for copy in COPY {
        let own = copied(&format!("ctrl-a {copy}"), cx);
        assert_eq!(own.unwrap(), "a", "the field has its own selection");
    }
    key(cx, "end ctrl-/");
    assert_eq!(copied("ctrl-c", cx), None, "a dialog is over it");
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_right_button_offers_to_copy_the_selection(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    app.opened(ONE, long(ONE), cx);
    let view = conversation(&app, cx);
    let at = view.read_with(cx, |v, _| v.place(ItemId(1198), 2));
    let copies = |cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        copied("down enter", cx)
    };
    assert_eq!(copies(cx), None, "nothing is selected");
    key(cx, "escape");
    select(&view, 1200, 4, cx);
    assert_eq!(copies(cx).unwrap(), "Line");
}

#[gpui::test]
fn the_panel_and_the_conversation_have_one_each(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    resize(cx, WIDE);
    let mut all = long(ONE);
    all.subagents = vec![agent(2000, 0, Status::Done)];
    app.opened(ONE, all, cx);
    app.shell.update_in(cx, |s, window, cx| {
        s.open_subagent(ItemId(2000), window, cx);
    });
    cx.run_until_parked();
    app.give(2000, inside(2000, None), cx);
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    let within = app.agents(cx).read_with(cx, |v, _| v.inside().unwrap());
    let item = inside(2000, None).page.items.last().unwrap().id.0;
    select(&within, item, 2, cx);
    let there = copied("ctrl-c", cx).unwrap();
    key(cx, "a");
    focused(cx, context::COMPOSER);
    assert_eq!(copied("ctrl-c", cx).unwrap(), there);
    select(&conversation(&app, cx), 1200, 4, cx);
    assert_eq!(copied("ctrl-c", cx).unwrap(), "Line");
    key(cx, "a");
    assert_eq!(copied("ctrl-c", cx).unwrap(), "Line");
    // Nobody sees what is selected under the panel.
    resize(cx, TILED);
    if app.tab(cx).is_none() {
        key(cx, "ctrl-shift-s");
    }
    assert_eq!(copied("ctrl-c", cx).unwrap(), there);
}
