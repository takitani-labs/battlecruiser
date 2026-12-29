use super::sending::{disconnect, reconnect};
use super::*;

/// Answers what a reconnect asks, and returns the drafts that were saved.
fn serve(ui: &mut Ui<'_>) -> Vec<(Place, String)> {
    let mut saved = Vec::new();
    while !ui.calls.is_empty() {
        let (id, call) = ui.next();
        let reply = match call {
            Call::Open { .. } => Reply::Opened(Default::default()),
            Call::Draft { .. } => Reply::Draft(Default::default()),
            Call::SaveDraft { place, prompt, .. } => {
                saved.push((place, prompt.prompt.text));
                Reply::Done
            }
            Call::Close { .. } | Call::Seen { .. } => Reply::Done,
            call => panic!("{call:?}"),
        };
        ui.reply(id, Ok(reply));
    }
    saved
}

fn refusal(ui: &mut Ui<'_>) -> String {
    ui.update(|p, _, cx| p.refusal(cx)).unwrap()
}

#[gpui::test]
fn a_refused_load_releases_edits_for_saving(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    let (id, _) = ui.next();
    ui.keys("x");
    ui.tick(1000);
    assert!(ui.calls.is_empty());
    ui.error(id, ErrorCode::NotFound);
    ui.saves(Place::NewIn(PROJECT), "x");
}

#[gpui::test]
fn a_late_draft_waits_for_a_message_on_its_way(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.keys("a enter");
    ui.draft("saved");
    let (id, _) = ui.sent("a");
    assert_eq!(ui.text(), "a");
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");
    // The daemon kept it, because the message did not name it.
    ui.draft("saved");
    assert_eq!(ui.text(), "saved");
    ui.tick(500);
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn reconnect_loads_and_saves_an_offline_edit_in_a_hidden_thread(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    disconnect(&mut ui);
    ui.show(Showing::Thread(ONE));
    ui.keys("x");
    ui.show(NEW);
    ui.keys("y");
    reconnect(&mut ui);
    let mut loads = Vec::new();
    for _ in 0..2 {
        let (id, call) = ui.next();
        let Call::Draft { place } = call else {
            panic!("{call:?}")
        };
        loads.push((id, place));
    }
    for (id, place) in loads {
        ui.reply(id, Ok(Reply::Draft("old".into())));
        let text = if place == Place::Thread(ONE) {
            "old\n\nx"
        } else {
            "old\n\ny"
        };
        let saved = ui.saves(place, text);
        ui.reply(saved, Ok(Reply::Done));
    }
    assert_eq!(ui.text(), "old\n\ny");
    ui.show(Showing::Thread(ONE));
    assert_eq!(ui.text(), "");
    ui.opened(Default::default());
    ui.draft("other window");
    assert_eq!(ui.text(), "other window");
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn a_clean_draft_is_dropped_on_leaving(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.draft("old");
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.show(NEW);
    assert_eq!(ui.text(), "");
    ui.draft("fresh");
    assert_eq!(ui.text(), "fresh");
}

#[gpui::test]
fn close_waits_for_all_places_and_never_repeats_a_save(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x");
    ui.tick(500);
    let first = ui.saves(Place::Thread(ONE), "x");
    ui.show(NEW);
    ui.draft("");
    ui.keys("y");
    assert!(!ui.cx.simulate_close());
    let last = ui.saves(Place::NewIn(PROJECT), "y");
    assert!(ui.calls.is_empty());
    ui.reply(last, Ok(Reply::Done));
    assert_eq!(ui.cx.windows().len(), 1);
    ui.reply(first, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn clearing_during_a_save_survives_leaving_or_closing(cx: &mut TestAppContext) {
    let here = Place::Thread(ONE);
    for close in [true, false] {
        let mut ui = Ui::open(cx, Default::default());
        ui.keys("a");
        ui.tick(500);
        let first = ui.saves(here, "a");
        ui.keys("escape escape");
        ui.kept(here, "a");
        if close {
            assert!(!ui.cx.simulate_close());
        } else {
            ui.show(Showing::Thread(TWO));
            ui.opened(Default::default());
            ui.draft("");
        }
        assert!(!ui.update(|p, _, _| p.saved()));
        ui.reply(first, Ok(Reply::Done));
        let clear = ui.save(here, "a".into(), Default::default());
        ui.reply(clear, Ok(Reply::Done));
        assert_eq!(ui.cx.windows().is_empty(), close);
    }
}

#[gpui::test]
fn close_waits_for_the_latest_revision(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    ui.tick(500);
    let old = ui.saves(Place::Thread(ONE), "a");
    ui.keys("b");
    assert!(!ui.cx.simulate_close());
    assert!(ui.calls.is_empty());
    ui.reply(old, Ok(Reply::Done));
    let new = ui.saves(Place::Thread(ONE), "ab");
    assert_eq!(ui.cx.windows().len(), 1);
    ui.reply(new, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn a_refused_last_save_keeps_the_window_open_until_another_close(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let told = ui.refusals();
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "x");
    assert_eq!(told.get(), 0);
    ui.error(id, ErrorCode::Internal);
    ui.tick(1500);
    assert_eq!(told.get(), 1);
    assert_eq!(
        refusal(&mut ui),
        "Try later. Close the window again to drop it."
    );
    assert_eq!(ui.text(), "x");
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn a_text_that_is_too_long_to_save_keeps_the_window_open(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let text = "a".repeat(message::MAX_TEXT + 1);
    ui.update(|p, w, cx| p.edit(Place::Thread(ONE), text.into(), w, cx));
    assert!(!ui.cx.simulate_close());
    ui.tick(1500);
    assert!(refusal(&mut ui).starts_with("This text is too long"));
    assert!(ui.calls.is_empty());
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn close_waits_again_after_an_edit(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "x");
    ui.error(id, ErrorCode::Internal);
    ui.keys("y");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "xy");
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn close_says_after_one_second_that_the_daemon_is_silent(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let told = ui.refusals();
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "x");
    ui.tick(999);
    assert_eq!(ui.update(|p, _, cx| p.refusal(cx)), None);
    assert_eq!(told.get(), 0);
    ui.tick(1);
    assert_eq!(told.get(), 1);
    assert!(refusal(&mut ui).starts_with("The daemon does not answer"));
    // Too late for that close. The next one finds everything saved.
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.update(|p, _, cx| p.refusal(cx)), None);
    assert_eq!(ui.cx.windows().len(), 1);
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn close_is_immediate_when_nothing_can_be_lost(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    assert!(ui.cx.simulate_close());
    disconnect(&mut ui);
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn text_that_cannot_be_saved_keeps_the_window_open_once(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    disconnect(&mut ui);
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    ui.tick(1500);
    assert_eq!(ui.cx.windows().len(), 1);
    assert_eq!(ui.text(), "x");
    assert!(ui.cx.simulate_close());
    ui.keys("y");
    assert!(!ui.cx.simulate_close());
    reconnect(&mut ui);
    assert!(!ui.cx.simulate_close());
    assert_eq!(serve(&mut ui), [(Place::Thread(ONE), "xy".into())]);
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn a_message_without_an_answer_is_kept_as_a_draft_when_the_window_closes(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    ui.sent("a");
    disconnect(&mut ui);
    reconnect(&mut ui);
    assert_eq!(serve(&mut ui), []);
    assert!(!ui.cx.simulate_close());
    assert_eq!(serve(&mut ui), [(Place::Thread(ONE), "a".into())]);
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn a_message_is_kept_when_the_connection_breaks_during_a_close(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    ui.sent("a");
    assert!(!ui.cx.simulate_close());
    disconnect(&mut ui);
    reconnect(&mut ui);
    assert_eq!(serve(&mut ui), [(Place::Thread(ONE), "a".into())]);
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn a_refused_close_is_forgotten_when_its_text_is_sent(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    let id = ui.saves(Place::Thread(ONE), "x");
    ui.error(id, ErrorCode::Internal);
    ui.keys("enter");
    let (id, _) = ui.sent("x");
    ui.reply(id, Ok(Reply::Done));
    ui.update(|p, w, cx| p.return_text(Place::Thread(ONE), "y", w, cx));
    assert!(!ui.cx.simulate_close());
}

#[gpui::test]
fn a_draft_restored_before_the_first_frame_starts_at_its_end(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    let text = "hello\n字";
    ui.update(|p, w, cx| {
        p.show(Some(NEW), w, cx);
        p.focus_composer(w, cx);
        p.local.get_mut(&NEW.place()).unwrap().draft.text = text.into();
        p.restore_field(w, cx);
    });
    assert_eq!(ui.update(|p, _, cx| p.field.read(cx).cursor()), text.len());
}

#[gpui::test]
fn a_draft_loaded_before_activation_starts_at_its_end(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.cx.deactivate_window();
    ui.show(NEW);
    ui.draft("saved");
    assert_eq!(ui.update(|p, _, cx| p.field.read(cx).cursor()), 0);
    ui.cx.update(|w, _| w.activate_window());
    ui.cx.run_until_parked();
    ui.keys("x");
    assert_eq!(ui.text(), "savedx");
}

#[gpui::test]
fn loading_a_draft_without_focus_does_not_keep_drawing(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.update(|p, w, cx| p.show(Some(NEW), w, cx));
    ui.draft("saved");
    assert!(!ui.focused());
    let drawn = ui.draws.get();
    ui.tick(2000);
    assert_eq!(ui.draws.get(), drawn);
    ui.update(|p, w, cx| p.focus_composer(w, cx));
    ui.keys("x");
    assert_eq!(ui.text(), "savedx");
}

#[gpui::test]
fn close_during_load_saves_the_combined_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    ui.draft("old");
    let id = ui.saves(NEW.place(), "old\n\nx");
    assert_eq!(ui.cx.windows().len(), 1);
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn what_comes_back_during_a_load_is_saved_right_after_it(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.keys("b");
    ui.update(|p, w, cx| p.return_text(NEW.place(), "a", w, cx));
    ui.draft("old");
    ui.saves(NEW.place(), "old\n\na\n\nb");
}

#[gpui::test]
fn a_second_close_waits_for_the_same_reply(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    assert!(!ui.cx.simulate_close());
    let save = ui.saves(Place::Thread(ONE), "x");
    assert!(ui.calls.is_empty());
    ui.reply(save, Ok(Reply::Done));
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn a_close_during_save_all_waits_until_the_reason_is_shown(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x escape escape");
    ui.unsent(Place::Thread(ONE), "x");
    ui.update(|p, w, cx| p.save_all(w, cx));
    ui.tick(900);
    assert!(!ui.cx.simulate_close());
    ui.tick(200);
    assert!(ui.update(|p, _, cx| p.refusal(cx).is_some()));
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn restoring_identical_text_leaves_the_caret_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.draft("ab");
    ui.keys("left");
    ui.update(|p, w, cx| p.restore_field(w, cx));
    ui.keys("x");
    assert_eq!(ui.text(), "axb");
}

#[gpui::test]
fn a_caret_put_at_the_start_stays_there(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.draft("saved");
    ui.keys("home");
    ui.cx.deactivate_window();
    ui.cx.update(|w, _| w.activate_window());
    ui.cx.run_until_parked();
    ui.update(|p, w, cx| p.focus_composer(w, cx));
    ui.keys("x");
    assert_eq!(ui.text(), "xsaved");
}

#[gpui::test]
fn two_windows_share_a_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let place = Place::Thread(ONE);
    let said = |ui: &mut Ui<'_>, place, text: &str| {
        let prompt = text.into();
        ui.push(ServerMsg::Draft { place, prompt });
    };
    said(&mut ui, place, "a");
    said(&mut ui, NEW.place(), "elsewhere");
    assert_eq!(ui.text(), "a");
    // The other one sent it.
    said(&mut ui, place, "");
    assert_eq!(ui.text(), "");
    // Both write in the same moment.
    ui.keys("b");
    said(&mut ui, place, "c");
    assert_eq!(ui.text(), "c\n\nb");
    ui.tick(500);
    let id = ui.saves(place, "c\n\nb");
    ui.reply(id, Ok(Reply::Done));
    // Cut off: it wrote, it did not, and it wrote while the person typed here too.
    let mut last = 0;
    for (typed, stored, text) in [
        ("", "d", "d"),
        ("backspace e", "d", "e"),
        ("f", "g", "g\n\nef"),
        ("h", "g\n\nef", "g\n\nefh"),
    ] {
        disconnect(&mut ui);
        if !typed.is_empty() {
            ui.keys(typed);
        }
        reconnect(&mut ui);
        ui.opened(Default::default());
        ui.draft(stored);
        assert_eq!(ui.text(), text);
        ui.tick(500);
        if !typed.is_empty() {
            last = ui.saves(place, text);
        }
    }
    ui.reply(last, Ok(Reply::Done));
    said(&mut ui, place, "newer");
    // It sent what was refused here.
    ui.keys("enter");
    let (id, _) = ui.sent("newer");
    ui.error(id, ErrorCode::Internal);
    said(&mut ui, place, "");
    assert_eq!(ui.text(), "");
    assert!(ui.cx.simulate_close());
}

#[gpui::test]
fn the_answer_to_an_earlier_load_leaves_a_save_alone(cx: &mut TestAppContext) {
    let place = Place::Thread(ONE);
    let mut ui = Ui::new(cx, shell());
    let mut load = || {
        ui.show(Showing::Thread(ONE));
        ui.opened(Default::default());
        let (id, call) = ui.next();
        assert_eq!(call, Call::Draft { place });
        ui.show(NEW);
        ui.draft("");
        id
    };
    let loads = [load(), load()];
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    let (last, _) = ui.next();
    ui.reply(loads[0], Ok(Reply::Draft(Default::default())));
    ui.keys("a");
    ui.tick(500);
    let save = ui.saves(place, "a");
    for load in [loads[1], last] {
        ui.reply(load, Ok(Reply::Draft(Default::default())));
        ui.keys("b");
        ui.tick(500);
        assert!(ui.calls.is_empty());
    }
    ui.reply(save, Ok(Reply::Done));
    ui.saves(place, "abb");
}

#[gpui::test]
fn a_message_replaces_the_draft_whose_save_was_cut_off(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    ui.tick(500);
    ui.saves(Place::Thread(ONE), "a");
    disconnect(&mut ui);
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.keys("enter");
    assert!(matches!(ui.next().1, Call::Draft { .. }));
    let call = ui.next().1;
    assert!(
        matches!(&call, Call::Send { was, .. } if was.text == "a"),
        "{call:?}"
    );
}

#[gpui::test]
fn closing_waits_for_a_text_on_its_way_back(cx: &mut TestAppContext) {
    let request = bc_proto::RequestId::from_u128(1);
    let mut ui = Ui::open(cx, Default::default());
    ui.update(|p, window, cx| p.take_back(ONE, vec![(request, "back".into())], window, cx));
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request
        }
    );
    assert!(!ui.cx.simulate_close());
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(serve(&mut ui), [(Place::Thread(ONE), "back".into())]);
    assert!(ui.cx.windows().is_empty());
}

#[gpui::test]
fn undo_does_not_reach_into_another_thread(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b c");
    std::thread::sleep(STEP);
    ui.keys("ctrl-a backspace");
    ui.show(Showing::Thread(TWO));
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn text_that_comes_in_front_leaves_the_caret_in_its_place(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a b left");
    ui.push(ServerMsg::Draft {
        place: Place::Thread(ONE),
        prompt: "new".into(),
    });
    ui.keys("x");
    assert_eq!(ui.text(), "new\n\naxb");
    let back = |ui: &mut Ui<'_>, text| {
        ui.update(|p, window, cx| p.return_text(Place::Thread(ONE), text, window, cx));
    };
    // Until the window is active again nothing can move the caret.
    ui.cx.deactivate_window();
    back(&mut ui, "1");
    back(&mut ui, "2");
    ui.update(|_, window, _| window.activate_window());
    ui.cx.run_until_parked();
    ui.keys("y");
    assert_eq!(ui.text(), "2\n\n1\n\nnew\n\naxyb");
    // A click moves it as well.
    ui.click("transcript");
    back(&mut ui, "3");
    ui.click("field");
    ui.keys("ctrl-a right");
    back(&mut ui, "4");
    ui.keys("z");
    assert!(ui.text().ends_with("\n\naxybz"), "{:?}", ui.text());
}

#[gpui::test]
fn up_and_down_keep_the_column_after_the_text_changed(cx: &mut TestAppContext) {
    for (keys, text) in [
        ("a b c d shift-enter a b up x", "abxcd\nab"),
        ("a b shift-enter a b c d home right down up x", "axb\nabcd"),
        ("a b c d shift-enter a b c backspace up x", "abxcd\nab"),
        ("a b shift-enter a b c d up home a down x", "aab\naxbcd"),
        // In the font of the tests it is two cells wide.
        ("a b c d shift-enter 𠮷 up x", "abxcd\n𠮷"),
    ] {
        let mut ui = Ui::open(cx, Default::default());
        ui.keys(keys);
        assert_eq!(ui.text(), text, "{keys}");
    }
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::Draft {
        place: Place::Thread(ONE),
        prompt: "abcd\nab".into(),
    });
    ui.keys("up x");
    assert_eq!(ui.text(), "abxcd\nab");
    // So many lines that the last one comes back out of sight.
    let mut ui = Ui::open(cx, Default::default());
    let mut lines = ["abcdefgh"; 13];
    ui.push(ServerMsg::Draft {
        place: Place::Thread(ONE),
        prompt: lines.join("\n").into(),
    });
    ui.keys("ctrl-a ctrl-x ctrl-z up x");
    lines[11] = "abcdefghx";
    assert_eq!(ui.text(), lines.join("\n"));
}

#[gpui::test]
fn another_text_starts_with_the_caret_at_its_end(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    for text in ["ab", "éé"] {
        ui.push(ServerMsg::Draft {
            place: Place::Thread(ONE),
            prompt: text.into(),
        });
        ui.keys("left");
    }
    ui.push(ServerMsg::Draft {
        place: Place::Thread(ONE),
        prompt: "ab".into(),
    });
    ui.keys("x");
    assert_eq!(ui.text(), "abx");
}

#[gpui::test]
fn a_draft_that_is_stored_in_the_end_has_no_fault(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a");
    ui.tick(500);
    let id = ui.saves(Place::Thread(ONE), "a");
    ui.error(id, ErrorCode::Stopping);
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
    sending::disconnect(&mut ui);
    sending::reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    let id = ui.saves(Place::Thread(ONE), "a");
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.fault(), None);
}

#[gpui::test]
fn continuous_typing_saves_every_half_second_across_a_lost_reply(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let here = Place::Thread(ONE);
    let mut text = String::new();
    for step in 1..=40 {
        ui.keys("a");
        text.push('a');
        ui.tick(100);
        if step == 15 {
            ui.saves(here, &text);
            disconnect(&mut ui);
        } else if step == 20 {
            reconnect(&mut ui);
            ui.opened(Default::default());
            ui.draft(&text[..15]);
            let id = ui.saves(here, &text);
            ui.reply(id, Ok(Reply::Done));
        } else if step % 5 == 0 {
            let id = ui.saves(here, &text);
            ui.reply(id, Ok(Reply::Done));
        }
        assert!(ui.calls.is_empty(), "{step}");
    }
    assert_eq!(ui.text(), text);
    ui.tick(2000);
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn typing_past_a_slow_save_does_not_restart_the_wait(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let here = Place::Thread(ONE);
    ui.keys("a");
    ui.tick(500);
    let first = ui.saves(here, "a");
    ui.keys("b");
    ui.tick(500);
    ui.keys("c");
    assert!(ui.calls.is_empty());
    ui.reply(first, Ok(Reply::Done));
    let second = ui.saves(here, "abc");
    ui.reply(second, Ok(Reply::Done));
    ui.keys("d backspace");
    ui.tick(600);
    assert!(ui.calls.is_empty());
}
