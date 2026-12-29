use super::pictures::{prompt, shown};
use super::*;
use crate::widgets::Look;
use bc_proto::{Feature, TranslationFlags};

const TRANSLATE: &str = "translate";

impl Ui<'_> {
    fn asks_translate(&mut self, expected: &str) -> u64 {
        loop {
            let (id, call) = self.next();
            if !matches!(call, Call::SaveDraft { .. }) {
                assert_eq!(
                    call,
                    Call::Translate {
                        text: expected.into()
                    }
                );
                return id;
            }
        }
    }
}

#[gpui::test]
fn shortcut_translates_in_place_without_sending_and_button_cancels(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("arruma esse bug");
    ui.keys("ctrl-shift-k");
    let call = ui.asks_translate("arruma esse bug");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Off);
    ui.reply(call, Ok(Reply::Translated("fix this bug".into())));
    assert_eq!(ui.text(), "fix this bug");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Primary);
    ui.keys("enter");
    let (sent, _) = ui.sent("fix this bug");
    ui.reply(sent, Ok(Reply::Done));

    // Clicking the button while translating cancels it.
    ui.cx.simulate_input("outra frase");
    ui.keys("ctrl-shift-k");
    let _call = ui.asks_translate("outra frase");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Off);
    ui.click(TRANSLATE);
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Primary);
}

#[gpui::test]
fn empty_and_unchanged_translations_give_feedback(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-k");
    assert_eq!(
        ui.update(|pane, _, _| pane.current().and_then(|s| s.draft.error.clone())),
        Some("Write something to translate first.".into())
    );
    ui.cx.simulate_input("already in English");
    assert_eq!(
        ui.update(|pane, _, _| pane.current().and_then(|s| s.draft.error.clone())),
        None
    );
    ui.keys("ctrl-shift-k");
    let call = ui.asks_translate("already in English");
    ui.reply(call, Ok(Reply::Translated("already in English".into())));
    assert_eq!(
        ui.update(|pane, _, _| pane.current().and_then(|s| s.draft.error.clone())),
        Some("Prompt did not change (it may already be in the target language).".into())
    );
}

#[gpui::test]
#[cfg_attr(target_os = "macos", ignore = "the system draws the menu")]
fn button_menu_toggles_dictation_and_send_modes(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.click(TRANSLATE);
    // First item is disabled (empty draft); down x2 picks Auto-translate dictation.
    ui.keys("down down enter");
    let (id, call) = ui.next();
    assert_eq!(call, Call::Translation);
    ui.reply(
        id,
        Ok(Reply::Translation {
            translation: bc_proto::Translation::default(),
            models: vec![],
        }),
    );
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::TranslateWith(bc_proto::Translation {
            on_dictation: true,
            ..Default::default()
        })
    );
    ui.reply(id, Ok(Reply::Done));

    ui.click(TRANSLATE);
    // Down x3 picks Auto-translate on send.
    ui.keys("down down down enter");
    let (id, call) = ui.next();
    assert_eq!(call, Call::Translation);
    ui.reply(
        id,
        Ok(Reply::Translation {
            translation: bc_proto::Translation {
                on_dictation: true,
                ..Default::default()
            },
            models: vec![],
        }),
    );
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::TranslateWith(bc_proto::Translation {
            on_dictation: true,
            on_send: true,
            ..Default::default()
        })
    );
    ui.reply(id, Ok(Reply::Done));
}

#[gpui::test]
fn escape_cancels_in_flight_translation_and_keeps_original(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::TranslationFlags(TranslationFlags {
        on_dictation: false,
        on_send: true,
    }));
    ui.cx.simulate_input("arruma esse bug");
    ui.keys("enter");
    let call = ui.asks_translate("arruma esse bug");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Off);
    ui.keys("escape");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Primary);
    // Late answer after cancel is ignored.
    ui.reply(call, Ok(Reply::Translated("fix this bug".into())));
    assert_eq!(ui.text(), "arruma esse bug");
}

#[gpui::test]
fn auto_translate_on_send_translates_then_sends(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::TranslationFlags(TranslationFlags {
        on_dictation: false,
        on_send: true,
    }));
    ui.cx.simulate_input("arruma isso");
    ui.keys("enter");
    let call = ui.asks_translate("arruma isso");
    ui.reply(call, Ok(Reply::Translated("fix this".into())));
    ui.sent("fix this");
}

#[gpui::test]
fn dictated_and_already_translated_text_is_not_translated_again_on_send(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::TranslationFlags(TranslationFlags {
        on_dictation: true,
        on_send: true,
    }));
    ui.keys("ctrl-shift-h");
    let listen = loop {
        let (id, call) = ui.next();
        if call == Call::Listen {
            break id;
        }
    };
    ui.reply(listen, Ok(Reply::Done));
    let hear = loop {
        let (id, call) = ui.next();
        if call == Call::Hear {
            break id;
        }
    };
    ui.keys("ctrl-shift-h");
    let _ = ui.next();
    let words = Reply::Heard {
        text: "fix the build".into(),
        translated: Some(Ok(())),
    };
    ui.reply(hear, Ok(words));
    assert_eq!(ui.text(), "fix the build ");
    // Sending immediately skips Call::Translate.
    ui.keys("enter");
    ui.sent("fix the build ");
}

#[gpui::test]
fn turning_off_feature_hides_button_and_disables_auto_send(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::TranslationFlags(TranslationFlags {
        on_dictation: false,
        on_send: true,
    }));
    ui.push(ServerMsg::Off([Feature::Translate].into()));
    assert!(ui.cx.debug_bounds(TRANSLATE).is_none());
    ui.cx.simulate_input("fica em pt");
    ui.keys("enter");
    ui.sent("fica em pt");
}

const HERE: Place = Place::Thread(ONE);
const TYPED: &str = "arruma o bug da tela de login";
const FIXED: &str = "fix the bug on the login screen";

impl Ui<'_> {
    /// By Enter, or in place.
    fn translates(&mut self, by_enter: bool, text: &str) -> u64 {
        self.push(ServerMsg::TranslationFlags(TranslationFlags {
            on_dictation: false,
            on_send: by_enter,
        }));
        self.keys(if by_enter { "enter" } else { "ctrl-shift-k" });
        self.asks_translate(text)
    }

    fn translated(&mut self, call: u64, text: &str) {
        self.reply(call, Ok(Reply::Translated(text.into())));
    }
}

#[gpui::test]
fn a_translation_is_an_edit_that_undo_takes_back_and_what_it_replaces_is_kept(
    cx: &mut TestAppContext,
) {
    // The field makes one step of the translation and the typing when it comes at once.
    for wait in [Duration::ZERO, STEP] {
        let mut ui = Ui::open(cx, Default::default());
        ui.cx.simulate_input(TYPED);
        let call = ui.translates(false, TYPED);
        std::thread::sleep(wait);
        ui.translated(call, FIXED);
        assert_eq!(ui.text(), FIXED);
        ui.kept(HERE, TYPED);
        let save = ui.saves(HERE, FIXED);
        ui.reply(save, Ok(Reply::Done));
        ui.keys("ctrl-z");
        assert_eq!(ui.text(), TYPED);
        ui.kept(HERE, FIXED);
        assert!(ui.calls.is_empty());
        ui.tick(500);
        ui.save(HERE, FIXED.into(), TYPED.into());
    }
}

#[gpui::test]
fn undo_saves_the_words_typed_just_before_a_quick_translation(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("oi");
    let call = ui.translates(false, "oi");
    ui.translated(call, "hi");
    let save = ui.saves(HERE, "hi");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "oi");
    ui.tick(500);
    ui.save(HERE, "hi".into(), "oi".into());
}

#[gpui::test]
fn a_translation_in_its_own_undo_step_keeps_redo_and_earlier_edits(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("oi");
    let call = ui.translates(false, "oi");
    std::thread::sleep(STEP);
    ui.translated(call, "hi");
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "oi");
    ui.keys("ctrl-shift-z");
    assert_eq!(ui.text(), "hi");
    ui.keys("ctrl-z ctrl-z");
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn undo_after_recalling_a_sent_translation_does_not_restore_its_source(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("oi");
    let call = ui.translates(false, "oi");
    ui.translated(call, "hi");
    let save = ui.saves(HERE, "hi");
    ui.reply(save, Ok(Reply::Done));
    ui.keys("enter");
    let (send, _) = ui.sent("hi");
    ui.reply(send, Ok(Reply::Done));
    ui.keys("up");
    ui.sent_before(&["hi"]);
    assert_eq!(ui.text(), "hi");
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "hi");
}

#[gpui::test]
fn only_manual_translation_follows_the_same_text_to_a_different_picture(cx: &mut TestAppContext) {
    for by_enter in [false, true] {
        let mut ui = Ui::open(cx, Default::default());
        ui.news(prompt("same text", &[1]));
        assert!(matches!(ui.next().1, Call::Picture { .. }));
        let call = ui.translates(by_enter, "same text");
        ui.keys("up up");
        ui.earlier(HERE, None, vec![prompt("same text", &[2])], None);
        assert!(matches!(ui.next().1, Call::Picture { .. }));
        assert_eq!(ui.tiles(), shown([2]));
        ui.translated(call, "translated");
        assert!(!ui.sending());
        assert_eq!(ui.tiles(), shown([2]));
        if by_enter {
            assert_eq!(ui.fault().as_deref(), Some(message::CHANGED));
            assert_eq!(ui.text(), "same text");
            assert!(ui.calls.is_empty());
        } else {
            assert_eq!(ui.text(), "translated");
        }
    }
}

#[gpui::test]
fn translations_leave_marked_text_in_the_field(cx: &mut TestAppContext) {
    for by_enter in [true, false] {
        let mut ui = Ui::open(cx, Default::default());
        ui.cx.simulate_input("ma");
        let call = ui.translates(by_enter, "ma");
        ui.update(|p, w, cx| {
            p.field.update(cx, |field, cx| {
                field.replace_and_mark_text_in_range(None, "~", None, w, cx);
            });
        });
        assert_eq!(ui.text(), "ma~");
        ui.translated(call, "bad");
        assert_eq!(ui.text(), "ma~");
        assert!(ui.update(|p, w, cx| message::composing(&p.field, w, cx)));
        assert!(!ui.sending());
        let why = if by_enter {
            message::CHANGED
        } else {
            "The text changed before it was translated. Translate it again."
        };
        assert_eq!(ui.fault().as_deref(), Some(why));
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn undo_leaves_a_translated_message_waiting_for_a_picture_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    ui.keep(1);
    ui.cx.simulate_input("oi");
    let call = ui.translates(true, "[Image #1] oi");
    ui.translated(call, "[Image #1] hi");
    assert!(ui.sending());
    ui.keys("ctrl-z");
    assert_eq!(ui.text(), "[Image #1] hi");
    assert!(ui.sending());
}

#[gpui::test]
fn waiting_for_a_picture_elsewhere_keeps_the_visible_draft_timer(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.paste_picture(1, "ctrl-v");
    ui.keep(1);
    ui.cx.simulate_input("oi");
    let call = ui.translates(true, "[Image #1] oi");
    ui.show(Showing::Thread(TWO));
    let save = ui.saves(HERE, "[Image #1] oi");
    ui.reply(save, Ok(Reply::Done));
    ui.opened(Default::default());
    ui.draft("");
    ui.cx.simulate_input("other");
    ui.translated(call, "[Image #1] hi");
    ui.saves(HERE, "[Image #1] hi");
    assert_eq!(ui.text(), "other");
    ui.tick(500);
    assert!(!ui.calls.is_empty(), "the visible draft was never saved");
    ui.saves(Place::Thread(TWO), "other");
}

#[gpui::test]
fn a_late_translation_leaves_focus_and_the_open_menu_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("oi");
    let call = ui.translates(true, "oi");
    ui.keys("ctrl-shift-m");
    assert!(!ui.focused());
    assert!(ui.update(|p, _, _| p.menu.is_some()));
    ui.translated(call, "hi");
    ui.sent("hi");
    assert!(!ui.focused());
    assert!(ui.update(|p, _, _| p.menu.is_some()));
}

#[gpui::test]
fn enter_explains_when_another_thread_is_translating(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.news("oi".into());
    ui.translates(true, "oi");
    ui.show(Showing::Thread(TWO));
    ui.opened(Default::default());
    ui.draft("other");
    while !ui.calls.is_empty() {
        next_call(&ui.calls);
    }
    ui.keys("enter");
    assert_eq!(
        ui.fault().as_deref(),
        Some("Wait for the translation in the other thread to finish.")
    );
    assert_eq!(ui.text(), "other");
    assert!(!ui.sending());
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn what_is_written_meanwhile_stays_and_nothing_goes_out_without_it(cx: &mut TestAppContext) {
    for by_enter in [false, true] {
        let mut ui = Ui::open(cx, Default::default());
        ui.cx.simulate_input("arruma isso");
        let call = ui.translates(by_enter, "arruma isso");
        ui.cx.simulate_input(" e aquilo");
        ui.translated(call, "fix this");
        assert_eq!(ui.text(), "arruma isso e aquilo");
        let why = ui.fault().unwrap();
        assert_eq!(why == message::CHANGED, by_enter, "{why}");
        while !ui.calls.is_empty() {
            let call = next_call(&ui.calls).1;
            assert!(matches!(call, Call::SaveDraft { .. }), "{call:?}");
        }
        ui.keys("enter");
        assert_eq!(ui.sending(), !by_enter);
    }
}

#[gpui::test]
fn an_old_message_is_translated_without_what_was_being_written(cx: &mut TestAppContext) {
    // One that is in the language already comes back as it was.
    for translation in ["new", "old"] {
        let mut ui = Ui::open(cx, Default::default());
        ui.news("own".into());
        ui.keys("up");
        let (id, _) = ui.next();
        let sent = bc_proto::Sent {
            prompts: vec!["old".into()],
            more: None,
        };
        ui.reply(id, Ok(Reply::Sent(sent)));
        let call = ui.translates(true, "old");
        ui.translated(call, translation);
        let send = loop {
            let (id, call) = ui.next();
            if let Call::Send { prompt, .. } = call {
                assert_eq!(prompt.text, translation);
                break id;
            }
        };
        ui.reply(send, Ok(Reply::Done));
        assert_eq!(ui.text(), "own");
    }
}

#[gpui::test]
fn a_translation_finds_its_draft_from_another_thread(cx: &mut TestAppContext) {
    for by_enter in [false, true] {
        let mut ui = Ui::open(cx, Default::default());
        ui.cx.simulate_input(TYPED);
        ui.tick(500);
        let save = ui.saves(HERE, TYPED);
        ui.reply(save, Ok(Reply::Done));
        let call = ui.translates(by_enter, TYPED);
        ui.show(Showing::Thread(TWO));
        ui.push(ServerMsg::Draft {
            place: HERE,
            prompt: TYPED.into(),
        });
        while !ui.calls.is_empty() {
            next_call(&ui.calls);
        }
        ui.translated(call, FIXED);
        ui.unsent(HERE, TYPED);
        let (_, call) = ui.next();
        let Call::SaveDraft { place, was, prompt } = call else {
            panic!("{call:?}")
        };
        assert_eq!((place, was, prompt), (HERE, TYPED.into(), FIXED.into()));
        if by_enter {
            let (_, call) = ui.next();
            let Call::Send { was, prompt, .. } = call else {
                panic!("{call:?}")
            };
            assert_eq!((was, prompt), (FIXED.into(), FIXED.into()));
        }
        assert!(ui.calls.is_empty());
        assert_eq!(ui.text(), "");
    }
}
