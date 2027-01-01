use super::*;
use crate::previews::tests::{photo, png};
use base64::{Engine as _, prelude::BASE64_STANDARD};

fn message(text: &str, which: &[u8]) -> Prompt {
    Prompt {
        text: text.into(),
        pictures: which.iter().copied().map(photo).collect(),
    }
}

#[gpui::test]
fn a_picture_only_message_has_its_final_height_before_it_loads(cx: &mut TestAppContext) {
    let mut t = data("");
    t.page.items[0].content = Content::User(message("", &[1, 2]));
    let (f, cx) = setup(cx, t);
    let bounds = cx.debug_bounds("picture-1").unwrap();
    assert_eq!(bounds.size, size(px(64.), px(32.)));
    assert_eq!(f.view.read_with(cx, |v, _| v.rows.len()), 1);
    for n in 1..=2 {
        let (id, call) = next_call(&f.sent);
        assert_eq!(
            call,
            Call::Picture {
                id: photo(n).id,
                small: true
            }
        );
        f.push(
            ServerMsg::Reply {
                id,
                result: Ok(Reply::Data(BASE64_STANDARD.encode(png(n)))),
            },
            cx,
        );
    }
    assert_eq!(cx.debug_bounds("picture-1"), Some(bounds));
    cx.simulate_click(bounds.center(), Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), "photo 1 of 11");
    cx.simulate_keystrokes("enter");
    assert_eq!(f.events.try_recv().unwrap(), "photo 0 of 11");
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn pending_states_keep_their_pictures_and_enter_still_takes_them_back(cx: &mut TestAppContext) {
    let mut t = data("");
    let request = RequestId::from_u128(12);
    t.live.pending.push(Pending {
        request,
        prompt: message("", &[1]),
        state: PendingState::Waiting,
    });
    let (f, cx) = setup(cx, t.clone());
    for state in [
        PendingState::Waiting,
        PendingState::NotSent,
        PendingState::Unsure,
    ] {
        t.live.pending[0].state = state;
        f.push(
            ServerMsg::Change(Change {
                thread: THREAD,
                items: vec![],
                turns: vec![],
                removed: vec![],
                live: Some(t.live.clone()),
            }),
            cx,
        );
        let b = cx.debug_bounds("picture-0").unwrap();
        cx.simulate_click(b.center(), Modifiers::none());
        assert_eq!(f.events.try_recv().unwrap(), "photo 0/1");
        cx.simulate_keystrokes("enter");
        assert_eq!(f.events.try_recv().unwrap(), request.to_string());
    }
}

#[gpui::test]
fn hybrid_offers_take_back_only_after_the_first_paste_is_unconfirmed(cx: &mut TestAppContext) {
    let mut t = data("");
    let request = RequestId::from_u128(12);
    t.live.interactive = Some(bc_proto::Interactive {
        instance: RequestId::new_v4(),
        ready: true,
        detached: false,
        recorded: false,
        prompt: None,
    });
    t.live.pending.push(Pending {
        request,
        prompt: message("check this", &[1]),
        state: PendingState::Waiting,
    });
    let (f, cx) = setup(cx, t.clone());
    assert!(cx.debug_bounds("take-back").is_none());
    t.live.pending[0].state = PendingState::Unsure;
    f.push(
        ServerMsg::Change(Change {
            thread: THREAD,
            items: vec![],
            turns: vec![],
            removed: vec![],
            live: Some(t.live),
        }),
        cx,
    );
    let b = cx.debug_bounds("take-back").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), request.to_string());
}

#[gpui::test]
fn a_selection_skips_picture_only_rows_and_a_copy_gets_every_folded_line(cx: &mut TestAppContext) {
    let mut t = data("");
    let long = "words\n".repeat(14);
    let row = |id, prompt| Item {
        id: ItemId(id),
        ..item(Content::User(prompt))
    };
    t.page.items = vec![
        row(11, message("before", &[])),
        row(12, message("", &[1])),
        row(13, message(&long, &[2])),
    ];
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("end secondary-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), long);
    cx.simulate_resize(size(px(900.), px(700.)));
    cx.run_until_parked();
    let pos = |id, n| {
        f.view
            .read_with(cx, |v, _| v.frame.position(Key::Message(ItemId(id), 0), n))
    };
    let (a, b) = (pos(11, 2), pos(13, 3));
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "fore\nwor"
    );
}

#[gpui::test]
fn a_thousand_pictures_only_request_the_rows_painted(cx: &mut TestAppContext) {
    let mut t = data("");
    let picture = photo(1);
    t.page.items = (0..1000i64)
        .map(|i| {
            let mut picture = picture;
            picture.id.0[..8].copy_from_slice(&i.to_le_bytes());
            Item {
                id: ItemId(11 + i),
                ..item(Content::User(Prompt {
                    text: String::new(),
                    pictures: vec![picture],
                }))
            }
        })
        .collect();
    let (f, cx) = setup(cx, t);
    assert!(
        !f.sent.is_empty() && f.sent.len() < 10,
        "{} requested",
        f.sent.len()
    );
    let mut ids = Vec::new();
    while !f.sent.is_empty() {
        let (_, Call::Picture { id, small: true }) = next_call(&f.sent) else {
            panic!()
        };
        ids.push(i64::from_le_bytes(id.0[..8].try_into().unwrap()));
    }
    assert!(ids.contains(&999));
    assert!(ids.iter().all(|n| *n > 990));
    for _ in 0..20 {
        cx.simulate_keystrokes("pageup");
    }
    assert!(f.view.read_with(cx, |v, cx| v.previews.read(cx).len()) <= 16);
}

#[gpui::test]
fn a_picture_leaves_room_for_the_label_beside_it(cx: &mut TestAppContext) {
    let wide = Picture {
        width: 1920,
        height: 1080,
        ..photo(1)
    };
    let mut t = data("");
    t.live.pending.push(Pending {
        request: RequestId::from_u128(12),
        prompt: Prompt {
            text: String::new(),
            pictures: vec![wide],
        },
        state: PendingState::Unsure,
    });
    let (_f, cx) = setup(cx, t);
    for width in [1200., 700., 560., 480., 400.] {
        cx.simulate_resize(size(px(width), px(600.)));
        cx.run_until_parked();
        let picture = cx.debug_bounds("picture-0").unwrap();
        let label = cx.debug_bounds("pending").unwrap();
        assert!(picture.right() <= label.left(), "{width}");
        assert!(width < 700. || picture.size.width == px(320.), "{width}");
    }
}

fn seen(kept: Result<Picture, &str>) -> Part {
    let look = Look {
        kept: kept.map_err(Into::into),
        file: Some("/tmp/shots/m1.png".into()),
        original: None,
    };
    Part {
        picture: Some(look),
        ..part(Format::Plain, "")
    }
}

/// Calls that ended, each with these parts, below a message.
fn looking(calls: Vec<Vec<Part>>) -> proto::Transcript {
    let mut t = data("");
    t.page.items = vec![item(Content::User(message("look", &[])))];
    for (n, parts) in calls.into_iter().enumerate() {
        let id = ItemId(12 + n as i64);
        let status = Status::Failed;
        // A failed one stands alone.
        t.page.items.push(Item {
            id,
            status,
            parts,
            ..call()
        });
    }
    t
}

fn wide(n: u8) -> Picture {
    Picture {
        width: 1131,
        height: 658,
        ..photo(n)
    }
}

/// Answers all that asks for a picture, and says how many did.
fn serve(f: &Fixture, cx: &mut VisualTestContext) -> usize {
    let mut served = 0;
    while !f.sent.is_empty() {
        let (id, call) = next_call(&f.sent);
        assert!(
            matches!(call, Call::Picture { small: true, .. }),
            "{call:?}"
        );
        let result = Ok(Reply::Data(BASE64_STANDARD.encode(png(1))));
        f.push(ServerMsg::Reply { id, result }, cx);
        served += 1;
    }
    served
}

/// Where the row of this call is.
fn row(f: &Fixture, cx: &VisualTestContext, item: i64) -> gpui::Bounds<Pixels> {
    f.view.read_with(cx, |v, _| {
        let ix = v.index(Key::Call(ItemId(item))).unwrap();
        v.list.bounds_for_item(ix).unwrap()
    })
}

fn rest_on(cx: &mut VisualTestContext, f: &Fixture, item: i64) {
    let at = row(f, cx, item).origin + point(px(200.), px(12.));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_rows_around_the_pictures_of_a_call_do_not_move_when_these_arrive(cx: &mut TestAppContext) {
    let t = looking(vec![
        vec![
            seen(Ok(wide(1))),
            seen(Ok(photo(2))),
            seen(Err("The picture is empty.")),
        ],
        vec![],
    ]);
    let (f, cx) = setup(cx, t);
    assert!(f.sent.is_empty(), "nobody saw them yet");
    f.view
        .update(cx, |v, cx| v.activate(Key::Call(ItemId(12)), cx));
    cx.run_until_parked();
    let names = ["picture-0", "picture-1", "sign Some(Failed)", "hint"];
    let before = names.map(|name| cx.debug_bounds(name));
    // It fits between the rows, and a small one has room for words.
    assert_eq!(before[0].unwrap().size, size(px(320.), px(186.5)));
    assert_eq!(before[1].unwrap().size, size(px(160.), px(64.)));
    assert_eq!(serve(&f, cx), 2);
    assert_eq!(names.map(|name| cx.debug_bounds(name)), before);
    cx.simulate_click(before[1].unwrap().center(), Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), "photo 1 of 12");
    f.view
        .update(cx, |v, cx| v.activate(Key::Pictures((ItemId(12), 0)), cx));
    assert_eq!(f.events.try_recv().unwrap(), "photo 0 of 12");
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn a_closed_row_shows_its_picture_to_the_pointer_that_rests_on_it(cx: &mut TestAppContext) {
    let t = looking(vec![
        vec![seen(Ok(wide(1))), seen(Ok(photo(2))), seen(Ok(photo(3)))],
        vec![seen(Ok(photo(2)))],
        vec![seen(Err("The picture is empty."))],
        vec![],
    ]);
    let (f, cx) = setup(cx, t);
    cx.update(|window, _| window.activate_window());
    assert!(cx.debug_bounds("has pictures").is_some());
    rest_on(cx, &f, 12);
    assert!(cx.debug_bounds("peek").is_none());
    assert!(f.sent.is_empty(), "it only passes by");
    advance(150, cx);
    let peek = cx.debug_bounds("peek").unwrap();
    // With a line that says how many more there are.
    assert_eq!(peek.size, size(px(320.), px(210.5)));
    assert!(peek.left() > px(200.), "{peek:?}");
    assert_eq!(serve(&f, cx), 1, "only the first of them shows");
    // From there on it comes at once.
    rest_on(cx, &f, 13);
    assert_eq!(
        cx.debug_bounds("peek").unwrap().size,
        size(px(160.), px(64.))
    );
    assert_eq!(serve(&f, cx), 1);
    rest_on(cx, &f, 14);
    assert!(cx.debug_bounds("words The picture is empty.").is_some());
    rest_on(cx, &f, 15);
    assert!(cx.debug_bounds("peek").is_none());
    // An open row has them below it.
    rest_on(cx, &f, 12);
    advance(150, cx);
    assert!(cx.debug_bounds("peek").is_some());
    f.view
        .update(cx, |v, cx| v.activate(Key::Call(ItemId(12)), cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("peek").is_none());
}

#[gpui::test]
fn the_pointer_that_leaves_takes_the_picture_along(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, looking(vec![vec![seen(Ok(photo(1)))]]));
    cx.update(|window, _| window.activate_window());
    rest_on(cx, &f, 12);
    advance(149, cx);
    cx.simulate_mouse_move(point(px(5.), px(390.)), None, Modifiers::none());
    advance(1000, cx);
    assert!(cx.debug_bounds("peek").is_none());
    assert!(f.sent.is_empty());
    rest_on(cx, &f, 12);
    advance(150, cx);
    assert!(cx.debug_bounds("peek").is_some());
    cx.simulate_event(gpui::MouseExitEvent::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("peek").is_none());
}

#[gpui::test]
fn no_picture_pops_up_over_a_selection_or_in_a_window_behind_another(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, looking(vec![vec![seen(Ok(photo(1)))]]));
    let shows = |cx: &mut VisualTestContext| {
        advance(150, cx);
        cx.debug_bounds("peek").is_some()
    };
    rest_on(cx, &f, 12);
    assert!(!shows(cx), "the window is behind another");
    cx.update(|window, _| window.activate_window());
    let row = row(&f, cx, 12).origin + point(px(200.), px(12.));
    let key = Key::Message(ItemId(11), 0);
    let text = f.view.read_with(cx, |v, _| v.frame.position(key, 2));
    let (left, none) = (MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_down(text, left, none);
    cx.simulate_mouse_move(row, left, none);
    assert!(!shows(cx), "somebody selects text");
    cx.simulate_mouse_up(row, left, none);
    rest_on(cx, &f, 12);
    assert!(shows(cx));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(!shows(cx));
}

#[gpui::test]
fn the_keyboard_sees_the_picture_of_the_row_that_it_is_on(cx: &mut TestAppContext) {
    let t = looking(vec![
        vec![seen(Ok(wide(1)))],
        vec![],
        vec![seen(Ok(photo(2)))],
    ]);
    let (f, cx) = setup(cx, t);
    cx.update(|window, _| window.activate_window());
    cx.simulate_keystrokes("home down");
    advance(150, cx);
    let (peek, below) = (cx.debug_bounds("peek").unwrap(), row(&f, cx, 12));
    assert!(peek.top() >= below.bottom(), "{peek:?} {below:?}");
    cx.simulate_keystrokes("down");
    assert!(cx.debug_bounds("peek").is_none());
    cx.simulate_keystrokes("down");
    advance(150, cx);
    assert!(cx.debug_bounds("peek").is_some());
    // Enter opens the row, and once more the first of its pictures.
    cx.simulate_keystrokes("enter");
    assert!(cx.debug_bounds("peek").is_none());
    assert!(cx.debug_bounds("picture-0").is_some());
    cx.simulate_keystrokes("down enter");
    assert_eq!(f.events.try_recv().unwrap(), "photo 0 of 14");
}

#[gpui::test]
fn a_thousand_rows_with_pictures_ask_for_none(cx: &mut TestAppContext) {
    let calls = (0..1000).map(|n| vec![seen(Ok(photo(n as u8)))]).collect();
    let (f, cx) = setup(cx, looking(calls));
    for _ in 0..20 {
        cx.simulate_keystrokes("pageup");
    }
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn a_row_is_found_in_older_pages_and_opened(cx: &mut TestAppContext) {
    let mut t = looking(vec![vec![]]);
    t.page.more = Some(TURN.0);
    let (f, cx) = setup(cx, t);
    f.view.update(cx, |v, cx| v.reveal(ItemId(5), cx));
    let older = |first: i64, more| {
        let turn = TurnId(first);
        let mut page = looking(vec![vec![], vec![seen(Ok(photo(1)))], vec![]]).page;
        page.turns[0].id = turn;
        page.turns[0].end = Some(End {
            at: 5,
            outcome: Outcome::Completed,
        });
        for (n, item) in page.items.iter_mut().enumerate() {
            (item.id, item.turn) = (ItemId(first + n as i64), Some(turn));
            item.status = Status::Done;
        }
        page.more = more;
        page
    };
    for (before, first, more) in [(10, 7, Some(7)), (7, 3, None)] {
        let (id, call) = next_call(&f.sent);
        let thread = THREAD;
        assert_eq!(call, Call::Older { thread, before });
        let mut page = older(first, more);
        if first == 7 {
            page.items.truncate(2);
        }
        let result = Ok(Reply::Older(page));
        f.push(ServerMsg::Reply { id, result }, cx);
    }
    let there = Key::Call(ItemId(5));
    assert_eq!(f.view.read_with(cx, |v, _| v.cursor), Some(there));
    let row = row(&f, cx, 5);
    assert!(row.top() >= px(0.) && row.bottom() <= px(400.), "{row:?}");
    assert!(cx.debug_bounds("picture-0").is_some());
    // One that is nowhere is given up, and somebody who goes elsewhere is not pulled back.
    f.view.update(cx, |v, cx| v.reveal(ItemId(2), cx));
    assert_eq!(f.view.read_with(cx, |v, _| v.seeking), None);
}

#[gpui::test]
fn a_tag_far_down_in_a_message_that_waits_opens_its_picture(cx: &mut TestAppContext) {
    let mut t = data("");
    let request = RequestId::from_u128(12);
    t.live.pending.push(Pending {
        request,
        prompt: message(&format!("{}[Image #1]", "a line\n".repeat(12)), &[1]),
        state: PendingState::Waiting,
    });
    let (f, cx) = setup(cx, t);
    cx.simulate_resize(size(px(900.), px(1600.)));
    f.view.update(cx, |v, cx| {
        v.model.open.insert(Key::Pending(request, 0));
        v.rebuild(cx);
        cx.notify();
    });
    cx.run_until_parked();
    let at = f.view.read_with(cx, |v, _| {
        let (key, place) = (v.rows.iter())
            .find_map(|row| Some((row.key, row.text().find("[Image")?)))
            .unwrap();
        assert_eq!(key, Key::Pending(request, 1));
        v.frame.position(key, place + 2)
    });
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), "photo 0/1");
}
