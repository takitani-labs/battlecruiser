use super::*;
use crate::widgets::Look;

#[gpui::test]
fn sending_waits_for_acceptance(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    assert!(ui.focused());
    ui.keys("a shift-enter b enter");
    let (id, _) = ui.sent("a\nb");
    ui.keys("enter x backspace");
    ui.tick(5000);
    assert_eq!(ui.text(), "a\nb");
    assert!(ui.calls.is_empty());
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");
    assert!(ui.focused());
    ui.tick(500);
    assert!(ui.calls.is_empty());
}

pub(super) fn disconnect(ui: &mut Ui<'_>) {
    ui.store.update(ui.cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost(String::new()))], cx)
    });
    ui.cx.run_until_parked();
}

pub(super) fn reconnect(ui: &mut Ui<'_>) {
    let (send, rx) = smol::channel::unbounded();
    ui.calls = rx;
    ui.store
        .update(ui.cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    ui.cx.run_until_parked();
    let (id, call) = ui.next();
    assert_eq!(call, Call::Watch);
    ui.reply(id, Ok(Reply::Shell(shell())));
}

#[gpui::test]
fn retries_reuse_the_request_until_an_edit(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    let (_, request) = ui.sent("a");
    disconnect(&mut ui);
    assert_eq!(
        ui.fault().unwrap(),
        "The connection was lost before the daemon answered. Press Enter to send it again. It is never sent twice."
    );
    ui.keys("enter");
    assert_eq!(
        ui.fault().unwrap(),
        "Not sent. There was no connection to the daemon."
    );
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    ui.tick(500);
    assert!(ui.calls.is_empty());
    ui.keys("enter");
    let (id, same) = ui.sent("a");
    assert_eq!(request, same);
    ui.error(id, ErrorCode::Stopping);
    assert_eq!(ui.text(), "a");
    assert_eq!(ui.fault().unwrap(), "Try later.");
    let (save, call) = ui.next();
    assert!(matches!(call, Call::SaveDraft { .. }));
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (id, same) = ui.sent("a");
    assert_eq!(request, same);
    ui.error(id, ErrorCode::Stopping);
    ui.keys("b");
    assert!(ui.fault().is_none());
    ui.click("send");
    let (_, changed) = ui.sent("ab");
    assert_ne!(request, changed);
}

#[gpui::test]
fn a_message_that_was_taken_back_goes_out_as_another_one(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    let (_, request) = ui.sent("a");
    disconnect(&mut ui);
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("enter");
    let (id, same) = ui.sent("a");
    assert_eq!(request, same);
    ui.error(id, ErrorCode::Gone);
    assert_eq!(ui.text(), "a");
    assert_eq!(
        ui.fault().unwrap(),
        "Try later. Press Enter to send it as a new one."
    );
    let id = ui.saves(Place::Thread(ONE), "a");
    ui.reply(id, Ok(Reply::Done));
    ui.keys("enter");
    let (_, other) = ui.sent("a");
    assert_ne!(request, other);
}

#[gpui::test]
fn changed_in_another_window(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    let (id, request) = ui.sent("a");
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    ui.error(id, ErrorCode::OtherAccount);
    assert_eq!(
        ui.fault().unwrap(),
        "This thread now runs on team-max. Send again to use it."
    );
    assert!(matches!(ui.next().1, Call::SaveDraft { .. }));
    let mut codex = shell().accounts.remove(0);
    codex.agent = "Codex".into();
    ui.push(ServerMsg::Account(codex));
    ui.keys("enter");
    let (id, _) = ui.sent("a");
    ui.error(id, ErrorCode::OtherAccount);
    assert_eq!(
        ui.fault().unwrap(),
        "This thread now runs on Claude team-max. Send again to use it."
    );
    ui.keys("enter");
    assert_eq!(
        ui.next().1,
        Call::Send {
            by: None,
            request,
            account: AccountId(2),
            thread: ONE,
            was: "a".into(),
            prompt: "a".into()
        }
    );
}

#[gpui::test]
fn only_the_originating_place_changes(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    let (first, _) = ui.sent("a");
    ui.show(Showing::Thread(TWO));
    ui.opened(Default::default());
    ui.draft("two");
    ui.keys("x");
    ui.error(first, ErrorCode::Stopping);
    assert_eq!(ui.text(), "twox");
    assert!(ui.fault().is_none());
    let save = ui.saves(Place::Thread(ONE), "a");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (second, call) = ui.next();
    assert!(matches!(call, Call::Send { thread: TWO, .. }));
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    assert_eq!(ui.fault().unwrap(), "Try later.");
    assert_eq!(ui.text(), "a");
    ui.reply(second, Ok(Reply::Done));
    assert_eq!(ui.text(), "a");
    ui.keys("enter");
    ui.sent("a");
}

#[gpui::test]
fn drafts_load_late_and_save_after_a_pause_or_when_leaving(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.keys("a");
    ui.draft("old");
    assert_eq!(ui.text(), "old\n\na");
    ui.tick(499);
    ui.keys("b");
    assert!(ui.calls.is_empty());
    ui.tick(1);
    let id = ui.saves(NEW.place(), "old\n\nab");
    ui.reply(id, Ok(Reply::Done));
    ui.keys("ctrl-a backspace");
    ui.show(Showing::Thread(ONE));
    let id = ui.saves(NEW.place(), "");
    ui.reply(id, Ok(Reply::Done));
    ui.opened(Default::default());
    ui.draft("saved");
    ui.tick(1000);
    assert!(ui.calls.is_empty());
    ui.keys("x");
    assert!(!ui.cx.simulate_close());
    ui.saves(Place::Thread(ONE), "savedx");
}

#[gpui::test]
fn offline_open_loads_on_reconnect_even_if_edited(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    disconnect(&mut ui);
    ui.show(NEW);
    reconnect(&mut ui);
    ui.draft("saved");
    assert_eq!(ui.text(), "saved");
    disconnect(&mut ui);
    ui.show(Showing::Thread(ONE));
    ui.keys("z");
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("");
    ui.saves(Place::Thread(ONE), "z");
    assert!(ui.calls.is_empty());
    assert_eq!(ui.text(), "z");
}

#[gpui::test]
fn typing_and_pasting_from_the_transcript(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.click("transcript");
    assert!(!ui.focused());
    ui.keys("up down pageup pagedown home end ctrl-c enter");
    assert!(!ui.focused());
    ui.keys("a");
    assert!(ui.focused());
    assert_eq!(ui.text(), "a");
    ui.click("transcript");
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("é\nline".into()));
    ui.keys("ctrl-v");
    assert_eq!(ui.text(), "aé\nline");
    assert!(ui.focused());
    ui.keys("ctrl-a");
    ui.cx
        .write_to_clipboard(ClipboardItem::new_image(&Image::empty()));
    ui.keys("ctrl-v");
    assert_eq!(ui.fault().unwrap(), "The picture is empty. Copy it again.");
    assert_eq!(ui.text().trim_end(), "aé\nline");
    ui.keys("b");
    assert_eq!(ui.text(), "aé\nline b");
    assert!(ui.fault().is_some());
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("c".into()));
    ui.keys("ctrl-v");
    assert_eq!(ui.text(), "aé\nline bc");
    assert!(ui.fault().is_none());
}

#[gpui::test]
fn large_paste_is_kept_but_cannot_be_sent(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let pasted = format!("{}\n", "a".repeat(128)).repeat(10500);
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string(pasted.clone()));
    ui.keys("ctrl-v enter");
    assert_eq!(ui.text(), pasted);
    assert_eq!(
        ui.fault().unwrap(),
        "This text is too long to send (1.3 MB). Put it in a file and name the file."
    );
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn input_method_gets_enter_and_escape_first(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            activity: Activity::Working,
            ..Live::default()
        }),
    );
    ui.keys("x");
    ui.update(|p, w, cx| {
        p.field.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "字", None, w, cx);
        })
    });
    ui.keys("enter");
    assert!(ui.calls.is_empty());
    assert!(ui.update(|p, w, cx| message::composing(&p.field, w, cx)));
    ui.keys("escape");
    assert!(!ui.update(|p, w, cx| message::composing(&p.field, w, cx)));
    assert!(ui.calls.is_empty());
    ui.keys("enter");
    ui.sent("x");
}

#[gpui::test]
fn identical_text_keeps_the_request_and_a_saved_draft_stays_clean(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("saved");
    ui.keys("enter");
    let (id, first) = ui.sent("saved");
    ui.error(id, ErrorCode::Stopping);
    ui.tick(500);
    assert!(ui.calls.is_empty());
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("saved".into()));
    ui.keys("ctrl-a ctrl-v enter");
    let (id, next) = ui.sent("saved");
    assert_eq!(first, next);
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.fault().is_none());
    ui.keys("s a v e d enter");
    assert_ne!(ui.sent("saved").1, first);
}

#[gpui::test]
fn a_lost_reply_does_not_recreate_an_accepted_draft(cx: &mut TestAppContext) {
    for stored in ["", "a"] {
        let mut ui = Ui::open(cx, Default::default());
        if !stored.is_empty() {
            ui.keys(stored);
            ui.tick(500);
            let id = ui.saves(Place::Thread(ONE), stored);
            ui.reply(id, Ok(Reply::Done));
        }
        let text = format!("{stored}x");
        ui.keys("x enter");
        let (_, request) = ui.sent(&text);
        disconnect(&mut ui);
        reconnect(&mut ui);
        ui.opened(Default::default());
        ui.draft("");
        ui.tick(1000);
        assert_eq!(ui.text(), text);
        assert!(ui.calls.is_empty());
        ui.keys("enter");
        let (id, retry) = ui.sent(&text);
        assert_eq!(request, retry);
        ui.reply(id, Ok(Reply::Done));
        ui.tick(1000);
        assert_eq!(ui.text(), "");
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn a_message_without_an_answer_stays_below_what_another_window_writes(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("x enter");
    ui.sent("x");
    disconnect(&mut ui);
    reconnect(&mut ui);
    ui.opened(Default::default());
    ui.draft("y");
    assert_eq!(ui.text(), "y\n\nx");
}

/// It takes the stored draft with it.
#[gpui::test]
fn the_draft_tells_whether_a_message_arrived(cx: &mut TestAppContext) {
    // What the daemon has when the connection is back, and what another window makes of it.
    for (found, later) in [("x", "xy"), ("x", ""), ("", "y")] {
        let mut ui = Ui::open(cx, Default::default());
        ui.keys("x");
        ui.tick(500);
        let id = ui.saves(Place::Thread(ONE), "x");
        ui.reply(id, Ok(Reply::Done));
        ui.keys("enter");
        ui.sent("x");
        disconnect(&mut ui);
        reconnect(&mut ui);
        ui.opened(Default::default());
        ui.draft(found);
        assert_eq!(ui.text(), found);
        assert_eq!(ui.fault().is_some(), found == "x");
        ui.push(ServerMsg::Draft {
            place: Place::Thread(ONE),
            prompt: later.into(),
        });
        ui.tick(500);
        assert_eq!((ui.text().as_str(), ui.fault()), (later, None));
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn transcript_actions_leave_or_open_the_picker(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.click("transcript");
    ui.update(|p, _, cx| {
        p.transcript
            .update(cx, |_, cx| cx.emit(TranscriptEvent::Leave))
    });
    assert!(ui.focused());
    ui.click("transcript");
    ui.update(|p, _, cx| {
        p.transcript
            .update(cx, |_, cx| cx.emit(TranscriptEvent::PickAccount))
    });
    assert_eq!(
        ui.update(|p, _, _| p.menu.as_ref().unwrap().what),
        Setting::Account
    );
    ui.keys("escape");
    assert!(ui.focused());
}

#[gpui::test]
fn the_ends_of_the_text_and_redo_have_their_keys(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("o n e shift-enter t w o ctrl-home < ctrl-end >");
    assert_eq!(ui.text(), "<one\ntwo>");
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "");
    ui.keys("ctrl-shift-z");
    assert_eq!(ui.text(), "<one\ntwo>");
    ui.keys("ctrl-shift-home backspace");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn send_stands_out_only_when_it_has_something_to_send(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let look = |ui: &mut Ui| ui.update(|p, _, _| p.send_look());
    assert_eq!(look(&mut ui), Look::Off);
    ui.keys("space");
    assert_eq!(look(&mut ui), Look::Off);
    ui.keys("a");
    assert_eq!(look(&mut ui), Look::Primary);
    ui.keys("backspace");
    assert_eq!(look(&mut ui), Look::Off);
    ui.paste_picture(1, "ctrl-v");
    assert_eq!(look(&mut ui), Look::Primary);
}

#[gpui::test]
fn send_is_quiet_while_a_message_is_on_its_way(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a enter");
    let (id, _) = ui.sent("a");
    assert_eq!(ui.text(), "a");
    assert_eq!(ui.update(|p, _, _| p.send_look()), Look::Off);
    ui.error(id, ErrorCode::Busy);
    assert_eq!(ui.update(|p, _, _| p.send_look()), Look::Primary);
}
