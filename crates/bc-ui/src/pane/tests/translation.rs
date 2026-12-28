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
fn shortcut_and_click_translate_in_place_without_sending(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.cx.simulate_input("arruma esse bug");
    ui.click(TRANSLATE);
    let call = ui.asks_translate("arruma esse bug");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Off);
    ui.reply(call, Ok(Reply::Translated("fix this bug".into())));
    assert_eq!(ui.text(), "fix this bug");
    assert_eq!(ui.update(|pane, _, _| pane.send_look()), Look::Primary);
    ui.keys("enter");
    ui.sent("fix this bug");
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
    ui.reply(hear, Ok(Reply::Heard("fix the build".into())));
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
