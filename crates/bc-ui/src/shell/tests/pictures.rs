use super::super::pictures::{Viewer, space};
use super::*;
use crate::previews::tests::{photo, png};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{
    Activity, Content, Item, ItemId, Live, Page, Picture, Place, Prompt, Status, Transcript, Turn,
    TurnId,
};
use gpui::{ClipboardItem, Image, ImageFormat, MouseButton, MouseDownEvent, MouseUpEvent};
use std::sync::Arc;

fn draft(f: &Fixture, photos: Vec<Picture>, cx: &mut VisualTestContext) {
    let (id, call) = next_call(&f.sent);
    assert_eq!(
        call,
        Call::Open {
            thread: ThreadId(1)
        }
    );
    f.reply(id, Reply::Opened(Default::default()), cx);
    let (id, call) = next_call(&f.sent);
    assert_eq!(
        call,
        Call::Draft {
            place: Place::Thread(ThreadId(1))
        }
    );
    f.reply(
        id,
        Reply::Draft(
            Prompt {
                text: "ab".into(),
                pictures: photos,
            }
            .into(),
        ),
        cx,
    );
    while !f.sent.is_empty() {
        let (id, call) = f.call();
        assert!(matches!(call, Call::Picture { small: true, .. }));
        f.reply(id, Reply::Data(BASE64_STANDARD.encode(png(1))), cx);
    }
}

#[gpui::test]
fn a_picture_in_a_single_line_field_preserves_the_selection(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx, snapshot(3));
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
        ImageFormat::Png,
        png(1),
    )));
    for keys in ["ctrl-k", "f2", "ctrl-shift-n", "ctrl-o"] {
        key(cx, keys);
        cx.simulate_keystrokes("a b secondary-a");
        let field = cx.update(|w, cx| w.focused_input(cx).unwrap());
        let before = field.read_with(cx, |i, _| i.value());
        assert!(!before.is_empty());
        key(cx, "ctrl-v shift-insert");
        field.read_with(cx, |i, _| {
            assert_eq!(i.value(), before);
            assert_eq!(i.selected_value(), before);
        });
        key(cx, "escape escape");
    }
}

#[gpui::test]
fn click_or_keys_open_one_message_and_restore_focus_on_every_exit(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    draft(&f, vec![photo(1), photo(2)], cx);
    key(cx, "left");
    let tile = cx.debug_bounds("tile-0").unwrap().center();
    cx.simulate_click(tile, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::PHOTO);
    assert_eq!(
        cx.debug_bounds("photo").unwrap().size,
        size(px(40.), px(20.))
    );
    let (first, call) = f.call();
    assert_eq!(
        call,
        Call::Picture {
            id: photo(1).id,
            small: false
        }
    );
    key(cx, "right");
    let (second, call) = f.call();
    assert_eq!(
        call,
        Call::Picture {
            id: photo(2).id,
            small: false
        }
    );
    f.reply(first, Reply::Data(BASE64_STANDARD.encode(png(1))), cx);
    f.reply(second, Reply::Data(BASE64_STANDARD.encode(png(2))), cx);
    assert_eq!(viewer(&f, cx, |v| v.at), 1);
    assert!(sharp(&f, cx));
    key(cx, "left escape");
    focused(cx, context::COMPOSER);
    let field = cx.update(|w, cx| w.focused_input(cx).unwrap());
    assert_eq!(field.read_with(cx, |i, _| i.cursor()), 1);
    key(cx, "up enter");
    focused(cx, context::PHOTO);
    key(cx, "ctrl-w");
    focused(cx, context::TILES);
    key(cx, "space");
    focused(cx, context::PHOTO);
    click(cx, 5., 5.);
    cx.run_until_parked();
    focused(cx, context::TILES);
    assert!(!f.dialog(cx));
}

/// A page of `width` x `height` pixels.
pub fn page(width: u32, height: u32) -> (Picture, Reply) {
    let mut file = Vec::new();
    image::GrayImage::new(width, height)
        .write_with_encoder(image::codecs::png::PngEncoder::new(&mut file))
        .unwrap();
    let picture = Picture {
        width,
        height,
        ..photo(1)
    };
    (picture, Reply::Data(BASE64_STANDARD.encode(file)))
}

pub fn viewer<R>(f: &Fixture, cx: &VisualTestContext, read: impl FnOnce(&Viewer) -> R) -> R {
    f.shell
        .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
            Dialog::Pictures(viewer) => read(viewer),
            _ => panic!("another dialog"),
        })
}

/// The width of what it draws, once that is decoded.
pub fn drawn(f: &Fixture, cx: &mut VisualTestContext) -> Option<u32> {
    let space = cx.update(|window, _| space(window));
    viewer(f, cx, |v| v.sharp(space).map(|large| large.width))
}

fn sharp(f: &Fixture, cx: &mut VisualTestContext) -> bool {
    drawn(f, cx).is_some()
}

fn resize(cx: &mut VisualTestContext, width: f32, height: f32) {
    cx.simulate_resize(size(px(width), px(height)));
    cx.run_until_parked();
}

#[gpui::test]
fn a_long_page_scrolls_and_draws_only_what_is_in_sight(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    // On the screen of the tests a point has two pixels.
    let (picture, file) = page(1000, 10_000);
    draft(&f, vec![picture], cx);
    key(cx, "up enter");
    resize(cx, 600., 688.);
    let photo = |cx: &mut VisualTestContext| cx.debug_bounds("photo").unwrap().size;
    assert_eq!(photo(cx), size(px(500.), px(600.)));
    let (id, _) = f.call();
    f.reply(id, file, cx);
    assert_eq!(photo(cx), size(px(500.), px(600.)));
    let seen = |cx: &mut VisualTestContext| {
        ["slice-0", "slice-1", "slice-2"].map(|slice| cx.debug_bounds(slice).is_some())
    };
    let y = |cx: &VisualTestContext| viewer(&f, cx, |v| v.scroll.offset().y);
    assert_eq!(seen(cx), [true, false, false]);
    key(cx, "down down");
    assert_eq!(y(cx), px(-128.));
    key(cx, "pagedown pagedown pagedown");
    assert_eq!(y(cx), px(-1928.));
    assert_eq!(seen(cx), [true, true, false]);
    key(cx, "pagedown pagedown pagedown pagedown pagedown pagedown");
    assert_eq!(y(cx), px(-4400.));
    assert_eq!(seen(cx), [false, false, true]);
    // A lower window can show less, and still the end of the page.
    resize(cx, 600., 388.);
    key(cx, "pagedown");
    assert_eq!(y(cx), px(-4700.));
    key(cx, "pageup pageup pageup up");
    assert_eq!(y(cx), px(-4700. + 900. + 64.));
    assert_eq!(seen(cx), [false, true, false]);
}

#[gpui::test]
fn a_window_that_changes_its_size_reads_the_file_once(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    let (picture, file) = page(2000, 1000);
    draft(&f, vec![picture], cx);
    key(cx, "up enter");
    let (id, _) = f.call();
    for width in [700., 600., 500.] {
        resize(cx, width, 600.);
        assert_eq!(
            cx.debug_bounds("photo").unwrap().size,
            size(px(width - 24.), px((width - 24.) / 2.))
        );
    }
    f.reply(id, file, cx);
    let made = |cx: &mut VisualTestContext| drawn(&f, cx).unwrap();
    assert_eq!(made(cx), 952);
    let slice = |cx: &mut VisualTestContext| {
        let space = cx.update(|window, _| space(window));
        viewer(&f, cx, |v| {
            Arc::downgrade(&v.sharp(space).unwrap().slices[0].image)
        })
    };
    let first = slice(cx);
    resize(cx, 800., 600.);
    assert_eq!(made(cx), 1552);
    assert!(first.upgrade().is_none());
    let second = slice(cx);
    key(cx, "escape");
    assert!(second.upgrade().is_none());
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn the_original_comes_with_the_next_connection_or_is_gone(cx: &mut TestAppContext) {
    let (mut f, cx) = setup(cx, snapshot(2));
    let (picture, file) = page(200, 100);
    draft(&f, vec![picture, photo(2)], cx);
    key(cx, "up left enter");
    let of = |picture: Picture| Call::Picture {
        id: picture.id,
        small: false,
    };
    assert_eq!(f.call().1, of(picture));
    let (send, sent) = smol::channel::unbounded();
    f.sent = sent;
    let events = vec![Event::Down(Down::Lost(String::new())), Event::Up { send }];
    f.store.update(cx, |s, cx| s.receive(events, cx));
    cx.run_until_parked();
    assert_eq!(f.call().1, Call::Watch);
    let (id, call) = f.call();
    assert_eq!(call, of(picture));
    f.reply(id, file, cx);
    assert!(sharp(&f, cx));
    key(cx, "right");
    let (id, call) = f.call();
    assert_eq!(call, of(photo(2)));
    let error = bc_proto::CallError {
        code: bc_proto::ErrorCode::NotFound,
        message: String::new(),
    };
    f.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
    assert!(!sharp(&f, cx));
    // It was read before.
    key(cx, "left");
    assert!(sharp(&f, cx));
    assert!(f.sent.is_empty());
}

#[gpui::test]
fn the_composer_can_show_the_original_before_the_daemon_has_it(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    draft(&f, vec![], cx);
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
        ImageFormat::Png,
        png(2),
    )));
    key(cx, "ctrl-a ctrl-v");
    focused(cx, context::COMPOSER);
    let field = cx.update(|w, cx| w.focused_input(cx).unwrap());
    assert_eq!(field.read_with(cx, |i, _| i.value()), "ab [Image #1] ");
    assert!(matches!(f.call().1, Call::KeepPicture { .. }));
    let tile = cx.debug_bounds("tile-0").unwrap().center();
    cx.simulate_click(tile, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::PHOTO);
    assert!(sharp(&f, cx));
    assert!(f.sent.is_empty());
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    assert_eq!(field.read_with(cx, |i, _| i.cursor()), 14);
}

#[gpui::test]
fn a_thread_that_starts_leaves_the_keyboard_in_the_dialog(cx: &mut TestAppContext) {
    let mut data = snapshot(2);
    data.projects[0].config = Some(thread(1).config);
    let (f, cx) = setup(cx, data);
    f.shell.update_in(cx, |shell, window, cx| {
        shell.open(Showing::New(ProjectId(1)), window, cx);
    });
    cx.run_until_parked();
    let place = Place::NewIn(ProjectId(1));
    let prompt = Prompt {
        text: "look".into(),
        pictures: vec![photo(1)],
    };
    f.push(
        ServerMsg::Draft {
            place,
            prompt: prompt.into(),
        },
        cx,
    );
    key(cx, "enter");
    let start = loop {
        if let (id, Call::StartInteractive { .. }) = f.call() {
            break id;
        }
    };
    let tile = cx.debug_bounds("tile-0").unwrap().center();
    cx.simulate_click(tile, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::PHOTO);
    f.reply(start, Reply::Thread(ThreadId(2)), cx);
    assert_eq!(f.showing(cx), Some(Showing::Thread(ThreadId(2))));
    focused(cx, context::PHOTO);
    key(cx, "escape");
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn a_long_press_of_escape_closes_the_view_and_does_not_stop_the_turn(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    let (open, _) = next_call(&f.sent);
    let turn = Turn {
        id: TurnId(1),
        account: Some(AccountId(1)),
        by_agent: false,
        at: 0,
        end: None,
    };
    let message = Item {
        id: ItemId(1),
        turn: Some(turn.id),
        at: 0,
        ended: None,
        status: Status::Done,
        parts: vec![],
        content: Content::User(Prompt {
            text: "look".into(),
            pictures: vec![photo(1)],
        }),
    };
    let transcript = Transcript {
        page: Page {
            items: vec![message],
            turns: vec![turn],
            ..Default::default()
        },
        live: Live {
            activity: Activity::Working,
            ..Default::default()
        },
        albums: vec![bc_proto::Album {
            item: ItemId(1),
            subagent: None,
            at: 0,
            call: None,
            tool: None,
            turn: None,
            looks: vec![photo(1).into()],
        }],
        ..Default::default()
    };
    f.reply(open, Reply::Opened(transcript), cx);
    let (draft, _) = next_call(&f.sent);
    f.reply(draft, Reply::Draft(Prompt::default().into()), cx);
    // The transcript replays its last frame, without the bounds, until something changes.
    resize(cx, 1100., 800.);
    let picture = cx.debug_bounds("picture-0").unwrap().center();
    cx.simulate_click(picture, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::PHOTO);
    while f.sent.try_recv().is_ok() {}
    for _ in 0..5 {
        hold(cx, Keystroke::parse("escape").unwrap());
        focused(cx, context::COMPOSER);
    }
    assert!(!f.dialog(cx));
    assert!(f.sent.is_empty());
    let up = gpui::KeyUpEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
    };
    cx.simulate_event(up);
    key(cx, "escape");
    let stop = Call::Stop {
        thread: ThreadId(1),
        force: false,
    };
    assert_eq!(f.call().1, stop);
}

#[gpui::test]
fn a_long_press_of_enter_opens_a_thread_and_does_not_send_its_draft(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    draft(&f, vec![], cx);
    key(cx, "f6");
    focused(cx, context::SIDEBAR);
    let enter = Keystroke::parse("enter").unwrap();
    for _ in 0..5 {
        hold(cx, enter.clone());
        focused(cx, context::COMPOSER);
    }
    assert!(f.sent.is_empty());
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    key(cx, "enter");
    assert!(matches!(f.call().1, Call::Send { .. }));
}

#[gpui::test]
fn tab_stays_in_the_view(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    draft(&f, vec![photo(1), photo(2), photo(3)], cx);
    key(cx, "up enter");
    let index = |cx: &VisualTestContext| viewer(&f, cx, |v| v.at);
    for tab in ["tab", "shift-tab"] {
        for _ in 0..8 {
            key(cx, tab);
            focused(cx, context::PHOTO);
        }
        key(cx, "left");
    }
    assert_eq!(index(cx), 0);
    hold(cx, Keystroke::parse("right").unwrap());
    hold(cx, Keystroke::parse("right").unwrap());
    assert_eq!(index(cx), 2);
    key(cx, "tab escape");
    assert!(!f.dialog(cx));
}

#[gpui::test]
fn a_double_click_opens_the_view(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    draft(&f, vec![photo(1)], cx);
    let click = |cx: &mut VisualTestContext, position, click_count| {
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::none(),
            click_count,
        });
        cx.run_until_parked();
    };
    let tile = cx.debug_bounds("tile-0").unwrap().center();
    click(cx, tile, 1);
    assert!(!cx.debug_bounds("photo").unwrap().contains(&tile));
    click(cx, tile, 2);
    focused(cx, context::PHOTO);
    click(cx, tile, 1);
    assert!(!f.dialog(cx));
}

#[gpui::test]
fn whoever_steps_past_a_picture_does_not_wait_for_it(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, snapshot(2));
    draft(&f, vec![photo(1), photo(2), photo(3)], cx);
    key(cx, "up left left enter");
    let busy = viewer(&f, cx, |v| v.decoding.try_lock_arc().unwrap());
    for n in 1..=3 {
        let (id, _) = f.call();
        f.reply(id, Reply::Data(BASE64_STANDARD.encode(png(n))), cx);
        assert!(!sharp(&f, cx));
        key(cx, "right");
    }
    drop(busy);
    cx.run_until_parked();
    assert!(sharp(&f, cx));
    assert_eq!(viewer(&f, cx, Viewer::held), [photo(3).id]);
}
