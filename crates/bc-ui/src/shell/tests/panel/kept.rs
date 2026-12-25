//! What is kept has debug bounds only after a frame that drew it again.

use super::*;
use crate::theme;
use gpui::{Bounds, ScrollDelta, ScrollWheelEvent};

/// One in each bar.
const BARS: [&str; 4] = ["title", "close panel", "new thread", "add project"];

const PLACES: [&str; 11] = [
    "title",
    "path",
    "show Sample",
    "show Console with a name that is far too long",
    "tab Sample",
    "tab Console with a name that is far too long",
    "way out",
    "close panel",
    "new thread",
    "add project",
    "phone",
];

/// What happens, and how.
type Step<'a> = (&'a str, &'a dyn Fn(&mut VisualTestContext));

fn drawn(cx: &mut VisualTestContext) -> Vec<&'static str> {
    let mut bars = BARS.to_vec();
    bars.retain(|name| cx.debug_bounds(name).is_some());
    bars
}

fn places(cx: &mut VisualTestContext) -> Vec<Option<Bounds<Pixels>>> {
    PLACES.map(|name| cx.debug_bounds(name)).to_vec()
}

fn keeping(cx: &mut TestAppContext, width: f32) -> (Fixture, &mut VisualTestContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, _, cx) = open(cx, width);
    key(cx, SAMPLE);
    (app, cx)
}

/// One row of the tab changes.
fn tick(app: &Fixture, cx: &mut VisualTestContext) {
    let before = FRAMES.get();
    cx.update(|_, cx| {
        let tab = app.shell.read(cx).panel.made().unwrap().view();
        cx.notify(tab.entity_id());
    });
    cx.run_until_parked();
    assert_eq!(FRAMES.get(), before + 1);
}

fn scroll(cx: &mut VisualTestContext, x: f32) {
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(x), px(300.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(120.))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn what_did_not_change_is_not_drawn_again(cx: &mut TestAppContext) {
    let (app, cx) = keeping(cx, WIDE);
    tick(&app, cx);
    assert!(drawn(cx).is_empty());

    let mut running = text(TurnId(1), 9000);
    (running.ended, running.status) = (None, Status::Running);
    let change = Change {
        thread: ONE,
        turns: vec![],
        items: vec![running],
        removed: vec![],
        live: None,
    };
    app.push(ServerMsg::Change(change), cx);
    key(cx, "escape a");
    let steps: [Step; 4] = [
        ("a letter", &|cx| key(cx, "b")),
        ("a streamed word", &|cx| {
            let append = Append {
                thread: ONE,
                item: ItemId(9000),
                at: "Line 9000.".len() as u64,
                text: " And more.".into(),
            };
            app.push(ServerMsg::Append(append), cx);
        }),
        ("the conversation", &|cx| scroll(cx, 600.)),
        ("the threads", &|cx| scroll(cx, 100.)),
    ];
    for (what, step) in steps {
        let before = FRAMES.get();
        step(cx);
        assert!(FRAMES.get() > before, "{what}");
        assert_eq!(drawn(cx), [""; 0], "{what}");
    }
}

#[gpui::test]
fn a_change_reaches_what_is_kept(cx: &mut TestAppContext) {
    let (app, cx) = keeping(cx, WIDE);
    let named = |name: &str| {
        let mut project = project(2, name);
        project.path = format!("/elsewhere/{name}");
        ServerMsg::Project(project)
    };
    let titled = |title: &str| {
        let mut thread = thread(1);
        thread.title = title.into();
        ServerMsg::Thread(thread)
    };
    let steps: [Step; 18] = [
        ("title", &|cx| app.push(titled("Another"), cx)),
        ("project and folder", &|cx| app.push(named("zoo"), cx)),
        ("tile", &|cx| {
            app.push(ServerMsg::Project(project(9, "zoology")), cx)
        }),
        ("what a tab says", &|cx| app.say(cx)),
        ("another thread", &|cx| key(cx, "escape ctrl-2")),
        ("back", &|cx| key(cx, "ctrl-1")),
        ("focus", &|cx| key(cx, "f6")),
        ("another tab", &|cx| key(cx, CONSOLE)),
        ("back again", &|cx| key(cx, SAMPLE)),
        ("dialog", &|cx| key(cx, "ctrl-/")),
        ("no dialog", &|cx| key(cx, "escape")),
        ("filter", &|cx| key(cx, "ctrl-k 4")),
        ("no filter", &|cx| key(cx, "escape")),
        ("into the tab", &|cx| key(cx, SAMPLE)),
        ("border", &|cx| drag(cx, 100.)),
        ("window", &|cx| resize(cx, 1500.)),
        ("narrow window", &|cx| resize(cx, TILED)),
        ("theme", &|cx| {
            cx.update(|window, cx| {
                theme::apply(ThemeMode::Light, cx);
                window.refresh();
            });
            cx.run_until_parked();
        }),
    ];
    for (what, step) in steps {
        tick(&app, cx);
        assert_eq!(drawn(cx), [""; 0], "before {what}");
        step(cx);
        assert_eq!(drawn(cx), BARS, "{what}");
        let now = places(cx);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(now, places(cx), "{what}");
    }
}

#[gpui::test]
fn the_pointer_reaches_what_is_kept(cx: &mut TestAppContext) {
    let (app, cx) = keeping(cx, WIDE);
    let buttons = ["show Sample", "close panel", "new thread", "add project"];
    let places = buttons.map(|name| cx.debug_bounds(name).unwrap().center());
    for (bar, at) in BARS.iter().zip(places) {
        tick(&app, cx);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.run_until_parked();
        assert!(drawn(cx).contains(bar), "{bar}");
    }
}

#[gpui::test]
fn the_last_project_that_goes_reaches_what_is_kept(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = setup(cx, snapshot(0));
    for id in 1..=3 {
        app.push(ServerMsg::ProjectGone(ProjectId(id)), cx);
        assert_eq!(drawn(cx), BARS[2..], "{id}");
    }
}

#[gpui::test]
fn what_is_kept_can_be_used(cx: &mut TestAppContext) {
    let (app, cx) = keeping(cx, WIDE);
    let at = |cx: &mut VisualTestContext, name| cx.debug_bounds(name).unwrap().center();
    let [show, tab, close, new, phone] = [
        "show Sample",
        "tab Console with a name that is far too long",
        "close panel",
        "new thread",
        "phone",
    ]
    .map(|name| at(cx, name));
    let press = |at, cx: &mut VisualTestContext| {
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    tick(&app, cx);
    press(tab, cx);
    assert_eq!(app.tab(cx), Some(crate::panel::Tab::Console));
    press(close, cx);
    assert_eq!(app.tab(cx), None);
    key(cx, "a b");
    assert!(drawn(cx).is_empty());
    press(show, cx);
    assert!(app.tab(cx).is_some());
    // Not through a dialog.
    key(cx, "ctrl-/");
    press(show, cx);
    assert!(app.tab(cx).is_some());
    key(cx, "escape");
    for button in [phone, new] {
        tick(&app, cx);
        press(button, cx);
        assert!(app.dialog(cx));
        key(cx, "escape");
        assert!(!app.dialog(cx));
    }
}
