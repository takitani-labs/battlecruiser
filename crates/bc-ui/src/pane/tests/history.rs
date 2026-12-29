use super::pictures::{prompt, shown};
use super::*;
use bc_proto::{Prompt, Sent};

const HERE: Place = Place::Thread(ONE);

type Key = Option<(u8, i64)>;

impl Ui<'_> {
    /// The window asks for these.
    pub(super) fn earlier(&mut self, place: Place, after: Key, prompts: Vec<Prompt>, more: Key) {
        let (id, call) = self.next();
        assert_eq!(call, Call::Sent { place, after });
        self.reply(id, Ok(Reply::Sent(Sent { prompts, more })));
    }

    pub(super) fn sent_before(&mut self, texts: &[&str]) {
        let prompts = texts.iter().map(|text| Prompt::from(*text)).collect();
        self.earlier(HERE, None, prompts, None);
    }

    fn caret(&mut self) -> usize {
        self.update(|pane, _, cx| pane.field.read(cx).cursor())
    }

    /// What each key leaves in the field.
    fn after_each(&mut self, keys: &str) -> Vec<String> {
        let press = |key| {
            self.keys(key);
            self.text()
        };
        keys.split(' ').map(press).collect()
    }
}

#[gpui::test]
fn up_after_restoring_a_clear_skips_the_same_unsent_text_across_pages(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x escape escape up");
    ui.kept(HERE, "x");
    assert_eq!(ui.text(), "x");
    let save = ui.saves(HERE, "x");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("up");
    let more = Some((2, 3));
    ui.earlier(HERE, None, vec!["x".into()], more);
    ui.earlier(HERE, more, vec!["x".into(), "older".into()], None);
    assert_eq!(ui.text(), "older");
    assert_eq!(ui.after_each("down"), ["x"]);
}

#[gpui::test]
fn up_goes_back_and_down_returns_to_what_was_being_written(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("n e w up");
    assert_eq!(ui.text(), "new");
    ui.sent_before(&["third", "second", "first"]);
    assert_eq!((ui.text().as_str(), ui.caret()), ("third", 5));
    let save = ui.saves(HERE, "new");
    ui.reply(save, Ok(Reply::Done));
    assert_eq!(ui.after_each("up up up"), ["second", "first", "first"]);
    assert_eq!(ui.after_each("down down"), ["second", "third"]);
    // The daemon still has what was being written.
    ui.tick(1000);
    assert!(ui.calls.is_empty());
    assert_eq!(ui.after_each("down down"), ["new", "new"]);
    assert_eq!(ui.caret(), 3);
    ui.tick(1000);
    assert!(ui.calls.is_empty());

    // Something else was sent since then, perhaps from the phone.
    ui.keys("up");
    ui.sent_before(&["fourth", "third"]);
    assert_eq!(ui.text(), "fourth");
    ui.keys("enter");
    let (send, _) = ui.sent("fourth");
    ui.reply(send, Ok(Reply::Done));
    // What was being written waited for that.
    assert_eq!((ui.text().as_str(), ui.caret()), ("new", 3));
    let save = ui.saves(HERE, "new");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("down up");
    ui.sent_before(&[]);
    assert_eq!(ui.text(), "new");
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn sending_a_recalled_message_leaves_the_draft_even_after_a_lost_reply(cx: &mut TestAppContext) {
    for (showing, lost) in [
        (Showing::Thread(ONE), false),
        (Showing::Thread(ONE), true),
        (NEW, false),
        (NEW, true),
    ] {
        let mut ui = Ui::new(cx, shell());
        ui.show(showing);
        if showing != NEW {
            ui.opened(Default::default());
        }
        ui.draft("own");
        ui.keys("up");
        let place = showing.place();
        ui.earlier(place, None, vec!["old".into()], None);
        ui.keys("enter");
        let (mut id, call) = ui.next();
        let (Call::Send { was, prompt, .. } | Call::Start { was, prompt, .. }) = &call else {
            panic!("{call:?}")
        };
        assert_eq!(prompt.text, "old");
        assert!(was.is_empty(), "{call:?}");
        if lost {
            sending::disconnect(&mut ui);
            sending::reconnect(&mut ui);
            if showing != NEW {
                ui.opened(Default::default());
            }
            ui.draft("own");
            assert_eq!(ui.text(), "old");
            ui.keys("enter");
            let (again, retry) = ui.next();
            assert_eq!(retry, call);
            id = again;
        }
        if showing == NEW {
            ui.reply(id, Ok(Reply::Thread(TWO)));
            ui.opened(Default::default());
            ui.draft("");
            ui.show(NEW);
            ui.draft("own");
        } else {
            ui.reply(id, Ok(Reply::Done));
        }
        assert_eq!(ui.text(), "own");
        let save = ui.save(place, "own".into(), "own".into());
        ui.reply(save, Ok(Reply::Done));
        assert!(ui.calls.is_empty());
        assert!(ui.update(|p, _, _| p.saved()));
    }
}

#[gpui::test]
fn holding_enter_does_not_send_the_draft_behind_a_recall(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news("own".into());
    ui.keys("up");
    ui.sent_before(&["old"]);
    ui.hold("enter", 1);
    let (send, _) = ui.sent("old");
    ui.reply(send, Ok(Reply::Done));
    let save = ui.saves(HERE, "own");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    assert_eq!(ui.text(), "own");
    assert!(!ui.sending());
    assert!(ui.calls.is_empty());
    ui.keys("enter");
    ui.sent("own");
}

#[gpui::test]
fn sending_a_recall_restores_the_thread_draft_once(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news("own".into());
    ui.keys("up");
    ui.sent_before(&["old"]);
    ui.keys("enter");
    let (send, _) = ui.sent("old");
    ui.update(|p, w, cx| p.return_prompt(HERE, &"written".into(), w, cx));
    ui.reply(send, Ok(Reply::Done));
    let text = "own\n\nwritten";
    assert_eq!(ui.text(), text);
    let save = ui.save(HERE, "own".into(), text.into());
    ui.reply(save, Ok(Reply::Done));
    assert_eq!(ui.text(), text);
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn sending_a_recall_restores_the_project_draft_once_with_its_worktree(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    let place = NEW.place();
    ui.show(NEW);
    let own = bc_proto::Draft {
        prompt: "own".into(),
        worktree: Some(true),
    };
    let (load, call) = ui.next();
    assert_eq!(call, Call::Draft { place });
    ui.reply(load, Ok(Reply::Draft(own.clone())));
    ui.keys("up");
    ui.earlier(place, None, vec!["old".into()], None);
    ui.keys("enter");
    let (start, call) = ui.next();
    assert!(
        matches!(call, Call::Start { worktree: true, was, prompt, .. }
        if was.is_empty() && prompt.text == "old")
    );
    ui.update(|p, w, cx| p.return_prompt(place, &"written".into(), w, cx));
    ui.reply(start, Ok(Reply::Thread(TWO)));
    ui.opened(Default::default());
    ui.draft("");
    ui.show(NEW);
    let text = "own\n\nwritten";
    assert_eq!(ui.text(), text);
    assert_eq!(
        ui.update(|p, _, _| p.current().and_then(|s| s.draft.worktree)),
        Some(true)
    );
    let (load, call) = ui.next();
    assert_eq!(call, Call::Draft { place });
    ui.reply(load, Ok(Reply::Draft(own)));
    assert_eq!(ui.text(), text);
    let (save, call) = ui.next();
    assert_eq!(
        call,
        Call::SaveDraft {
            place,
            was: "own".into(),
            prompt: bc_proto::Draft {
                prompt: text.into(),
                worktree: Some(true)
            },
        }
    );
    ui.reply(save, Ok(Reply::Done));
    assert_eq!(ui.text(), text);
    assert_eq!(
        ui.update(|p, _, _| p.current().and_then(|s| s.draft.worktree)),
        Some(true)
    );
}

#[gpui::test]
fn sending_a_recall_takes_what_was_saved_of_it(cx: &mut TestAppContext) {
    for (keys, text) in [("enter", "old!"), ("backspace enter", "old")] {
        let mut ui = Ui::open(cx, Default::default());
        ui.news("own".into());
        ui.keys("up");
        ui.sent_before(&["old"]);
        ui.keys("!");
        ui.kept(HERE, "own");
        ui.tick(500);
        let save = ui.saves(HERE, "old!");
        ui.reply(save, Ok(Reply::Done));
        ui.keys(keys);
        let (send, call) = ui.next();
        let Call::Send { was, prompt, .. } = call else {
            panic!("{call:?}")
        };
        assert_eq!((was, prompt), ("old!".into(), text.into()));
        ui.reply(send, Ok(Reply::Done));
        assert_eq!(ui.text(), "own");
    }
}

#[gpui::test]
fn it_goes_on_as_far_as_there_are_messages(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let page = |numbers: std::ops::Range<i32>| -> Vec<Prompt> {
        numbers.rev().map(|n| format!("m{n}").into()).collect()
    };
    ui.keys("up");
    ui.earlier(HERE, None, page(60..110), Some((2, 60)));
    for n in (70..=109).rev() {
        assert_eq!(ui.text(), format!("m{n}"));
        assert!(ui.calls.is_empty(), "{n}");
        ui.keys("up");
    }
    // The next ones are here before anybody gets to them.
    ui.earlier(HERE, Some((2, 60)), page(10..60), Some((0, 10)));
    ui.hold("up", 200);
    assert_eq!(ui.text(), "m10");
    let more = ui.next();
    assert!(ui.calls.is_empty());
    let after = Some((0, 10));
    assert_eq!(more.1, Call::Sent { place: HERE, after });
    let prompts = page(8..10);
    ui.reply(
        more.0,
        Ok(Reply::Sent(Sent {
            prompts,
            more: None,
        })),
    );
    assert_eq!(ui.text(), "m9");
    ui.hold("up", 3);
    assert_eq!(ui.text(), "m8");
    ui.hold("down", 200);
    assert_eq!(ui.text(), "");
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn the_same_message_in_a_row_comes_once(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("up");
    ui.sent_before(&["go on", "go on", "  \n", "go on", "do it", "go on"]);
    assert_eq!(ui.after_each("up up up"), ["do it", "go on", "go on"]);
}

#[gpui::test]
fn the_caret_moves_before_the_message_changes(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a shift-enter b up");
    assert_eq!((ui.text().as_str(), ui.caret()), ("a\nb", 1));
    // Whoever holds the key wants to get to the first line.
    ui.keys("ctrl-end");
    ui.hold("up", 5);
    ui.keys("shift-left up");
    assert_eq!(ui.text(), "a\nb");
    assert!(ui.calls.is_empty());
    ui.keys("up");
    ui.sent_before(&["old"]);
    assert_eq!(ui.text(), "old");
}

#[gpui::test]
fn a_message_of_many_lines_is_one_step_until_somebody_works_on_it(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("up");
    ui.sent_before(&["one\ntwo\nthree", "before"]);
    assert_eq!(ui.caret(), 13);
    assert_eq!(ui.after_each("up down"), ["before", "one\ntwo\nthree"]);
    ui.keys("left up");
    assert_eq!((ui.text().as_str(), ui.caret()), ("one\ntwo\nthree", 7));
    ui.keys("down");
    assert_eq!(ui.text(), "one\ntwo\nthree");
    ui.keys("up up up");
    assert_eq!(ui.text(), "before");
    ui.keys("down ctrl-home down down");
    assert_eq!(ui.text(), "one\ntwo\nthree");
    ui.keys("down");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn a_changed_message_is_the_draft_and_stays_changed(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("o w n");
    ui.tick(500);
    let save = ui.saves(HERE, "own");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("up");
    ui.sent_before(&["second", "first"]);
    ui.keys("!");
    ui.tick(500);
    ui.kept(HERE, "own");
    let save = ui.saves(HERE, "second!");
    ui.reply(save, Ok(Reply::Done));
    assert_eq!(ui.after_each("up down"), ["first", "second!"]);
    ui.kept(HERE, "second!");
    ui.keys("down");
    assert_eq!(ui.text(), "own");
    let save = ui.saves(HERE, "own");
    ui.reply(save, Ok(Reply::Done));
    // Nobody asks again: that would lose the change.
    ui.keys("up");
    assert_eq!(ui.text(), "second!");
    ui.keys("enter");
    let (send, _) = ui.sent("second!");
    assert!(ui.sending());
    ui.reply(send, Ok(Reply::Done));
    assert_eq!(ui.text(), "own");
}

#[gpui::test]
fn deleting_the_displaced_draft_removes_it_from_history_but_replacing_it_does_not(
    cx: &mut TestAppContext,
) {
    use bc_proto::{ItemId, PromptEntry, Unsent};
    for action in ["close", "send", "replace", "down"] {
        let mut ui = Ui::open(cx, Default::default());
        ui.news("own".into());
        ui.keys("up");
        ui.sent_before(&["old"]);
        ui.keys("!");
        let keep = ui.unsent(HERE, "own");
        let entry = |id, text: &str| PromptEntry {
            id: ItemId(id),
            at: id,
            unsent: true,
            prompt: text.into(),
        };
        ui.push(ServerMsg::Unsent(Unsent {
            thread: ONE,
            added: Some(entry(1, "own")),
            removed: vec![],
        }));
        ui.reply(keep, Ok(Reply::Done));
        ui.push(ServerMsg::Unsent(Unsent {
            thread: ONE,
            added: (action == "replace").then(|| entry(2, "own words")),
            removed: vec![ItemId(1)],
        }));
        match action {
            "close" => {
                assert!(!ui.cx.simulate_close());
                let save = ui.saves(HERE, "old!");
                ui.reply(save, Ok(Reply::Done));
                assert!(ui.cx.windows().is_empty());
            }
            "send" => {
                ui.keys("enter");
                let (send, _) = ui.sent("old!");
                ui.reply(send, Ok(Reply::Done));
                assert_eq!(ui.text(), "");
                assert!(ui.calls.is_empty());
            }
            _ => {
                ui.keys("down");
                assert_eq!(ui.text(), if action == "replace" { "own" } else { "" });
            }
        }
    }
}

#[gpui::test]
fn whoever_types_before_the_answer_keeps_the_text(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("up a");
    ui.sent_before(&["old"]);
    assert_eq!(ui.text(), "a");
    ui.keys("up");
    assert_eq!(ui.text(), "a");
    let save = ui.next();
    assert!(matches!(save.1, Call::Sent { after: None, .. }), "{save:?}");
    ui.error(save.0, ErrorCode::Internal);
    assert_eq!((ui.text().as_str(), ui.fault()), ("a", None));
}

#[gpui::test]
fn pictures_come_along_and_have_their_place_before_the_past(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let own = prompt("see [Image #1]", &[1]);
    ui.news(own.clone());
    let old = prompt("[Image #1] and [Image #2]", &[2, 3]);
    let pictures = |ui: &Ui, count| {
        for _ in 0..count {
            assert!(matches!(ui.next().1, Call::Picture { .. }));
        }
    };
    pictures(&ui, 1);
    ui.keys("up");
    assert!(!ui.focused());
    ui.keys("up");
    ui.earlier(HERE, None, vec![old.clone(), "words".into()], None);
    assert!(ui.focused());
    assert_eq!(
        (ui.text(), ui.tiles().as_slice()),
        (old.text.clone(), &shown([2, 3])[..])
    );
    pictures(&ui, 2);
    ui.keys("up");
    assert_eq!(ui.text(), "words");
    assert!(ui.tiles().is_empty());
    ui.keys("down enter");
    let (send, call) = ui.next();
    let Call::Send { was, prompt, .. } = call else {
        panic!("{call:?}")
    };
    assert_eq!((was, prompt), (Prompt::default(), old));
    ui.reply(send, Ok(Reply::Done));
    assert_eq!(
        (ui.text(), ui.tiles().as_slice()),
        (own.text, &shown([1])[..])
    );
}

#[gpui::test]
fn writing_again_keeps_a_pending_picture_after_its_mark_was_deleted(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("up");
    ui.sent_before(&["old"]);
    ui.paste_picture(1, "ctrl-v");
    let upload = ui.keep(1);
    let mark = ui.text().len() - "old".len();
    ui.hold("backspace", mark);
    assert_eq!(ui.text(), "old");
    assert_eq!(ui.tiles(), shown([1]));
    ui.update(|p, w, cx| p.return_prompt(HERE, &"again".into(), w, cx));
    assert_eq!(ui.tiles(), shown([1]));
    assert_eq!(ui.text(), "again\n\nold");
    let save = ui.saves(HERE, "again\n\nold");
    ui.reply(save, Ok(Reply::Done));
    let all = prompt("again\n\nold", &[1]);
    ui.reply(upload, Ok(Reply::Picture(all.pictures[0])));
    let save = ui.save(HERE, "again\n\nold".into(), all.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (_, call) = ui.next();
    assert!(matches!(call, Call::Send { prompt, .. } if prompt == all));
}

#[gpui::test]
fn a_picture_on_its_way_is_not_left_behind(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let keep = ui.keep(1);
    ui.keys("up up");
    assert!(ui.calls.is_empty());
    assert_eq!(ui.tiles(), shown([1]));
    ui.reply(keep, Ok(Reply::Picture(shown([1])[0].unwrap())));
    assert_eq!(ui.tiles(), shown([1]));
}

#[gpui::test]
fn each_place_has_its_own_and_a_new_thread_has_the_project(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a up");
    ui.sent_before(&["old"]);
    let save = ui.saves(HERE, "a");
    ui.reply(save, Ok(Reply::Done));
    ui.show(NEW);
    ui.draft("");
    let place = Place::NewIn(PROJECT);
    ui.keys("up");
    // The old message was not saved as a draft of the thread that was left.
    ui.earlier(place, None, vec!["elsewhere".into()], None);
    assert_eq!(ui.text(), "elsewhere");
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    assert_eq!(ui.text(), "old");
    assert_eq!(ui.after_each("down"), ["a"]);
}

#[gpui::test]
fn closing_the_window_leaves_what_was_being_written(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a up");
    ui.sent_before(&["old"]);
    let save = ui.saves(HERE, "a");
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.cx.simulate_close());
}

/// It is a draft as well, and there is only room for one.
#[gpui::test]
fn closing_the_window_keeps_a_changed_message_with_what_was_being_written(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a up");
    ui.sent_before(&["old"]);
    let save = ui.saves(HERE, "a");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("!");
    assert!(!ui.cx.simulate_close());
    ui.kept(HERE, "a");
    let save = ui.saves(HERE, "a\n\nold!");
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn what_comes_into_the_composer_does_not_join_an_old_message(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a up");
    ui.sent_before(&["old", "older"]);
    let save = ui.saves(HERE, "a");
    ui.reply(save, Ok(Reply::Done));
    // It is written elsewhere, and goes on there.
    ui.news("ab".into());
    assert_eq!(ui.text(), "ab");
    assert!(ui.calls.is_empty());
    ui.keys("up");
    ui.sent_before(&["old", "older"]);
    ui.update(|p, w, cx| p.return_prompt(HERE, &"not read".into(), w, cx));
    assert_eq!(ui.text(), "not read\n\nab");
    let save = ui.saves(HERE, "not read\n\nab");
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn two_escapes_leave_the_past(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("up");
    ui.sent_before(&["old", "older"]);
    ui.keys("! escape escape");
    assert_eq!(ui.text(), "");
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "old!");
    ui.keys("escape escape a up");
    while let Call::SaveDraft { .. } = ui.next().1 {}
    assert_eq!(ui.text(), "a");
}

#[gpui::test]
fn only_a_change_displaces_the_draft_and_leaving_the_edit_keeps_it(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news("own".into());
    ui.keys("up");
    let long = "a long message in the conversation";
    ui.sent_before(&[long, "another"]);
    ui.keys("escape escape");
    assert_eq!(ui.text(), "own");
    assert!(ui.calls.is_empty());
    ui.keys("up");
    ui.sent_before(&[long, "another"]);
    ui.keys("ctrl-a x y z");
    ui.kept(HERE, "own");
    assert!(ui.calls.is_empty());
    ui.keys("down");
    ui.kept(HERE, "xyz");
    let saved = ui.saves(HERE, "xyz");
    ui.reply(saved, Ok(Reply::Done));
    let own = ui.saves(HERE, "own");
    ui.reply(own, Ok(Reply::Done));
    assert_eq!(ui.text(), "own");
    assert!(ui.calls.is_empty());
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("up");
    ui.sent_before(&[long]);
    ui.keys("ctrl-a z");
    assert!(ui.calls.is_empty());
}
