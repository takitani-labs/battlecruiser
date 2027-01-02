use super::*;
use crate::clipboard::Source;
use crate::previews::tests::{photo, png};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{Answer, Pending, PendingState, Picture, Prompt};
use gpui::{ImageFormat, px};
use sending::{disconnect, reconnect};

const HERE: Place = Place::Thread(ONE);

pub(super) fn prompt(text: &str, pictures: &[u8]) -> Prompt {
    Prompt {
        text: text.into(),
        pictures: pictures.iter().copied().map(photo).collect(),
    }
}

/// Tiles that show these.
pub(super) fn shown<const N: usize>(pictures: [u8; N]) -> [Option<Picture>; N] {
    pictures.map(|n| Some(photo(n)))
}

impl Ui<'_> {
    fn attach<const N: usize>(&mut self, sources: [Source; N]) {
        self.update(|p, w, cx| p.attach(HERE, sources.into(), false, w, cx));
        self.cx.run_until_parked();
    }

    /// The daemon answers in an order of its own, and every save.
    fn keep_all(&mut self, order: &[u8]) {
        let mut calls = Vec::new();
        for n in order {
            let data = BASE64_STANDARD.encode(png(*n));
            loop {
                while !self.calls.is_empty() {
                    calls.push(self.next());
                }
                let of = |(_, call): &(u64, Call)| matches!(call, Call::KeepPicture { data: other, .. } if *other == data);
                if let Some(at) = calls.iter().position(of) {
                    let (id, _) = calls.remove(at);
                    self.reply(id, Ok(Reply::Picture(photo(*n))));
                    break;
                }
                let save = calls
                    .iter()
                    .position(|(_, call)| matches!(call, Call::SaveDraft { .. }));
                let (id, _) = calls.remove(save.expect("the picture is on its way"));
                self.reply(id, Ok(Reply::Done));
            }
        }
        while let Some((id, call)) = calls
            .pop()
            .or_else(|| (!self.calls.is_empty()).then(|| self.next()))
        {
            assert!(matches!(call, Call::SaveDraft { .. }), "{call:?}");
            self.reply(id, Ok(Reply::Done));
        }
    }

    pub(super) fn paste_picture(&mut self, n: u8, key: &str) {
        self.cx
            .write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Png,
                png(n),
            )));
        self.keys(key);
    }

    pub(super) fn keep(&self, n: u8) -> u64 {
        let (id, call) = self.next();
        assert_eq!(
            call,
            Call::KeepPicture {
                data: BASE64_STANDARD.encode(png(n)),
                small: None,
                width: 80,
                height: 40
            }
        );
        id
    }

    pub(super) fn save(&self, place: Place, was: Prompt, prompt: Prompt) -> u64 {
        let (id, call) = self.next();
        assert_eq!(
            call,
            Call::SaveDraft {
                place,
                was,
                prompt: prompt.into()
            }
        );
        id
    }

    pub(super) fn tiles(&mut self) -> Vec<Option<Picture>> {
        self.update(|p, _, _| {
            p.current()
                .unwrap()
                .draft
                .tiles
                .iter()
                .map(tiles::Tile::picture)
                .collect()
        })
    }

    fn store_picture(&mut self, n: u8) {
        let id = self.keep(n);
        self.reply(id, Ok(Reply::Picture(photo(n))));
    }

    /// What the daemon has, as far as the window knows.
    fn stored(&mut self) -> Prompt {
        self.update(|p, _, _| {
            let draft = &p.current().unwrap().draft;
            assert!(!draft.dirty && !draft.pending());
            draft.prompt()
        })
    }

    pub(super) fn news(&mut self, prompt: Prompt) {
        self.push(ServerMsg::Draft {
            place: HERE,
            prompt: prompt.into(),
        });
    }

    fn held(&mut self) -> bool {
        self.update(|p, _, _| p.current().unwrap().draft.hold.is_some())
    }

    fn picture_send(&self, was: Prompt, prompt: Prompt) -> (u64, RequestId) {
        let (id, call) = self.next();
        let Call::Send { request, .. } = call else {
            panic!("{call:?}")
        };
        assert_eq!(
            call,
            Call::Send {
                by: None,
                thread: ONE,
                account: AccountId(1),
                was,
                prompt,
                request
            }
        );
        (id, request)
    }
}

#[gpui::test]
fn paste_preserves_the_words_and_undo_and_both_keys_work_elsewhere(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b shift-left");
    ui.paste_picture(1, "shift-insert");
    assert!(ui.focused());
    assert_eq!(ui.text(), "ab [Image #1] ");
    assert_eq!(
        ui.cx.debug_bounds("tile-0").unwrap().size,
        gpui::size(px(128.), px(64.))
    );
    ui.keys("x");
    assert_eq!(ui.text(), "ab [Image #1] x");
    ui.store_picture(1);
    let id = ui.save(HERE, Prompt::default(), prompt("ab [Image #1] x", &[1]));
    ui.reply(id, Ok(Reply::Done));
    ui.keys("left");
    ui.news(prompt("ab [Image #1] x", &[1, 2]));
    assert!(matches!(ui.next().1, Call::Picture { small: true, .. }));
    ui.keys("w");
    assert_eq!(ui.text(), "ab [Image #1] wx");
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
    for key in ["ctrl-v", "shift-insert"] {
        ui.click("transcript");
        ui.paste_picture(1, key);
        assert!(ui.focused());
        assert_eq!(ui.tiles(), vec![Some(photo(1)), Some(photo(2))]);
    }
    // It is the same picture both times, and the daemon has it.
    assert_eq!(ui.text(), "[Image #1] [Image #1] ");
    ui.keep_all(&[]);
}

#[gpui::test]
fn the_menu_and_empty_clipboard_follow_the_same_path(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-v");
    assert_eq!(ui.fault().as_deref(), Some("There is nothing to paste."));
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("abc".into()));
    ui.keys("shift-insert d");
    assert_eq!(ui.text(), "abcd");
    ui.cx
        .write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::Png,
            png(1),
        )));
    ui.cx.dispatch_action(gpui_component::input::Paste);
    ui.cx.run_until_parked();
    ui.keep(1);
    assert_eq!(ui.text(), "abcd [Image #1] ");
}

#[gpui::test(iterations = 10)]
fn files_are_read_at_once_and_stay_in_order_and_a_bad_one_is_named(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    disconnect(&mut ui);
    let dir = tempfile::tempdir().unwrap();
    for (n, name) in [(1, "one.jpg"), (2, "two.png"), (3, "three.webp")] {
        std::fs::write(dir.path().join(name), png(n)).unwrap();
    }
    let names = ["one.jpg", "gone.png", "two.png", "three.webp"];
    ui.attach(names.map(|name| Source::File(dir.path().join(name))));
    assert_eq!(ui.tiles(), shown([1, 2, 3]));
    assert_eq!(
        ui.fault().as_deref(),
        Some("gone.png: The picture could not be read. Copy it again.")
    );
    // The daemon gets what they were at the paste, however long that takes.
    dir.close().unwrap();
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    ui.keep_all(&[2, 3, 1]);
    let tags = "[Image #1] [Image #2] [Image #3] ";
    assert_eq!(ui.stored(), prompt(tags, &[1, 2, 3]));
}

#[gpui::test]
fn two_quick_pastes_send_once_in_paste_order_even_if_the_first_finishes_last(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::open(cx, running(Default::default()));
    ui.paste_picture(1, "ctrl-v");
    let one = ui.keep(1);
    ui.paste_picture(2, "ctrl-v");
    let two = ui.keep(2);
    ui.keys("enter enter x ctrl-v");
    assert!(ui.held());
    let tags = "[Image #1] [Image #2] ";
    assert_eq!(ui.text(), tags);
    let save = ui.save(HERE, Prompt::default(), tags.into());
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.calls.is_empty());
    ui.reply(two, Ok(Reply::Picture(photo(2))));
    let save = ui.save(HERE, tags.into(), prompt(tags, &[2]));
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    ui.reply(one, Ok(Reply::Picture(photo(1))));
    let both = prompt(tags, &[1, 2]);
    let save = ui.save(HERE, prompt(tags, &[2]), both.clone());
    let (id, _) = ui.picture_send(both.clone(), both);
    ui.reply(save, Ok(Reply::Done));
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.tiles().is_empty());
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn the_hold_belongs_to_the_thread_even_after_switching(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let keep = ui.keep(1);
    ui.keys("x enter");
    let saved = ui.save(HERE, Prompt::default(), "[Image #1] x".into());
    ui.show(NEW);
    ui.draft("other");
    ui.reply(saved, Ok(Reply::Done));
    ui.reply(keep, Ok(Reply::Picture(photo(1))));
    let p = prompt("[Image #1] x", &[1]);
    ui.save(HERE, "[Image #1] x".into(), p.clone());
    let (sent, _) = ui.picture_send(p.clone(), p);
    ui.reply(sent, Ok(Reply::Done));
    assert_eq!(ui.text(), "other");
    assert!(ui.tiles().is_empty());
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn a_new_thread_can_start_with_only_a_picture_in_the_background(cx: &mut TestAppContext) {
    let mut s = shell();
    s.projects[0].config = Some(config(1));
    let mut ui = Ui::new(cx, s);
    ui.show(NEW);
    ui.draft("");
    ui.paste_picture(1, "ctrl-v");
    let keep = ui.keep(1);
    ui.keys("enter enter");
    let saved = ui.save(NEW.place(), Prompt::default(), "[Image #1] ".into());
    ui.reply(saved, Ok(Reply::Done));
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("other");
    ui.reply(keep, Ok(Reply::Picture(photo(1))));
    let p = prompt("[Image #1] ", &[1]);
    ui.save(NEW.place(), "[Image #1] ".into(), p.clone());
    let (id, call) = ui.next();
    let Call::Start { request, .. } = call else {
        panic!()
    };
    assert_eq!(
        call,
        Call::Start {
            request,
            config: config(1),
            project: PROJECT,
            was: p.clone(),
            prompt: p,
            worktree: false,
            approach: None,
        }
    );
    ui.reply(id, Ok(Reply::Thread(TWO)));
    assert!(ui.tiles().is_empty());
    assert_eq!(ui.text(), "other");
}

#[gpui::test]
fn a_failed_picture_of_a_cleared_prompt_leaves_the_next_send_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let old = ui.keep(1);
    ui.keys("a escape escape");
    ui.paste_picture(2, "ctrl-v");
    let new = ui.keep(2);
    ui.keys("b enter");
    let text = "[Image #1] b";
    let save = ui.save(HERE, Prompt::default(), text.into());
    ui.reply(save, Ok(Reply::Done));
    let revision = ui.update(|p, _, _| p.current().unwrap().draft.revision);
    ui.error(old, ErrorCode::Denied);
    ui.kept(HERE, "a");
    assert!(ui.held());
    assert_eq!(
        ui.update(|p, _, _| p.current().unwrap().draft.revision),
        revision
    );
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    ui.reply(new, Ok(Reply::Picture(photo(2))));
    let sent = prompt(text, &[2]);
    ui.save(HERE, text.into(), sent.clone());
    ui.picture_send(sent.clone(), sent);
}

#[gpui::test]
fn a_failed_picture_or_escape_cancels_the_hold_and_preserves_words(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Default::default()));
    ui.paste_picture(1, "ctrl-v");
    let id = ui.keep(1);
    ui.keys("x enter");
    let saved = ui.save(HERE, Prompt::default(), "[Image #1] x".into());
    ui.error(id, ErrorCode::Denied);
    assert!(!ui.held());
    assert_eq!(ui.text(), "x");
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    ui.reply(saved, Ok(Reply::Done));
    let saved = ui.save(HERE, "[Image #1] x".into(), "x".into());
    ui.reply(saved, Ok(Reply::Done));
    ui.paste_picture(2, "ctrl-v");
    let keep = ui.keep(2);
    ui.keys("enter escape");
    assert!(!ui.held());
    let saved = ui.save(HERE, "x".into(), "x [Image #1] ".into());
    ui.reply(saved, Ok(Reply::Done));
    ui.reply(keep, Ok(Reply::Picture(photo(2))));
    ui.save(HERE, "x [Image #1] ".into(), prompt("x [Image #1] ", &[2]));
    ui.keys("ctrl-a backspace escape");
    assert_eq!(ui.text(), "");
    assert!(ui.calls.is_empty());
    ui.paste_picture(3, "ctrl-v");
    ui.keep(3);
    ui.keys("enter ctrl-.");
    assert!(!ui.held());
    assert_eq!(
        ui.next().1,
        Call::Stop {
            thread: ONE,
            force: false
        }
    );
}

#[gpui::test]
fn offline_and_interrupted_uploads_wait_for_the_next_connection(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    disconnect(&mut ui);
    ui.paste_picture(1, "ctrl-v");
    ui.keys("enter");
    assert_eq!(ui.tiles(), vec![Some(photo(1))]);
    let tag = "[Image #1] ";
    for i in 0..3 {
        reconnect(&mut ui);
        ui.opened(Default::default());
        ui.draft(if i == 0 { "" } else { tag });
        let id = ui.keep(1);
        if i == 0 {
            let save = ui.save(HERE, Prompt::default(), tag.into());
            ui.reply(save, Ok(Reply::Done));
        }
        match i {
            0 => ui.error(id, ErrorCode::Stopping),
            1 => {}
            _ => {
                ui.reply(id, Ok(Reply::Picture(photo(1))));
                break;
            }
        }
        assert!(ui.calls.is_empty());
        disconnect(&mut ui);
    }
    let p = prompt(tag, &[1]);
    ui.save(HERE, tag.into(), p.clone());
    ui.picture_send(p.clone(), p);
}

#[gpui::test]
fn a_saved_picture_settles_a_lost_send_and_refusals_keep_its_request(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    ui.store_picture(1);
    let p = prompt("[Image #1] ", &[1]);
    let save = ui.save(HERE, Prompt::default(), p.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (a, first) = ui.picture_send(p.clone(), p.clone());
    ui.error(a, ErrorCode::Denied);
    ui.keys("enter");
    let (b, again) = ui.picture_send(p.clone(), p.clone());
    assert_eq!(first, again);
    ui.error(b, ErrorCode::Denied);
    ui.paste_picture(2, "ctrl-v");
    ui.store_picture(2);
    let both = prompt("[Image #1] [Image #2] ", &[1, 2]);
    let save = ui.save(HERE, p, both.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (_, next) = ui.picture_send(both.clone(), both);
    assert_ne!(first, next);
    disconnect(&mut ui);
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    assert!(ui.tiles().is_empty());
    assert!(ui.fault().is_none());
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn questions_take_only_the_words(cx: &mut TestAppContext) {
    let ask = OpenAsk {
        id: AskId(3),
        ask: Ask::Questions(vec![Question {
            header: "Why".into(),
            text: "Why?".into(),
            multi: false,
            choices_only: false,
            choices: vec![],
        }]),
    };
    let mut ui = Ui::open(
        cx,
        running(Live {
            asks: vec![ask],
            ..Default::default()
        }),
    );
    ui.paste_picture(1, "ctrl-v");
    ui.keys("x enter");
    assert_eq!(ui.fault().as_deref(), Some(message::ANSWER));
    ui.paste_picture(2, "shift-insert");
    assert_eq!(ui.fault().as_deref(), Some(message::ANSWER));
    assert!(ui.update(|p, w, cx| p.answer.focus_handle(cx).is_focused(w)));
    ui.store_picture(1);
    ui.store_picture(2);
    ui.save(HERE, Prompt::default(), prompt("", &[1]));
    ui.keys("enter");
    assert_eq!(
        ui.next().1,
        Call::Answer {
            thread: ONE,
            ask: AskId(3),
            answer: Answer::Choices(vec![vec!["x".into()]])
        }
    );
    assert_eq!(ui.tiles(), vec![Some(photo(1)), Some(photo(2))]);
}

#[gpui::test]
fn an_answer_leaves_the_tabs_in_the_composer(cx: &mut TestAppContext) {
    let ask = OpenAsk {
        id: AskId(3),
        ask: Ask::Questions(vec![Question {
            header: "Why".into(),
            text: "Why?".into(),
            multi: false,
            choices_only: false,
            choices: vec![],
        }]),
    };
    let mut ui = Ui::open(
        cx,
        running(Live {
            asks: vec![ask],
            ..Default::default()
        }),
    );
    ui.news(prompt(
        "[Tab #2 News] yes [Image #1] [Tab #1 Post] now",
        &[1],
    ));
    ui.keys("enter");
    assert_eq!(
        ui.update(|p, _, cx| p.answer.read(cx).value().to_string()),
        "yes now"
    );
    assert_eq!(ui.text(), "[Tab #2 News] [Tab #1 Post]");
    assert_eq!(ui.tiles(), vec![Some(photo(1))]);
    assert_eq!(
        ui.fault().as_deref(),
        Some("An answer can't hold pictures or tabs. They stay here for your next message.")
    );
}

#[gpui::test]
fn the_picture_row_has_one_tab_stop_and_preserves_the_caret(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news(prompt("ab", &[1, 2, 3]));
    for _ in 0..3 {
        assert!(matches!(ui.next().1, Call::Picture { small: true, .. }));
    }
    ui.keys("left up");
    assert!(!ui.focused());
    assert_eq!(ui.update(|p, _, _| p.chosen()), Some(2));
    ui.keys("left delete");
    let id = ui.save(HERE, prompt("ab", &[1, 2, 3]), prompt("ab", &[1, 3]));
    ui.reply(id, Ok(Reply::Done));
    ui.keys("right x");
    assert_eq!(ui.text(), "axb");
    ui.keys("shift-tab");
    assert!(ui.update(|p, w, _| p.tile_focus.is_focused(w)));
    ui.keys("down home backspace");
    assert!(!ui.focused());
    ui.keys("escape");
    assert!(ui.focused());
    ui.keys("up q");
    assert_eq!(ui.text(), "qaxb");
    ui.keys("home shift-right backspace");
    assert_eq!(ui.text(), "axb");
    ui.keys("backspace backspace backspace");
    assert!(ui.focused());
    assert!(ui.tiles().is_empty());
}

#[gpui::test]
fn limits_apply_only_on_send_and_the_strip_scrolls(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let mut p = prompt("", &(0..23).collect::<Vec<_>>());
    ui.news(p.clone());
    assert!(ui.fault().is_none());
    assert!(ui.cx.debug_bounds("tiles").unwrap().size.height <= px(172.));
    assert!(ui.update(|p, _, _| p.tile_scroll.max_offset().y > px(0.)));
    ui.keys("enter");
    assert_eq!(
        ui.fault().as_deref(),
        Some("A message can hold 20 pictures. This one has 23.")
    );
    ui.keys("x");
    assert!(ui.fault().is_none());
    p.pictures.truncate(6);
    for picture in &mut p.pictures {
        picture.bytes = 17_000_000;
    }
    ui.news(p);
    ui.keys("enter");
    assert_eq!(
        ui.fault().as_deref(),
        Some("A message can hold 100 MB of pictures. This one has 102 MB.")
    );
    while !ui.calls.is_empty() {
        assert!(matches!(ui.next().1, Call::Picture { small: true, .. }));
    }
}

#[gpui::test]
fn closing_waits_for_the_picture_and_its_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let id = ui.keep(1);
    assert!(!ui.cx.simulate_close());
    let save = ui.save(HERE, Prompt::default(), "[Image #1] ".into());
    ui.reply(save, Ok(Reply::Done));
    ui.tick(999);
    ui.reply(id, Ok(Reply::Picture(photo(1))));
    let save = ui.save(HERE, "[Image #1] ".into(), prompt("[Image #1] ", &[1]));
    assert_eq!(ui.cx.windows().len(), 1);
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn the_daemon_first_then_local_pictures_without_repeating_text(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    ui.paste_picture(1, "ctrl-v");
    ui.store_picture(1);
    let save = ui.save(HERE, Prompt::default(), prompt("a [Image #1] ", &[1]));
    ui.keys("b");
    ui.news(prompt("a", &[2]));
    ui.reply(save, Ok(Reply::Draft(prompt("a", &[2]).into())));
    assert_eq!(ui.tiles(), vec![Some(photo(2)), Some(photo(1))]);
    // What this window calls the first picture is the second one now.
    assert_eq!(ui.text(), "a\n\na [Image #2] b");
}

#[gpui::test]
fn stop_returns_even_a_picture_only_prompt_in_message_order(cx: &mut TestAppContext) {
    let pending = |n: u8, state| Pending {
        request: RequestId::from_u128(n.into()),
        state,
        prompt: prompt(if n == 1 { "" } else { "second" }, &[n]),
    };
    let live = |state| Live {
        pending: vec![pending(1, state), pending(2, state)],
        ..Default::default()
    };
    let mut ui = Ui::open(cx, running(live(PendingState::Waiting)));
    ui.news(prompt("third", &[3]));
    for _ in 0..3 {
        assert!(matches!(ui.next().1, Call::Picture { .. }));
    }
    ui.keys("ctrl-.");
    let (stop, _) = ui.next();
    ui.reply(stop, Ok(Reply::Done));
    ui.live(live(PendingState::NotSent));
    for n in 1..=2 {
        let (id, call) = ui.next();
        assert_eq!(
            call,
            Call::TakeBack {
                thread: ONE,
                request: RequestId::from_u128(n)
            }
        );
        ui.reply(id, Ok(Reply::Done));
    }
    ui.save(
        HERE,
        prompt("third", &[3]),
        prompt("second\n\nthird", &[1, 2, 3]),
    );
    assert_eq!(ui.text(), "second\n\nthird");
}

#[gpui::test]
fn a_late_reply_after_removal_or_another_windows_save_cannot_add_a_second_tile(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let id = ui.keep(1);
    ui.news(prompt("", &[1]));
    assert_eq!(ui.tiles(), [Some(photo(1))]);
    ui.reply(id, Ok(Reply::Picture(photo(1))));
    assert!(ui.calls.is_empty());
    ui.paste_picture(2, "ctrl-v");
    let second = ui.keep(2);
    ui.keys("up");
    ui.click("remove-1");
    ui.reply(second, Ok(Reply::Picture(photo(2))));
    assert_eq!(ui.tiles(), [Some(photo(1))]);
    assert!(ui.update(|p, w, _| p.tile_focus.is_focused(w)));
}

#[gpui::test]
fn another_window_finishes_uploading_the_first_picture_then_sends(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let text = "[Image #1] compare [Image #2]";
    ui.news(prompt(text, &[2]));
    ui.news(prompt(text, &[1, 2]));
    assert_eq!(ui.text(), text);
    ui.news(Prompt::default());
    assert!(ui.text().is_empty());
    assert!(ui.tiles().is_empty());
}

#[gpui::test]
fn another_window_finishes_the_first_picture_after_an_edit_was_undone(cx: &mut TestAppContext) {
    for lost in [true, false] {
        let mut ui = Ui::open(cx, Default::default());
        let text = "[Image #1] compare [Image #2]";
        ui.news(prompt(text, &[2]));
        assert!(matches!(ui.next().1, Call::Picture { .. }));
        ui.keys("x");
        ui.tick(500);
        ui.save(HERE, prompt(text, &[2]), prompt(&format!("{text}x"), &[2]));
        if lost {
            disconnect(&mut ui);
        }
        ui.keys("backspace");
        assert_eq!(ui.text(), text);
        let both = prompt(text, &[1, 2]);
        if lost {
            reconnect(&mut ui);
            ui.opened(Default::default());
            assert!(matches!(ui.next().1, Call::Picture { .. }));
            let (id, call) = ui.next();
            assert_eq!(call, Call::Draft { place: HERE });
            ui.reply(id, Ok(Reply::Draft(both.into())));
        } else {
            ui.news(both);
        }
        assert_eq!(ui.text(), text);
        assert_eq!(ui.tiles(), shown([1, 2]));
    }
}

#[gpui::test]
fn a_picture_only_draft_survives_leaving_and_a_fresh_load(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let p = prompt("[Image #1] ", &[1]);
    ui.paste_picture(1, "ctrl-v");
    ui.store_picture(1);
    let save = ui.save(HERE, Prompt::default(), p.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.show(NEW);
    ui.draft("");
    assert!(ui.tiles().is_empty());
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    let (id, call) = ui.next();
    assert_eq!(call, Call::Draft { place: HERE });
    ui.reply(id, Ok(Reply::Draft(p.clone().into())));
    assert_eq!(ui.tiles(), [Some(photo(1))]);
    assert!(ui.calls.is_empty());
    ui.keys("space space enter");
    ui.picture_send(p, prompt("[Image #1]   ", &[1]));
}

#[gpui::test]
fn a_draft_with_pictures_continues_on_the_chosen_account_without_extra_text(
    cx: &mut TestAppContext,
) {
    let mut t = running(Default::default());
    t.page.turns[0].end = Some(bc_proto::End {
        at: now(),
        outcome: bc_proto::Outcome::Failed(bc_proto::Failure::SignedOut {
            command: "login".into(),
        }),
    });
    let mut ui = Ui::open(cx, t);
    ui.news(prompt("", &[1]));
    assert!(matches!(ui.next().1, Call::Picture { .. }));
    ui.keys("ctrl-shift-a down enter");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Configure {
            thread: ONE,
            config: config(2)
        }
    );
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");
    ui.keys("enter");
    let (_, call) = ui.next();
    let Call::Send {
        account,
        prompt: sent,
        was,
        ..
    } = call
    else {
        panic!("{call:?}")
    };
    assert_eq!(
        (account, sent, was),
        (AccountId(2), prompt("", &[1]), prompt("", &[1]))
    );
}

#[gpui::test]
fn a_pending_picture_can_be_taken_back_by_enter_and_sent_with_a_new_id(cx: &mut TestAppContext) {
    let request = RequestId::from_u128(5);
    let p = prompt("", &[1]);
    let mut ui = Ui::open(
        cx,
        running(Live {
            pending: vec![Pending {
                request,
                prompt: p.clone(),
                state: PendingState::Waiting,
            }],
            ..Default::default()
        }),
    );
    assert!(matches!(ui.next().1, Call::Picture { small: true, .. }));
    ui.click("transcript");
    ui.keys("enter");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request
        }
    );
    ui.live(Live::default());
    ui.reply(id, Ok(Reply::Done));
    let save = ui.save(HERE, Prompt::default(), p.clone());
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.focused());
    ui.keys("enter");
    let (_, new) = ui.picture_send(p.clone(), p);
    assert_ne!(new, request);
}

#[gpui::test]
fn messages_returned_while_sending_are_in_front_after_a_refusal(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let p = prompt("new", &[2, 3]);
    ui.news(p.clone());
    for _ in 0..2 {
        assert!(matches!(ui.next().1, Call::Picture { .. }));
    }
    ui.keys("enter");
    let (id, request) = ui.picture_send(p.clone(), p.clone());
    ui.update(|pane, window, cx| pane.return_prompt(HERE, &prompt("old", &[1, 2]), window, cx));
    ui.error(id, ErrorCode::Denied);
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    let both = prompt("old\n\nnew", &[1, 2, 3]);
    let save = ui.save(HERE, p, both.clone());
    assert!(matches!(ui.next().1, Call::Picture { .. }));
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (_, new) = ui.picture_send(both.clone(), both);
    assert_ne!(new, request);
}

#[gpui::test]
fn a_second_close_can_drop_an_offline_picture(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    disconnect(&mut ui);
    ui.paste_picture(1, "ctrl-v");
    assert!(!ui.cx.simulate_close());
    ui.tick(999);
    assert!(ui.update(|p, _, cx| p.refusal(cx)).is_none());
    ui.tick(1);
    assert!(
        ui.update(|p, _, cx| p.refusal(cx))
            .unwrap()
            .contains("no connection")
    );
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn removing_one_of_three_changes_the_request_and_the_prompt(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let all = prompt("ok", &[1, 2, 3]);
    ui.news(all.clone());
    for _ in 0..3 {
        assert!(matches!(ui.next().1, Call::Picture { .. }));
    }
    ui.keys("enter");
    let (id, first) = ui.picture_send(all.clone(), all.clone());
    ui.error(id, ErrorCode::Denied);
    let center = ui.cx.debug_bounds("tile-1").unwrap().center();
    ui.cx.simulate_mouse_move(center, None, Modifiers::none());
    ui.cx.run_until_parked();
    ui.click("remove-1");
    let pair = prompt("ok", &[1, 3]);
    let save = ui.save(HERE, all, pair.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (_, next) = ui.picture_send(pair.clone(), pair);
    assert_ne!(first, next);
}

#[gpui::test]
fn up_stays_in_the_field_on_a_wrapped_line(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news(prompt(&"word ".repeat(60), &[1]));
    ui.keys("up");
    assert!(ui.focused());
    ui.keys("ctrl-home right up");
    assert!(!ui.focused());
    ui.keys("down");
    assert_eq!(ui.update(|p, _, cx| p.field.read(cx).cursor()), 1);
}

#[gpui::test]
fn closing_shows_the_reason_when_the_last_picture_is_refused(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let id = ui.keep(1);
    let told = ui.refusals();
    assert!(!ui.cx.simulate_close());
    ui.error(id, ErrorCode::Denied);
    assert_eq!(told.get(), 1);
    assert!(ui.tiles().is_empty());
    assert_eq!(
        ui.update(|p, _, cx| p.refusal(cx)).as_deref(),
        Some("Try later. Close the window again to drop it.")
    );
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn a_picture_that_fails_after_a_refused_close_only_changes_the_reason(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let id = ui.keep(1);
    let told = ui.refusals();
    assert!(!ui.cx.simulate_close());
    ui.tick(1000);
    assert_eq!(told.get(), 1);
    ui.error(id, ErrorCode::Denied);
    assert_eq!(told.get(), 1);
    assert_eq!(
        ui.update(|p, _, cx| p.refusal(cx)).as_deref(),
        Some("Try later. Close the window again to drop it.")
    );
}

#[gpui::test(iterations = 20)]
fn a_picture_twice_stands_where_it_was_pasted_first(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    ui.keep_all(&[1]);
    // They are ready in any order.
    ui.attach([2, 1, 3, 2, 3].map(|n| Source::Bytes(png(n))));
    assert_eq!(ui.tiles(), shown([1, 2, 3]));
    ui.keep_all(&[3, 2]);
    let tags = [1, 2, 1, 3, 2, 3]
        .map(|n| format!("[Image #{n}] "))
        .concat();
    assert_eq!(ui.stored(), prompt(&tags, &[1, 2, 3]));
}

#[gpui::test]
fn a_save_conflict_about_pictures_does_not_repeat_the_text_in_flight(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    ui.paste_picture(1, "ctrl-v");
    ui.store_picture(1);
    let save = ui.save(HERE, Prompt::default(), prompt("a [Image #1] ", &[1]));
    ui.keys("b");
    ui.reply(save, Ok(Reply::Draft(prompt("a [Image #1] ", &[2]).into())));
    assert_eq!(ui.tiles(), [Some(photo(2)), Some(photo(1))]);
    assert_eq!(ui.text(), "a [Image #2] b");
}

#[gpui::test]
fn news_from_another_window_end_the_hold(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news(prompt("mine", &[1]));
    assert!(matches!(ui.next().1, Call::Picture { .. }));
    ui.paste_picture(2, "ctrl-v");
    let keep = ui.keep(2);
    ui.keys("enter");
    assert!(ui.held());
    let save = ui.save(HERE, prompt("mine", &[1]), prompt("mine [Image #2] ", &[1]));
    // Nothing that the person would send differently.
    ui.news(prompt("mine", &[1]));
    assert!(ui.held());
    ui.reply(save, Ok(Reply::Draft(Prompt::from("theirs").into())));
    assert!(!ui.held());
    assert_eq!(ui.fault().as_deref(), Some(message::CHANGED));
    ui.reply(keep, Ok(Reply::Picture(photo(2))));
    let text = "theirs\n\nmine [Image #1] ";
    let save = ui.save(HERE, "theirs".into(), text.into());
    ui.reply(save, Ok(Reply::Done));
    let now = prompt(text, &[2]);
    let save = ui.save(HERE, text.into(), now.clone());
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.calls.is_empty());
    ui.keys("enter");
    ui.picture_send(now.clone(), now);
}

#[gpui::test]
fn a_message_that_comes_back_ends_the_hold(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("n e w");
    ui.paste_picture(2, "ctrl-v");
    let keep = ui.keep(2);
    ui.keys("enter");
    let save = ui.save(HERE, Prompt::default(), "new [Image #1] ".into());
    ui.reply(save, Ok(Reply::Done));
    ui.update(|p, w, cx| p.return_prompt(HERE, &prompt("old", &[1]), w, cx));
    assert!(!ui.held());
    // The one that came back stands in front, and the other one is the second now.
    let text = "old\n\nnew [Image #2] ";
    let both = prompt(text, &[1]);
    let save = ui.save(HERE, "new [Image #1] ".into(), both.clone());
    ui.reply(save, Ok(Reply::Done));
    assert!(matches!(ui.next().1, Call::Picture { .. }));
    ui.reply(keep, Ok(Reply::Picture(photo(2))));
    ui.save(HERE, both, prompt(text, &[1, 2]));
    assert!(ui.calls.is_empty());
    assert_eq!(ui.fault().as_deref(), Some(message::CHANGED));
}

#[gpui::test]
fn a_new_account_does_not_send_the_words_without_their_picture(cx: &mut TestAppContext) {
    for failed in [true, false] {
        let mut s = shell();
        s.threads[0].config = config(3);
        s.accounts[1].present = false;
        let mut ui = Ui::new(cx, s);
        ui.show(Showing::Thread(ONE));
        ui.opened(Default::default());
        ui.draft("words");
        ui.paste_picture(1, "ctrl-v");
        let keep = ui.keep(1);
        ui.keys("enter");
        let (configure, call) = ui.next();
        assert!(matches!(call, Call::Configure { .. }), "{call:?}");
        if failed {
            ui.error(keep, ErrorCode::Denied);
            let save = ui.save(HERE, "words".into(), "words ".into());
            ui.reply(save, Ok(Reply::Done));
        } else {
            ui.reply(keep, Ok(Reply::Picture(photo(1))));
            let save = ui.save(HERE, "words".into(), prompt("words [Image #1] ", &[1]));
            ui.reply(save, Ok(Reply::Done));
        }
        let Call::Configure { config, .. } = call else {
            panic!();
        };
        let row = Thread {
            config,
            ..thread(ONE)
        };
        ui.push(ServerMsg::Thread(row));
        ui.reply(configure, Ok(Reply::Done));
        if failed {
            assert!(ui.calls.is_empty());
            assert_eq!(ui.fault().as_deref(), Some("Try later."));
        } else {
            let (_, call) = ui.next();
            assert!(
                matches!(call, Call::Send { prompt: sent, .. } if sent == prompt("words [Image #1] ", &[1]))
            );
        }
    }
}

#[gpui::test]
fn an_incoming_picture_moves_a_pending_upload_even_when_the_tags_match(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let upload = ui.keep(1);
    let tag = "[Image #1] ";
    ui.tick(600);
    let save = ui.save(HERE, Prompt::default(), tag.into());
    ui.reply(save, Ok(Reply::Done));
    ui.news(prompt(tag, &[2]));
    assert_eq!(ui.tiles(), shown([2, 1]));
    assert_eq!(ui.text(), "[Image #2] ");
    ui.reply(upload, Ok(Reply::Picture(photo(1))));
    assert_eq!(ui.text(), "[Image #2] ");
}

#[gpui::test]
fn what_another_window_sent_or_removed_does_not_come_back(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let news = |ui: &mut Ui, p: Prompt| {
        ui.news(p);
        while !ui.calls.is_empty() {
            assert!(matches!(ui.next().1, Call::Picture { .. }));
        }
    };
    news(&mut ui, prompt("", &[1, 2, 3]));
    ui.paste_picture(4, "ctrl-v");
    ui.store_picture(4);
    ui.save(
        HERE,
        prompt("", &[1, 2, 3]),
        prompt("[Image #4] ", &[1, 2, 3, 4]),
    );
    // The other one removes a picture and adds one before it hears of this one.
    news(&mut ui, prompt("", &[1, 3, 5]));
    assert_eq!(ui.tiles(), shown([1, 3, 5, 4]));
    // This one removes a picture, and the other one sends the draft that it knows.
    ui.keys("up left left left delete escape");
    assert_eq!(ui.tiles(), shown([3, 5, 4]));
    assert_eq!(ui.text(), "[Image #3] ");
    news(&mut ui, Prompt::default());
    assert_eq!(ui.tiles(), shown([4]));
    assert_eq!(ui.text(), "[Image #1] ");
}

#[gpui::test]
fn a_picture_removed_without_a_connection_stays_away(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    ui.store_picture(1);
    // It arrives, and nobody hears of it.
    ui.save(HERE, Prompt::default(), prompt("[Image #1] ", &[1]));
    disconnect(&mut ui);
    ui.keys("up delete");
    assert!(ui.tiles().is_empty());
    reconnect(&mut ui);
    ui.opened(Default::default());
    let (id, _) = ui.next();
    ui.reply(
        id,
        Ok(Reply::Draft(prompt("words of another window", &[1]).into())),
    );
    assert!(ui.tiles().is_empty());
    assert_eq!(ui.text(), "words of another window");
    ui.save(
        HERE,
        prompt("words of another window", &[1]),
        "words of another window".into(),
    );
}

#[gpui::test]
fn a_click_removes_the_picture_under_it(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.attach([1, 2, 3].map(|n| Source::Bytes(png(n))));
    let mut calls: Vec<_> = (0..3).map(|_| ui.next()).collect();
    let first = BASE64_STANDARD.encode(png(1));
    let at = calls
        .iter()
        .position(|(_, call)| matches!(call, Call::KeepPicture { data, .. } if *data == first));
    let (first, _) = calls.remove(at.unwrap());
    ui.keys("up");
    let button = ui.cx.debug_bounds("remove-1").unwrap().center();
    ui.cx.simulate_mouse_move(button, None, Modifiers::none());
    ui.cx
        .simulate_mouse_down(button, gpui::MouseButton::Left, Modifiers::none());
    // The one before it goes away while the button is down, and another one moves under the pointer.
    ui.error(first, ErrorCode::Denied);
    ui.cx
        .simulate_mouse_up(button, gpui::MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    assert_eq!(ui.tiles(), shown([2, 3]));
    ui.keys("up");
    ui.click("remove-1");
    assert_eq!(ui.tiles(), shown([2]));
}

#[gpui::test]
fn a_full_draft_can_be_sent_after_pasting_one_of_its_pictures_again(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let full = |text: &str| prompt(text, &(1..=20).collect::<Vec<_>>());
    ui.news(full(""));
    while !ui.calls.is_empty() {
        assert!(matches!(ui.next().1, Call::Picture { .. }));
    }
    let turn = ui.update(|p, _, _| p.decoding.clone().try_lock_arc().unwrap());
    ui.attach([Source::Bytes(png(7))]);
    assert_eq!(ui.tiles().last(), Some(&None));
    ui.keys("enter");
    assert!(ui.held() && ui.fault().is_none());
    let save = ui.save(HERE, full(""), full("[Image #21] "));
    ui.reply(save, Ok(Reply::Done));
    drop(turn);
    ui.cx.run_until_parked();
    let save = ui.save(HERE, full("[Image #21] "), full("[Image #7] "));
    let (id, _) = ui.picture_send(full("[Image #7] "), full("[Image #7] "));
    ui.reply(save, Ok(Reply::Done));
    ui.error(id, ErrorCode::Denied);
    // A new one is one too many, and that is known only when it was read.
    let turn = ui.update(|p, _, _| p.decoding.clone().try_lock_arc().unwrap());
    ui.attach([Source::Bytes(png(21))]);
    ui.keys("enter");
    drop(turn);
    ui.cx.run_until_parked();
    let text = "[Image #7] [Image #21] ";
    let save = ui.save(HERE, full("[Image #7] "), full(text));
    ui.reply(save, Ok(Reply::Done));
    ui.store_picture(21);
    ui.save(
        HERE,
        full(text),
        prompt(text, &(1..=21).collect::<Vec<_>>()),
    );
    assert!(ui.calls.is_empty());
    assert_eq!(
        ui.fault().as_deref(),
        Some("A message can hold 20 pictures. This one has 21.")
    );
}

#[gpui::test]
fn tab_goes_to_a_picture_in_sight(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.attach([(); 23].map(|()| Source::Bytes(vec![])));
    assert!(ui.tiles().is_empty());
    let sources: Vec<_> = (0..23).map(|n| Source::Bytes(png(n))).collect();
    ui.attach::<23>(sources.try_into().ok().unwrap());
    let inside = |ui: &mut Ui, tile: &'static str| {
        let strip = ui.cx.debug_bounds("tiles").unwrap();
        let tile = ui.cx.debug_bounds(tile).unwrap();
        tile.top() >= strip.top() && tile.bottom() <= strip.bottom()
    };
    assert!(inside(&mut ui, "tile-22") && !inside(&mut ui, "tile-0"));
    ui.keys("shift-tab");
    assert_eq!(ui.update(|p, _, _| p.chosen()), Some(22));
    ui.keys("left left escape");
    ui.update(|p, _, _| p.tile_scroll.set_offset(Default::default()));
    ui.keys("shift-tab");
    assert_eq!(ui.update(|p, _, _| p.chosen()), Some(20));
    // The row learns of the keyboard in one frame and moves in the next.
    ui.update(|_, _, cx| cx.notify());
    assert!(inside(&mut ui, "tile-20"));
}

#[gpui::test]
fn the_reason_for_a_missing_picture_outlives_what_is_typed_after_it(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let bad = || Source::Bytes(b"GIF89a".to_vec());
    ui.attach([bad()]);
    let why = "The picture is incomplete or damaged. Copy it again.";
    assert_eq!(ui.fault().as_deref(), Some(why));
    ui.keys("s e e");
    assert_eq!(ui.fault().as_deref(), Some(why));
    // It waits there for a person who looks at another thread meanwhile.
    ui.tick(500);
    let save = ui.save(HERE, Prompt::default(), "see".into());
    ui.reply(save, Ok(Reply::Done));
    ui.show(Showing::Thread(TWO));
    ui.show(Showing::Thread(ONE));
    while ui.calls.try_recv().is_ok() {}
    assert_eq!(ui.fault().as_deref(), Some(why));
    // Another paste is another try.
    ui.paste_picture(1, "ctrl-v");
    assert_eq!(ui.fault(), None);
    ui.store_picture(1);
    let save = ui.save(HERE, "see".into(), prompt("see [Image #1] ", &[1]));
    ui.reply(save, Ok(Reply::Done));
    // Each file has its line.
    ui.attach([bad(), bad()]);
    assert_eq!(ui.fault().unwrap(), format!("{why}\n{why}"));
    ui.keep_all(&[]);
    ui.keys("enter");
    let all = prompt("see [Image #1] ", &[1]);
    let (send, _) = ui.picture_send(all.clone(), all);
    ui.reply(send, Ok(Reply::Done));
    assert_eq!(ui.fault(), None);
}

#[gpui::test]
fn a_key_that_stays_down_does_not_go_on_with_the_pictures_or_the_text(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news(prompt("not wanted", &[1, 2, 3]));
    ui.keys("end");
    ui.hold("backspace", 60);
    assert_eq!(ui.text(), "");
    assert!(ui.focused());
    assert_eq!(ui.tiles(), shown([1, 2, 3]));
    ui.keys("a escape backspace");
    assert_eq!(ui.tiles(), shown([1, 2, 3]));
    ui.keys("backspace");
    ui.hold("backspace", 10);
    assert_eq!(ui.tiles(), shown([1, 2]));
    ui.keys("left right backspace");
    assert_eq!(ui.tiles(), shown([1]));
    ui.keys("escape l o o k home up");
    ui.hold("delete", 10);
    assert!(ui.tiles().is_empty() && ui.focused());
    assert_eq!(ui.text(), "look");
    ui.keys("escape delete");
    assert_eq!(ui.text(), "ook");
}

#[gpui::test]
fn the_chosen_picture_stays_chosen_when_others_come_and_go(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.attach([1, 2, 3].map(|n| Source::Bytes(png(n))));
    let calls: Vec<_> = (0..3).map(|_| ui.next()).collect();
    let first = BASE64_STANDARD.encode(png(1));
    let (first, _) = calls
        .iter()
        .find(|(_, call)| matches!(call, Call::KeepPicture { data, .. } if *data == first))
        .unwrap();
    ui.keys("up left");
    ui.error(*first, ErrorCode::Denied);
    assert_eq!(ui.tiles(), shown([2, 3]));
    ui.keys("delete");
    assert_eq!(ui.tiles(), shown([3]));
    // Of another window
    ui.news(prompt("", &[7, 8]));
    assert_eq!(ui.tiles(), shown([7, 8, 3]));
    ui.keys("delete");
    assert_eq!(ui.tiles(), shown([7, 8]));
}

#[gpui::test]
fn an_open_list_can_be_used_again_after_a_refusal(cx: &mut TestAppContext) {
    let off = |ui: &mut Ui| ui.update(|p, _, _| p.menu.as_ref().unwrap().disabled);
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    let (id, _) = ui.sent("a");
    ui.keys("ctrl-shift-a");
    assert!(off(&mut ui));
    ui.error(id, ErrorCode::Denied);
    assert!(!off(&mut ui));
    let save = ui.save(HERE, Prompt::default(), "a".into());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("escape");
    ui.paste_picture(1, "ctrl-v");
    let keep = ui.keep(1);
    ui.keys("enter ctrl-shift-a");
    assert!(ui.held() && off(&mut ui));
    ui.error(keep, ErrorCode::Denied);
    assert!(!ui.held() && !off(&mut ui));
}

#[gpui::test]
fn a_message_that_was_joined_with_another_makes_no_promise(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("n e w enter");
    ui.sent("new");
    ui.update(|p, w, cx| p.return_prompt(HERE, &prompt("old", &[]), w, cx));
    disconnect(&mut ui);
    assert_eq!(ui.text(), "old\n\nnew");
    assert_eq!(
        ui.fault().as_deref(),
        Some("The connection was lost before the daemon answered.")
    );
}

#[gpui::test]
fn a_click_beside_the_pictures_leaves_the_keyboard_in_the_field(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news(prompt("look", &[1, 2]));
    ui.keys("end");
    let strip = ui.cx.debug_bounds("tiles").unwrap();
    let beside = gpui::point(strip.right() - gpui::px(8.), strip.center().y);
    assert!(ui.cx.debug_bounds("tile-1").unwrap().right() < beside.x);
    ui.cx.simulate_click(beside, Modifiers::none());
    assert!(ui.focused());
    ui.keys("backspace");
    assert_eq!(ui.text(), "loo");
    assert_eq!(ui.tiles(), shown([1, 2]));
}

#[gpui::test]
fn a_double_click_removes_one_picture(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news(prompt("", &[1, 2, 3]));
    let button = ui.cx.debug_bounds("remove-0").unwrap().center();
    ui.cx.simulate_mouse_move(button, None, Modifiers::none());
    for (click_count, left) in [(1, 2), (2, 2), (1, 1)] {
        ui.cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: button,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        ui.cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: button,
            modifiers: Modifiers::none(),
            click_count,
        });
        assert_eq!(ui.tiles().len(), left, "click {click_count}");
    }
    assert_eq!(ui.tiles(), shown([3]));
}

#[gpui::test]
fn a_long_press_pastes_a_picture_once(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let paste = |ui: &mut Ui, bytes: Vec<u8>| {
        let image = Image::from_bytes(ImageFormat::Png, bytes);
        ui.cx.write_to_clipboard(ClipboardItem::new_image(&image));
        let turn = ui.update(|p, _, _| p.decoding.clone().try_lock_arc().unwrap());
        ui.hold("ctrl-v", 5);
        ui.keys("x");
        assert_eq!(ui.tiles().last(), Some(&None));
        let count = ui.tiles().len();
        drop(turn);
        ui.cx.run_until_parked();
        count
    };
    assert_eq!(paste(&mut ui, png(1)), 1);
    ui.store_picture(1);
    let save = ui.save(HERE, Prompt::default(), prompt("[Image #1] x", &[1]));
    ui.reply(save, Ok(Reply::Done));
    assert_eq!(paste(&mut ui, b"GIF89a".to_vec()), 2);
    let why = "The picture is incomplete or damaged. Copy it again.";
    assert_eq!(ui.fault().as_deref(), Some(why));
    // It has been told, and the key is still down.
    ui.hold("ctrl-v", 1);
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("a".into()));
    ui.hold("ctrl-v", 3);
    assert_eq!(ui.text(), "[Image #1] x x aaa");
}

#[gpui::test]
fn a_tag_stands_where_the_picture_was_pasted_and_goes_with_it(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b left");
    ui.paste_picture(1, "ctrl-v");
    assert_eq!(ui.text(), "a [Image #1] b");
    ui.paste_picture(2, "ctrl-v");
    ui.paste_picture(3, "ctrl-v");
    ui.keys("x");
    assert_eq!(ui.text(), "a [Image #1] [Image #2] [Image #3] xb");
    let at = ui.cx.debug_bounds("tile-1").unwrap().center();
    ui.cx.simulate_mouse_move(at, None, Modifiers::none());
    ui.cx.run_until_parked();
    ui.click("remove-1");
    assert_eq!(ui.tiles(), shown([1, 3]));
    assert_eq!(ui.text(), "a [Image #1] [Image #2] xb");
    ui.keys("y");
    assert_eq!(ui.text(), "a [Image #1] [Image #2] xyb");
    // Without its tag a picture stays.
    ui.keys("ctrl-a backspace");
    assert_eq!(ui.text(), "");
    assert_eq!(ui.tiles(), shown([1, 3]));
}

#[gpui::test]
fn a_picture_that_cannot_be_read_costs_no_words(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b c left shift-left");
    ui.attach([Source::Bytes(b"GIF89a".to_vec()), Source::Bytes(png(1))]);
    assert_eq!(ui.tiles(), shown([1]));
    assert_eq!(ui.text(), "ab [Image #1] c");
    ui.keys("d");
    assert_eq!(ui.text(), "ab [Image #1] dc");
}
