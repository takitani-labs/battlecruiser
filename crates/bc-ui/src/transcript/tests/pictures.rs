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
    assert_eq!(f.events.try_recv().unwrap(), "photo 1/2");
    cx.simulate_keystrokes("enter");
    assert_eq!(f.events.try_recv().unwrap(), "photo 0/2");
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
    cx.simulate_keystrokes("end ctrl-c");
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
    cx.simulate_keystrokes("ctrl-c");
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
