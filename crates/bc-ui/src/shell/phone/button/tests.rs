use super::*;
use crate::link::{Down, Event};
use crate::shell::tests::{FRAMES, Fixture, Keep, key, setup, snapshot};
use crate::store::next_watch;
use bc_proto::Phone;
use gpui::{Bounds, Modifiers, TestAppContext, VisualTestContext, size};
use smol::channel::unbounded;

const NOBODY: &str = "Phone, Ctrl+Shift+P";
const ONE: &str = "Phone, Ctrl+Shift+P. iPhone is connected";
const TWO: &str = "Phone, Ctrl+Shift+P. 2 phones are connected";

/// So many are paired, and these are connected.
fn phones(count: i64, here: &[i64]) -> Phones {
    let paired = (1..=count).map(|id| Phone {
        id: PhoneId(id),
        name: if id == 1 { "Android" } else { "iPhone" }.into(),
        paired: 1_000,
        seen: 2_000,
        here: here.contains(&id),
    });
    Phones {
        access: Access::On {
            url: "http://100.101.102.103:7447".into(),
        },
        code: None,
        paired: paired.collect(),
        reached: true,
    }
}

/// The daemon says this, and is asked to say more once.
fn say(app: &Fixture, phones: &Phones, cx: &mut VisualTestContext) {
    app.store
        .update(cx, |s, cx| s.say_phones(phones.clone(), cx));
    cx.run_until_parked();
    assert_eq!(next_watch(&app.sent).as_ref(), Some(phones));
    assert!(app.sent.is_empty());
}

fn dot(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("dot").is_some()
}

#[test]
fn it_names_one_phone_and_counts_more() {
    assert_eq!(hint(None), NOBODY);
    for (count, here, says) in [
        (0, &[][..], NOBODY),
        (3, &[], NOBODY),
        (3, &[2], ONE),
        (3, &[2, 3], TWO),
    ] {
        assert_eq!(hint(Some(&phones(count, here))), says);
    }
    let all: Vec<_> = (1..=5_000).collect();
    let says = "Phone, Ctrl+Shift+P. 5,000 phones are connected";
    assert_eq!(hint(Some(&phones(5_000, &all))), says);
}

#[gpui::test]
fn the_dot_is_there_while_a_phone_is_connected_whatever_is_open(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = setup(cx, snapshot(3));
    assert!(!dot(cx), "nobody knows yet");
    say(&app, &phones(3, &[]), cx);
    assert!(!dot(cx));
    // The dialog was never opened, then it is, and then it is closed again.
    for keys in ["", "ctrl-shift-p", "escape"] {
        key(cx, keys);
        for here in [&[2][..], &[2, 3], &[3]] {
            say(&app, &phones(3, here), cx);
            assert!(dot(cx), "{keys} {here:?}");
        }
        say(&app, &phones(3, &[]), cx);
        // The bar was drawn, and without it.
        assert!(cx.debug_bounds("phone").is_some() && !dot(cx), "{keys}");
    }
    for access in [
        Access::Off,
        Access::Opening,
        Access::Blocked { why: "why".into() },
    ] {
        say(&app, &phones(3, &[2]), cx);
        assert!(dot(cx));
        // Whoever was there lost its connection with that.
        let state = Phones {
            access,
            ..phones(3, &[])
        };
        say(&app, &state, cx);
        assert!(cx.debug_bounds("phone").is_some() && !dot(cx));
    }
}

#[gpui::test]
fn the_dot_moves_nothing(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    let mut places = |cx: &mut VisualTestContext| {
        ["phone", "phone icon", "add project"].map(|name| cx.debug_bounds(name).unwrap())
    };
    for (wide, high) in [(929., 713.), (1600., 1000.)] {
        cx.simulate_resize(size(px(wide), px(high)));
        say(&app, &phones(3, &[]), cx);
        let before = places(cx);
        say(&app, &phones(3, &[2]), cx);
        assert_eq!(places(cx), before);
        let [button, icon, _] = before;
        let dot: Bounds<Pixels> = cx.debug_bounds("dot").unwrap();
        assert!(dot.is_contained_within(&button) && dot.intersects(&icon));
        assert_eq!(icon.size, size(px(16.), px(16.)));
    }
}

#[gpui::test]
fn an_open_tooltip_follows_the_phones(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    let button = cx.debug_bounds("phone").unwrap().center();
    cx.simulate_mouse_move(button, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(cx.debug_bounds(NOBODY).is_some());
    for (here, says) in [(&[2][..], ONE), (&[2, 3], TWO), (&[], NOBODY)] {
        say(&app, &phones(3, here), cx);
        let shown = [NOBODY, ONE, TWO].map(|text| cx.debug_bounds(text).is_some());
        assert_eq!(shown, [NOBODY, ONE, TWO].map(|text| text == says));
    }
}

#[gpui::test]
fn the_dialog_asks_for_nothing_that_the_window_knows(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    say(&app, &phones(3, &[2]), cx);
    for _ in 0..50 {
        key(cx, "ctrl-shift-p");
        assert!(cx.debug_bounds("forget 2").is_some(), "it knows at once");
        key(cx, "escape");
    }
    assert!(app.sent.is_empty());
    // Which also makes sure that there is one watch.
    say(&app, &phones(3, &[]), cx);
    key(cx, "ctrl-shift-p");
    say(&app, &phones(3, &[3]), cx);
}

#[gpui::test]
fn a_phone_that_stays_connected_costs_nothing(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    say(&app, &phones(3, &[1, 2, 3]), cx);
    // A caret would blink. With the dialog open there is none either.
    for keys in ["shift-f6", "ctrl-shift-p"] {
        key(cx, keys);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        let before = FRAMES.get();
        for _ in 0..10 {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
        assert_eq!(FRAMES.get(), before, "{keys}");
        assert!(app.sent.is_empty());
    }
    // A phone that goes is drawn once.
    let before = FRAMES.get();
    say(&app, &phones(3, &[1, 2]), cx);
    assert_eq!(FRAMES.get(), before + 1);
}

#[gpui::test]
fn the_dot_goes_with_the_connection_and_comes_back_without_the_dialog(cx: &mut TestAppContext) {
    let (mut app, cx) = setup(cx, snapshot(3));
    let receive = |app: &Fixture, events, cx: &mut VisualTestContext| {
        app.store.update(cx, |s, cx| s.receive(events, cx));
        cx.run_until_parked();
    };
    say(&app, &phones(3, &[2]), cx);
    let away = phones(3, &[]);
    for here in [&[2][..], &[], &[2, 3]] {
        receive(&app, vec![Event::Down(Down::Lost("".into()))], cx);
        assert!(!dot(cx));
        let (send, sent) = unbounded();
        receive(&app, vec![Event::Up { send }], cx);
        assert!(!dot(cx), "the daemon has not said anything yet");
        app.sent = sent;
        assert_eq!(app.call().1, Call::Watch);
        assert_eq!(next_watch(&app.sent).as_ref(), Some(&away));
        say(&app, &phones(3, here), cx);
        assert_eq!(dot(cx), !here.is_empty());
    }
}

/// The dialog keeps what it was told, and nobody tells it anything when the daemon comes back as it was.
#[gpui::test]
fn an_open_dialog_does_not_say_that_a_phone_is_connected_after_it_left(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    say(&app, &phones(3, &[2]), cx);
    key(cx, "ctrl-shift-p");
    let (send, _sent) = unbounded();
    let down = Event::Down(Down::Lost("".into()));
    let events = vec![down, Event::Up { send }];
    app.store.update(cx, |s, cx| s.receive(events, cx));
    cx.run_until_parked();
    let here = app.shell.read_with(cx, |s, cx| {
        let Dialog::Phone(view, _) = &s.layer.as_ref().unwrap().content else {
            panic!()
        };
        let all = view.read(cx).phones.as_ref().unwrap();
        all.paired.iter().any(|phone| phone.here)
    });
    assert!(!here && !dot(cx));
}
