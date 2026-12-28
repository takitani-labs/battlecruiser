//! The viewer goes through the pictures of a thread.

use super::grid::{album, distinct, look, place, thread_of};
use super::panel::{WIDE, resize, text};
use super::pictures::{drawn, page, viewer};
use super::shortcuts::ONE;
use super::*;
use crate::panel::Tab;
use crate::picture::Zoom;
use crate::previews::tests::{photo, png};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{Album, CallError, ErrorCode, ItemId, Look, Original, Picture, Status, Transcript};
use gpui::{ClipboardEntry, MouseButton, Pixels, Point, ScrollDelta, ScrollWheelEvent};

fn open(cx: &mut TestAppContext, t: Transcript) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(3));
    resize(cx, WIDE);
    app.opened(ONE, t, cx);
    (app, cx)
}

fn show(cx: &mut VisualTestContext, item: i64, index: usize) {
    cx.dispatch_action(keys::ShowPicture(ItemId(item), index));
    cx.run_until_parked();
    focused(cx, context::PHOTO);
}

/// Answers whatever asks for a picture with this one.
fn give(app: &Fixture, file: &Reply, cx: &mut VisualTestContext) {
    while !app.sent.is_empty() {
        let (id, _) = next_call(&app.sent);
        app.reply(id, file.clone(), cx);
    }
}

fn number(cx: &mut VisualTestContext, at: usize, of: usize) {
    assert!(place(cx, format!("number {at} of {of}")).is_some());
}

fn offset(app: &Fixture, cx: &VisualTestContext) -> Point<Pixels> {
    viewer(app, cx, |v| v.scroll.offset())
}

/// A screenshot of its own, of this size.
fn shot(n: i64, width: u32, height: u32) -> Picture {
    Picture {
        width,
        height,
        ..distinct(n)
    }
}

fn thread() -> Vec<Album> {
    let mut own = album(1, 0, vec![photo(1).into()]);
    own.call = None;
    vec![
        own,
        album(1, 1, vec![look(photo(2), "/tmp/a.png"), photo(3).into()]),
        album(2, 1, vec![look(photo(4), "/tmp/b.png")]),
    ]
}

#[gpui::test]
fn it_goes_across_rows_and_messages(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, thread_of(thread()));
    show(cx, 10_002, 1);
    number(cx, 3, 4);
    for (keys, at) in [
        ("left", 2),
        ("left left", 1),
        ("right right right right", 4),
    ] {
        key(cx, keys);
        number(cx, at, 4);
    }
    let next = place(cx, "previous").unwrap().center();
    cx.simulate_click(next, Modifiers::none());
    number(cx, 3, 4);
    key(cx, "escape");
    assert!(!app.dialog(cx));
}

#[gpui::test]
fn it_says_what_the_picture_is(cx: &mut TestAppContext) {
    let large = Look {
        original: Some(Original {
            width: 3840,
            height: 2160,
            bytes: 2_500_000,
        }),
        ..look(shot(1, 2000, 1125), "/tmp/shots/m1.png")
    };
    let (app, cx) = open(cx, thread_of(vec![album(1, 1, vec![large])]));
    show(cx, 10_002, 0);
    assert!(place(cx, "fact Made smaller from 3840 x 2160, 2.4 MB").is_some());
    assert!(place(cx, "fact 2000 x 1125").is_some());
    // The start of the file said something else than the decoder.
    give(&app, &page(1000, 500).1, cx);
    assert!(place(cx, "fact 1000 x 500").is_some());
    let shown = place(cx, "photo").unwrap().size;
    assert_eq!(shown, size(px(500.), px(250.)));
}

#[gpui::test]
fn zoom_and_place_stay_between_pictures_of_the_same_size(cx: &mut TestAppContext) {
    let all = [(1, 4000, 2400), (2, 4000, 2400), (3, 2400, 4000)];
    let albums = all.map(|(n, w, h)| album(n, 1, vec![shot(n, w, h).into()]));
    let (app, cx) = open(cx, thread_of(albums.into()));
    show(cx, 10_002, 0);
    // On the screen of the tests a point has two pixels.
    let real = page(4000, 2400).1;
    give(&app, &real, cx);
    let whole = place(cx, "photo").unwrap().size;
    assert!(whole.width < px(1600.) && whole.height < px(713. - 64.));
    assert!(place(cx, "zoom").is_some());
    key(cx, "space");
    give(&app, &real, cx);
    assert_eq!(drawn(&app, cx), Some(4000));
    let surface = place(cx, "photo").unwrap().size;
    assert_eq!(surface, size(px(1576.), px(713. - 64. - 24.)));
    let middle = offset(&app, cx);
    assert!((middle.x + (px(2000.) - surface.width) / 2.).abs() < px(1.));
    assert!((middle.y + (px(1200.) - surface.height) / 2.).abs() < px(1.));
    key(cx, "home up shift-left");
    let moved = offset(&app, cx);
    assert_eq!(moved, middle + point(px(64.), px(64.)));
    key(cx, "right");
    give(&app, &real, cx);
    assert_eq!((offset(&app, cx), drawn(&app, cx)), (moved, Some(4000)));
    // Both are still decoded, so back and forth shows them at once.
    for keys in ["left", "right", "left", "right"] {
        key(cx, keys);
        assert_eq!((offset(&app, cx), drawn(&app, cx)), (moved, Some(4000)));
        assert!(app.sent.is_empty());
    }
    key(cx, "right");
    assert_eq!(offset(&app, cx), Point::default());
    assert_eq!(viewer(&app, cx, |v| v.zoom), None);
    key(cx, "left");
    assert_eq!(offset(&app, cx), Point::default());
}

#[gpui::test]
fn real_pixels_move_with_the_wheel_the_keys_and_by_dragging(cx: &mut TestAppContext) {
    let albums = vec![album(1, 1, vec![shot(1, 4000, 2400).into()])];
    let (app, cx) = open(cx, thread_of(albums));
    show(cx, 10_002, 0);
    let real = page(4000, 2400).1;
    give(&app, &real, cx);
    // What is below the pointer stays there.
    let before = place(cx, "photo").unwrap();
    let at = before.origin + point(before.size.width * 0.4, before.size.height * 0.45);
    cx.simulate_click(at, Modifiers::none());
    give(&app, &real, cx);
    let after = place(cx, "photo").unwrap();
    let inside = at - after.origin - offset(&app, cx);
    assert!((inside.x - px(2000. * 0.4)).abs() < px(1.), "{inside:?}");
    assert!((inside.y - px(1200. * 0.45)).abs() < px(1.), "{inside:?}");
    let was = offset(&app, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let to = at + point(px(-30.), px(-20.));
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(offset(&app, cx), was + point(px(-30.), px(-20.)));
    let zoom = viewer(&app, cx, |v| v.zoom);
    assert_eq!(zoom, Some(Zoom::Real), "that was no click");
    let was = offset(&app, cx);
    for (x, y) in [(-15., 0.), (0., -25.)] {
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
    }
    assert_eq!(offset(&app, cx), was + point(px(-15.), px(-25.)));
    // No key leads out of it.
    for keys in ["shift-right", "pagedown", "down"] {
        for _ in 0..40 {
            key(cx, keys);
        }
    }
    let end = point(after.size.width - px(2000.), after.size.height - px(1200.));
    assert_eq!(offset(&app, cx), end);
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(viewer(&app, cx, |v| v.zoom), Some(Zoom::Whole));
    // One that has room has nothing to zoom.
    key(cx, "escape");
    app.albums(vec![album(2, 1, vec![photo(1).into()])], vec![], cx);
    show(cx, 20_002, 0);
    assert!(place(cx, "zoom").is_none());
    key(cx, "space");
    assert_eq!(viewer(&app, cx, |v| v.zoom), None);
}

#[gpui::test]
fn a_tall_page_fills_the_width_first_and_can_be_seen_whole(cx: &mut TestAppContext) {
    let albums = vec![album(1, 1, vec![shot(1, 4000, 12_000).into()])];
    let (app, cx) = open(cx, thread_of(albums));
    show(cx, 10_002, 0);
    // On the screen of the tests a point has two pixels.
    let (wide, high) = (3152, 1250);
    let whole = high / 3 + 1;
    for width in [wide, 4000, whole, wide] {
        give(&app, &page(4000, 12_000).1, cx);
        assert_eq!(drawn(&app, cx), Some(width));
        let shown = place(cx, "photo").unwrap().size;
        let most = size(px(width.min(wide) as f32 / 2.), px(high as f32 / 2.));
        assert_eq!(shown, most);
        key(cx, "space");
    }
}

#[gpui::test]
fn what_is_kept_decoded_has_a_limit(cx: &mut TestAppContext) {
    let shots = (1..=9).map(|n| album(n, 1, vec![shot(n, 4000, 2400).into()]));
    let (app, cx) = open(cx, thread_of(shots.collect()));
    show(cx, 10_002, 0);
    let real = page(4000, 2400).1;
    give(&app, &real, cx);
    key(cx, "space");
    for _ in 0..8 {
        key(cx, "right");
        give(&app, &real, cx);
        assert!(viewer(&app, cx, |v| v.held().len()) <= 2);
    }
}

#[gpui::test]
fn enter_shows_the_row_in_the_conversation(cx: &mut TestAppContext) {
    let mut t = thread_of(thread());
    let after = (1..=100).map(|n| text(bc_proto::TurnId(20_000), 30_000 + n));
    t.page.items.extend(after);
    let (app, cx) = open(cx, t);
    show(cx, 10_002, 1);
    key(cx, "enter");
    assert!(!app.dialog(cx));
    focused(cx, context::TRANSCRIPT);
    // Both of its pictures stand below it.
    for picture in ["picture-0", "picture-1"] {
        assert!(place(cx, picture).is_some(), "{picture}");
    }
    // From there back into the viewer, and out of it to the row.
    key(cx, "down enter");
    number(cx, 2, 4);
    key(cx, "escape");
    focused(cx, context::TRANSCRIPT);
}

#[gpui::test]
fn the_row_of_a_subagent_is_in_its_own_conversation(cx: &mut TestAppContext) {
    let agent = subagents::agent(10_003, 0, Status::Running);
    let mut albums = thread();
    let mut inside = album(1, 5, vec![look(photo(5), "/tmp/inside.png")]);
    inside.subagent = Some(agent.id);
    albums.insert(2, inside.clone());
    let mut t = thread_of(albums);
    t.subagents = vec![agent];
    let (app, cx) = open(cx, t);
    inside.subagent = None;
    // The person reads them in the grid.
    key(cx, "ctrl-shift-g f i l t e r escape");
    show(cx, 10_006, 0);
    number(cx, 4, 5);
    key(cx, "enter");
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    let mut own = thread_of(vec![inside]);
    own.albums.clear();
    app.give(10_003, own, cx);
    assert!(place(cx, "picture-0").is_some());
    let picture = place(cx, "picture-0").unwrap().center();
    cx.simulate_click(picture, Modifiers::none());
    number(cx, 4, 5);
}

#[gpui::test]
fn copy_puts_a_png_on_the_clipboard(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, thread_of(thread()));
    show(cx, 10_002, 0);
    give(&app, &Reply::Data(BASE64_STANDARD.encode(png(2))), cx);
    key(cx, "ctrl-c");
    assert!(app.sent.is_empty(), "it is here already");
    let entries = cx.read_from_clipboard().unwrap().into_entries();
    let pictures = entries.filter_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image.bytes),
        _ => None,
    });
    assert_eq!(pictures.collect::<Vec<_>>(), [png(2)]);
    // From the button too, and for one that is not here yet.
    key(cx, "right");
    let button = place(cx, "copy picture").unwrap().center();
    cx.simulate_click(button, Modifiers::none());
    give(&app, &Reply::Data(BASE64_STANDARD.encode(png(3))), cx);
    let entry = cx.read_from_clipboard().unwrap().into_entries().next();
    assert!(matches!(entry, Some(ClipboardEntry::Image(image)) if image.bytes == png(3)));
}

#[gpui::test]
fn a_copy_goes_on_when_the_person_does(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, thread_of(thread()));
    let file = Reply::Data(BASE64_STANDARD.encode(png(2)));
    for (keys, open) in [("escape", false), ("right", true), ("enter", false)] {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(keys.into()));
        show(cx, 10_002, 0);
        key(cx, "ctrl-c");
        key(cx, keys);
        assert_eq!(app.dialog(cx), open, "{keys}");
        give(&app, &file, cx);
        let entry = cx.read_from_clipboard().unwrap().into_entries().next();
        assert!(
            matches!(entry, Some(ClipboardEntry::Image(image)) if image.bytes == png(2)),
            "{keys}"
        );
        if open {
            assert_eq!(viewer(&app, cx, |v| v.copied), None, "it shows another one");
            key(cx, "left ctrl-c");
            give(&app, &file, cx);
            assert_eq!(viewer(&app, cx, |v| v.copied), Some("Copied"));
            key(cx, "escape");
        }
    }
}

#[gpui::test]
fn one_that_cannot_be_shown_says_so_and_disturbs_no_other(cx: &mut TestAppContext) {
    let mut albums = thread();
    let refused = "A picture of a kind that cannot be shown (image/svg+xml, 12 KB).";
    albums[1].looks.push(Look {
        kept: Err(refused.into()),
        file: None,
        original: None,
    });
    let (app, cx) = open(cx, thread_of(albums));
    show(cx, 10_002, 2);
    number(cx, 4, 5);
    assert!(place(cx, format!("words {refused}")).is_some());
    for name in ["zoom", "copy picture"] {
        assert!(place(cx, name).is_none(), "{name}");
    }
    key(cx, "space ctrl-c left");
    let gone = "This picture is no longer there.";
    while !app.sent.is_empty() {
        let (id, _) = next_call(&app.sent);
        let error = CallError {
            code: ErrorCode::NotFound,
            message: gone.into(),
        };
        app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
        cx.run_until_parked();
    }
    assert!(place(cx, format!("words {gone}")).is_some());
    for name in ["zoom", "copy picture"] {
        assert!(place(cx, name).is_none(), "{name}");
    }
    key(cx, "left");
    give(&app, &Reply::Data(BASE64_STANDARD.encode(png(2))), cx);
    assert_eq!(drawn(&app, cx), Some(80));
}

#[gpui::test]
fn place_and_zoom_end_with_a_picture_that_is_taken_back(cx: &mut TestAppContext) {
    for (next, stays) in [((4000, 2400), true), ((2400, 4000), false)] {
        let all = [(1, 4000, 2400), (2, next.0, next.1)];
        let albums = all.map(|(n, w, h)| album(n, 1, vec![shot(n, w, h).into()]));
        let (app, cx) = open(cx, thread_of(albums.into()));
        show(cx, 10_002, 0);
        key(cx, "space");
        give(&app, &page(4000, 2400).1, cx);
        key(cx, "home");
        let moved = offset(&app, cx);
        assert_ne!(moved, Point::default());
        app.albums(vec![], vec![ItemId(10_002)], cx);
        number(cx, 1, 1);
        let now = (offset(&app, cx), viewer(&app, cx, |v| v.zoom));
        let expected = match stays {
            true => (moved, Some(Zoom::Real)),
            false => (Point::default(), None),
        };
        assert_eq!(now, expected);
    }
}

#[gpui::test]
fn pictures_that_come_and_go_leave_the_one_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = open(cx, thread_of(thread()));
    show(cx, 10_002, 1);
    // One before it, by a subagent whose call ended later, and one after it.
    app.albums(
        vec![
            album(1, 0, vec![photo(1).into(), photo(6).into()]),
            album(3, 1, vec![photo(7).into()]),
        ],
        vec![],
        cx,
    );
    number(cx, 4, 6);
    let id = viewer(&app, cx, |v| v.shots[v.at].look.clone());
    assert_eq!(id, photo(3).into());
    // The message was taken back.
    app.albums(vec![], vec![ItemId(10_002)], cx);
    number(cx, 4, 4);
    let all = [10_001, 20_002, 30_002].map(ItemId);
    app.albums(vec![], all.into(), cx);
    assert!(!app.dialog(cx));
}

#[gpui::test]
fn a_picture_can_still_take_the_person_into_one_subagent(cx: &mut TestAppContext) {
    let agent = subagents::agent(10_003, 0, Status::Running);
    let mut inside = album(1, 5, vec![look(photo(5), "/tmp/inside.png")]);
    inside.subagent = Some(agent.id);
    let mut albums = thread();
    albums.insert(2, inside.clone());
    let mut t = thread_of(albums);
    t.subagents = vec![agent];
    let (app, cx) = open(cx, t);
    app.push(ServerMsg::Off([Feature::Subagents].into()), cx);
    show(cx, 10_006, 0);
    key(cx, "enter");
    assert_eq!(app.tab(cx), Some(Tab::Subagents));
    inside.subagent = None;
    app.give(10_003, thread_of(vec![inside]), cx);
    assert!(place(cx, "picture-0").is_some());
    assert!(place(cx, "back 0").is_none());
}
