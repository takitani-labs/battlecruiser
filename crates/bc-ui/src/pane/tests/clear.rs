use super::pictures::{prompt, shown};
use super::*;
use bc_proto::Prompt;

const HERE: Place = Place::Thread(ONE);

impl Ui<'_> {
    pub(super) fn unsent(&self, place: Place, prompt: impl Into<Prompt>) -> u64 {
        let (id, call) = self.next();
        assert_eq!(
            call,
            Call::KeepUnsent {
                place,
                prompt: prompt.into()
            }
        );
        id
    }

    pub(super) fn kept(&mut self, place: Place, prompt: impl Into<Prompt>) {
        let id = self.unsent(place, prompt);
        self.reply(id, Ok(Reply::Done));
    }
}

#[gpui::test]
fn two_escapes_clear_it_and_undo_brings_it_back(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let all = prompt("see [Image #1] and [Image #2]", &[1, 2]);
    ui.news(all.clone());
    for _ in 0..2 {
        assert!(matches!(ui.next().1, Call::Picture { .. }));
    }
    ui.keys("escape");
    assert_eq!(ui.text(), all.text);
    ui.keys("escape");
    assert_eq!(ui.text(), "");
    assert!(ui.tiles().is_empty() && ui.focused());
    ui.kept(HERE, all.clone());
    let save = ui.save(HERE, all.clone(), Prompt::default());
    ui.reply(save, Ok(Reply::Done));

    // What was written since then is undone first, also when it was deleted.
    ui.keys("a b");
    std::thread::sleep(STEP);
    ui.keys("ctrl-a backspace ctrl-z");
    assert_eq!(ui.text(), "ab");
    std::thread::sleep(STEP);
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
    assert!(ui.tiles().is_empty());
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), all.text);
    assert_eq!(ui.tiles(), shown([1, 2]));
    let save = ui.save(HERE, Prompt::default(), all.clone());
    ui.reply(save, Ok(Reply::Done));
    ui.keys("ctrl-z !");
    assert_eq!(ui.text(), format!("{}!", all.text));
}

#[gpui::test]
fn two_escapes_that_do_not_belong_together_clear_nothing(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a escape");
    ui.tick(1100);
    ui.keys("escape b escape c");
    assert_eq!(ui.text(), "abc");
    ui.hold("escape", 30);
    assert_eq!(ui.text(), "abc");
    ui.tick(1100);
    // The first one closes a list.
    ui.keys("ctrl-shift-a escape escape");
    assert_eq!(ui.text(), "abc");
    ui.keys("escape");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn one_escape_too_many_does_not_stop_the_turn(cx: &mut TestAppContext) {
    let live = Live {
        activity: Activity::Working,
        ..Default::default()
    };
    let mut ui = Ui::open(cx, running(live));
    ui.keys("a escape escape escape escape");
    assert_eq!(ui.text(), "");
    ui.kept(HERE, "a");
    assert!(ui.calls.is_empty());
    let why = "That Esc stopped nothing. Ctrl+. stops.";
    assert!(ui.cx.debug_bounds(why).is_some());
    ui.keys("b backspace escape");
    let stop = Call::Stop {
        thread: ONE,
        force: false,
    };
    assert_eq!(ui.next().1, stop);
}

#[gpui::test]
fn what_was_cleared_stays_with_its_message_and_thread(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("o l d escape escape n e w enter");
    ui.kept(HERE, "old");
    let (send, _) = ui.sent("new");
    ui.reply(send, Ok(Reply::Done));
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
    ui.keys("o l d escape escape");
    ui.show(Showing::Thread(TWO));
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn a_message_on_its_way_is_not_cleared(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter escape escape");
    let (send, _) = ui.sent("a");
    assert_eq!(ui.text(), "a");
    ui.error(send, ErrorCode::Denied);
    ui.keys("escape escape");
    assert_eq!(ui.text(), "");
    assert_eq!(ui.fault(), None);
}

#[gpui::test]
fn up_and_undo_restore_even_a_picture_alone_offline(cx: &mut TestAppContext) {
    use super::sending::{disconnect, reconnect};
    for key in ["up", "ctrl-z"] {
        let mut ui = Ui::open(cx, Default::default());
        let picture = prompt("", &[1]);
        ui.news(picture.clone());
        assert!(matches!(ui.next().1, Call::Picture { .. }));
        disconnect(&mut ui);
        ui.keys("escape escape");
        assert!(ui.tiles().is_empty());
        assert_eq!(
            ui.update(|p, _, _| p.placeholder.clone()),
            keys::called("Cleared. Up or Ctrl+Z brings it back.")
        );
        ui.keys(key);
        assert_eq!(ui.tiles(), shown([1]));
        assert!(ui.update(|p, _, _| p.placeholder.starts_with("Message")));
        reconnect(&mut ui);
        ui.opened(Default::default());
        assert!(matches!(ui.next().1, Call::Picture { .. }));
        ui.kept(HERE, picture);
    }
}

#[gpui::test]
fn a_single_large_replacement_keeps_the_previous_text_even_when_undoing(cx: &mut TestAppContext) {
    let before = "01234567890123456789";
    for change in [
        "ctrl-a x",
        "ctrl-a backspace",
        "ctrl-a ctrl-x",
        "ctrl-a ctrl-v",
    ] {
        let mut ui = Ui::open(cx, Default::default());
        ui.news(before.into());
        let after = "a longer replacement in the clipboard";
        ui.cx
            .write_to_clipboard(ClipboardItem::new_string(after.into()));
        ui.keys(change);
        ui.kept(HERE, before);
        if change.ends_with("ctrl-v") {
            ui.keys("ctrl-z");
            ui.kept(HERE, after);
        }
        assert!(ui.calls.is_empty());
    }
    let mut ui = Ui::open(cx, Default::default());
    ui.news("one two three four five six seven".into());
    ui.keys("ctrl-backspace ctrl-backspace backspace backspace");
    assert!(ui.calls.is_empty());
}

#[test]
fn replacement_counts_characters_and_ignores_the_shared_edges() {
    use crate::pane::unsent::replaced;
    use gpui_component::input::Rope;
    for (count, left, right, kept) in [
        (19, 0, 0, false),
        (20, 10, 10, true),
        (20, 10, 11, false),
        (20, 0, 0, true),
    ] {
        let before = format!(
            "{}{}{}",
            "x".repeat(left),
            "日".repeat(count),
            "y".repeat(right)
        );
        let after = format!(
            "{}{}{}",
            "x".repeat(left),
            "é".repeat(70),
            "y".repeat(right)
        );
        assert_eq!(
            replaced(&Rope::from(before.as_str()), &Rope::from(after.as_str())),
            kept
        );
    }
    let all = "x".repeat(message::MAX_TEXT);
    let full = Rope::from(all.as_str());
    assert!(!replaced(&full, &Rope::from(&all[1..])));
    assert!(replaced(&full, &Rope::default()));
    assert!(!replaced(
        &Rope::from(format!("{all}!").as_str()),
        &Rope::default()
    ));
}

#[gpui::test]
fn each_clear_waits_for_its_own_answer_across_threads_and_connections(cx: &mut TestAppContext) {
    use super::sending::{disconnect, reconnect};
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a escape escape b escape escape");
    ui.unsent(HERE, "a");
    ui.unsent(HERE, "b");
    ui.show(Showing::Thread(TWO));
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("c escape escape");
    ui.unsent(Place::Thread(TWO), "c");
    disconnect(&mut ui);
    assert!(!ui.cx.simulate_close());
    assert!(ui.update(|p, _, cx| p.refusal(cx).unwrap().contains("unsent")));
    reconnect(&mut ui);
    ui.opened(Default::default());
    let a = ui.unsent(HERE, "a");
    let b = ui.unsent(HERE, "b");
    let c = ui.unsent(Place::Thread(TWO), "c");
    ui.draft("");
    assert!(!ui.cx.simulate_close());
    ui.reply(c, Ok(Reply::Done));
    ui.error(b, ErrorCode::NotFound);
    assert!(!ui.cx.windows().is_empty());
    ui.reply(a, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn a_refusal_or_silence_stops_the_handover(cx: &mut TestAppContext) {
    for silent in [false, true] {
        let mut ui = Ui::open(cx, Default::default());
        let refusals = ui.refusals();
        ui.keys("a escape escape");
        let id = ui.unsent(HERE, "a");
        ui.update(|p, w, cx| p.save_all(w, cx));
        assert_eq!(refusals.get(), 0);
        if !silent {
            ui.error(id, ErrorCode::Internal);
        }
        ui.tick(1100);
        assert_eq!(refusals.get(), 1);
        assert!(!ui.cx.windows().is_empty());
        assert!(ui.update(|p, _, cx| p.refusal(cx).is_some()));
        if silent {
            ui.reply(id, Ok(Reply::Done));
        } else {
            ui.update(|p, w, cx| p.save_all(w, cx));
            ui.kept(HERE, "a");
        }
        assert!(ui.update(|p, _, _| p.saved()));
    }
}

#[gpui::test]
fn deleting_an_unsent_prompt_also_ends_the_shortcut_to_restore_it(cx: &mut TestAppContext) {
    use bc_proto::{ItemId, PromptEntry, Unsent};
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a escape escape");
    let keep = ui.unsent(HERE, "a");
    let id = ItemId(98);
    ui.push(ServerMsg::Unsent(Unsent {
        thread: ONE,
        added: Some(PromptEntry {
            id,
            at: 1,
            unsent: true,
            prompt: "a".into(),
        }),
        removed: vec![],
    }));
    ui.reply(keep, Ok(Reply::Done));
    ui.push(ServerMsg::Unsent(Unsent {
        thread: ONE,
        added: None,
        removed: vec![id],
    }));
    assert!(ui.update(|p, _, _| p.placeholder.starts_with("Message")));
    ui.keys("ctrl-z up");
    assert_eq!(ui.text(), "");
    assert_eq!(
        ui.next().1,
        Call::Sent {
            place: HERE,
            after: None
        }
    );
}

#[gpui::test]
fn clearing_keeps_an_upload_alive_and_the_next_clear_in_order(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let upload = ui.keep(1);
    let first = prompt(&ui.text(), &[1]);
    ui.keys("escape escape b escape escape");
    assert!(ui.calls.is_empty());
    assert!(!ui.cx.simulate_close());
    ui.reply(upload, Ok(Reply::Picture(first.pictures[0])));
    ui.kept(HERE, first);
    assert!(!ui.cx.windows().is_empty());
    ui.kept(HERE, "b");
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn sending_a_restored_clear_drops_its_copy_waiting_behind_a_picture(cx: &mut TestAppContext) {
    for (picture_first, keys, sent) in [(false, "enter", "b"), (true, "! enter", "b!")] {
        let mut ui = Ui::open(cx, Default::default());
        ui.paste_picture(1, "ctrl-v");
        let upload = ui.keep(1);
        let first = prompt(&ui.text(), &[1]);
        ui.keys("escape escape b escape escape up");
        let save = ui.saves(HERE, "b");
        ui.reply(save, Ok(Reply::Done));
        ui.keys(keys);
        let (send, _) = ui.sent(sent);
        let picture = Reply::Picture(first.pictures[0]);
        if picture_first {
            ui.reply(upload, Ok(picture));
            assert!(ui.calls.is_empty());
            ui.reply(send, Ok(Reply::Done));
        } else {
            ui.reply(send, Ok(Reply::Done));
            ui.reply(upload, Ok(picture));
        }
        ui.kept(HERE, first);
        assert!(ui.calls.is_empty());
        assert!(ui.cx.simulate_close());
    }
}

#[gpui::test]
fn a_refused_send_releases_the_clears_waiting_for_it(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    let upload = ui.keep(1);
    let first = prompt(&ui.text(), &[1]);
    ui.keys("escape escape b escape escape b enter");
    let (send, _) = ui.sent("b");
    ui.reply(upload, Ok(Reply::Picture(first.pictures[0])));
    assert!(ui.calls.is_empty());
    ui.error(send, ErrorCode::Denied);
    ui.saves(HERE, "b");
    ui.kept(HERE, first);
    ui.kept(HERE, "b");
}

#[gpui::test]
fn a_clear_waiting_for_a_picture_follows_the_thread_that_starts(cx: &mut TestAppContext) {
    for picture_first in [true, false] {
        let mut s = shell();
        s.projects[0].config = Some(config(1));
        let mut ui = Ui::new(cx, s);
        ui.show(NEW);
        ui.draft("");
        ui.paste_picture(1, "ctrl-v");
        let upload = ui.keep(1);
        let first = prompt(&ui.text(), &[1]);
        ui.keys("escape escape b escape escape c enter");
        let (start, call) = ui.next();
        assert!(matches!(call, Call::Start { .. }));
        ui.show(Showing::Thread(ONE));
        ui.opened(Default::default());
        ui.draft("");
        let picture = Reply::Picture(first.pictures[0]);
        if picture_first {
            ui.reply(upload, Ok(picture));
            assert!(ui.calls.is_empty());
            ui.reply(start, Ok(Reply::Thread(TWO)));
        } else {
            ui.reply(start, Ok(Reply::Thread(TWO)));
            ui.reply(upload, Ok(picture));
        }
        ui.kept(Place::Thread(TWO), first);
        ui.kept(Place::Thread(TWO), "b");
    }
}

#[gpui::test]
fn a_refused_or_unanswered_start_releases_the_clear_for_the_project(cx: &mut TestAppContext) {
    for lost in [false, true] {
        let mut s = shell();
        s.projects[0].config = Some(config(1));
        let mut ui = Ui::new(cx, s);
        ui.show(NEW);
        ui.draft("");
        ui.paste_picture(1, "ctrl-v");
        let upload = ui.keep(1);
        let first = prompt(&ui.text(), &[1]);
        ui.keys("escape escape b enter");
        let (start, call) = ui.next();
        assert!(matches!(call, Call::Start { .. }));
        ui.reply(upload, Ok(Reply::Picture(first.pictures[0])));
        assert!(ui.calls.is_empty());
        if lost {
            sending::disconnect(&mut ui);
            sending::reconnect(&mut ui);
        } else {
            ui.error(start, ErrorCode::Denied);
            ui.saves(NEW.place(), "b");
        }
        ui.kept(NEW.place(), first);
    }
}

#[gpui::test]
fn a_paste_cleared_and_restored_offline_uploads_once(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    sending::disconnect(&mut ui);
    ui.paste_picture(2, "ctrl-v");
    let first = prompt(&ui.text(), &[2]);
    ui.keys("escape escape up");
    assert_eq!(ui.text(), first.text);
    assert_eq!(ui.tiles(), shown([2]));
    sending::reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    let upload = ui.keep(2);
    ui.reply(upload, Ok(Reply::Picture(first.pictures[0])));
    let (id, call) = ui.next();
    if matches!(call, Call::SaveDraft { .. }) {
        ui.reply(id, Ok(Reply::Done));
        ui.kept(HERE, first);
    } else {
        assert_eq!(
            call,
            Call::KeepUnsent {
                place: HERE,
                prompt: first
            }
        );
    }
}

#[gpui::test]
fn discarding_a_new_thread_clears_draft_keeps_unsent_and_refuses_while_sending(
    cx: &mut TestAppContext,
) {
    let mut s = shell();
    s.projects[0].config = Some(config(1));
    let mut ui = Ui::new(cx, s);
    let place = NEW.place();

    // Empty new thread sends nothing.
    ui.show(NEW);
    ui.draft("");
    assert!(ui.update(|p, w, cx| p.discard_new(w, cx)));
    assert!(ui.calls.is_empty());

    // Stored draft is kept unsent and cleared in the daemon.
    ui.push(ServerMsg::Draft {
        place,
        prompt: "saved".into(),
    });
    assert!(ui.update(|p, w, cx| p.discard_new(w, cx)));
    assert_eq!(ui.text(), "");
    ui.kept(place, "saved");
    let clear = ui.save(place, "saved".into(), Prompt::default());
    ui.reply(clear, Ok(Reply::Done));

    // Recalled prompt keeps what the person wrote, not the recalled history entry.
    ui.keys("m i n e up");
    let (sent_id, call) = ui.next();
    assert_eq!(call, Call::Sent { place, after: None });
    ui.reply(
        sent_id,
        Ok(Reply::Sent(bc_proto::Sent {
            prompts: vec!["earlier".into()],
            more: None,
        })),
    );
    assert_eq!(ui.text(), "earlier");
    let save = ui.saves(place, "mine");
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.update(|p, w, cx| p.discard_new(w, cx)));
    assert_eq!(ui.text(), "");
    ui.kept(place, "mine");
    let clear = ui.save(place, "mine".into(), Prompt::default());
    ui.reply(clear, Ok(Reply::Done));
    assert!(ui.calls.is_empty());

    // Pending picture upload stays alive and is sent to unsent once uploaded.
    ui.paste_picture(1, "ctrl-v");
    let upload = ui.keep(1);
    let pic = prompt(&ui.text(), &[1]);
    assert!(ui.update(|p, w, cx| p.discard_new(w, cx)));
    assert_eq!(ui.text(), "");
    assert!(ui.tiles().is_empty());
    ui.reply(upload, Ok(Reply::Picture(pic.pictures[0])));
    ui.kept(place, pic);

    // Active dictation is dropped when discarding.
    ui.update(|p, w, cx| p.dictate(w, cx));
    assert_eq!(ui.next().1, Call::Listen);
    assert!(ui.update(|p, w, cx| p.discard_new(w, cx)));
    assert_eq!(ui.next().1, Call::StopListening { keep: false });
    assert!(!ui.update(|p, _, _| p.is_dictating()));

    // A new thread whose first message is already being sent cannot be discarded.
    ui.keys("g o enter");
    let (_, start) = ui.next();
    assert!(matches!(start, Call::Start { .. }));
    assert!(!ui.update(|p, w, cx| p.discard_new(w, cx)));
    assert_eq!(ui.text(), "go");
}
