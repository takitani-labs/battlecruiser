//! Translating a prompt in place or right before sending.

use super::{Pane, PaneEvent};
use crate::features;
use crate::keys;
use crate::store::{Answered, CallFailed};
use crate::theme::Themed as _;
use crate::widgets::{Look, action, beside_menu, icon, open_menu};
use bc_proto::{Call, Config, ErrorCode, Feature, Place, Reply};
use gpui::{
    App, ClickEvent, Context, Div, Focusable as _, InteractiveElement as _, MouseButton,
    ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _, Task, Window,
    prelude::FluentBuilder as _, px,
};
use gpui_component::native_menu::NativeMenu;
use gpui_component::tooltip::Tooltip;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TranslationMode {
    Dictation,
    Send,
}

pub(super) struct Translating {
    place: Place,
    /// When `Some`, the draft is sent right after translation finishes.
    then_send: Option<Config>,
    _task: Task<()>,
}

impl Pane {
    pub(super) fn translates_here(&self) -> bool {
        let place = self.translation.as_ref().map(|t| t.place);
        place.is_some() && place == self.place()
    }

    /// Whether Escape cancelled an in-flight translation.
    pub(super) fn leaves_translation(&mut self, cx: &mut Context<Self>) -> bool {
        let here = self.translates_here();
        if here {
            self.translation = None;
            keys::stepped(cx);
            cx.notify();
        }
        here
    }

    /// Translates the current draft in place, or cancels if one is already running here.
    pub fn translate_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.translates_here() {
            self.translation = None;
            return cx.notify();
        }
        let Some(place) = self.place() else { return };
        if !self.store.read(cx).has(Feature::Translate) {
            return;
        }
        if self.translation.is_some() {
            self.local.entry(place).or_default().draft.error =
                Some("Wait for the translation in the other thread to finish.".into());
            return cx.notify();
        }
        let locked = |local: &super::Local| local.draft.locked();
        if self.current().is_some_and(locked) {
            self.local.entry(place).or_default().draft.error =
                Some("Wait for this message to finish sending.".into());
            return cx.notify();
        }
        let text = self.field.read(cx).text().to_string();
        if text.trim().is_empty() {
            self.local.entry(place).or_default().draft.error =
                Some("Write something to translate first.".into());
            return cx.notify();
        }
        self.focus_composer(window, cx);
        self.begin_translation(place, text, None, window, cx);
    }

    /// Toggles automatic translation on dictation or on send without opening Settings.
    pub(crate) fn toggle_translation(
        &mut self,
        mode: TranslationMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.store.read(cx).has(Feature::Translate) || self.translation_toggle.is_some() {
            return;
        }
        let place = self.place();
        if let Some(place) = place {
            self.local.entry(place).or_default().draft.error = None;
        }
        let fetch = self.call(Call::Translation, cx);
        let task = cx.spawn_in(window, async move |this, cx| {
            let reply = fetch.await;
            let save = match reply {
                Ok(Reply::Translation {
                    mut translation, ..
                }) => {
                    match mode {
                        TranslationMode::Dictation => {
                            translation.on_dictation = !translation.on_dictation;
                        }
                        TranslationMode::Send => {
                            translation.on_send = !translation.on_send;
                        }
                    }
                    let call = this
                        .update(cx, |this, cx| {
                            this.call(Call::TranslateWith(translation), cx)
                        })
                        .ok();
                    match call {
                        Some(answer) => Some(answer.await),
                        None => return,
                    }
                }
                Err(why) => Some(Err(why)),
                Ok(_) => Some(Err(CallFailed::Unanswered)),
            };
            let _ = this.update(cx, |this, cx| {
                this.translation_toggle = None;
                if let Some(Err(why)) = save
                    && this.store.read(cx).has(Feature::Translate)
                    && let Some(place) = place
                {
                    this.local.entry(place).or_default().draft.error = Some(why.to_string());
                }
                cx.notify();
            });
        });
        self.translation_toggle = Some(task);
        cx.notify();
    }

    /// Starts translating before send when auto-translate on send is enabled and the draft has not already been
    /// translated. Returns `true` when it took over `send`.
    pub(super) fn translate_for_send(
        &mut self,
        place: Place,
        config: Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let store = self.store.read(cx);
        if !store.has(Feature::Translate) || !store.translation().on_send {
            return false;
        }
        if self.translation.is_some() {
            return true;
        }
        let text = self.field.read(cx).text().to_string();
        if text.trim().is_empty() {
            return false;
        }
        if self.local.get(&place).and_then(|l| l.translated.as_deref()) == Some(text.as_str()) {
            return false;
        }
        self.begin_translation(place, text, Some(config), window, cx);
        true
    }

    fn begin_translation(
        &mut self,
        place: Place,
        text: String,
        then_send: Option<Config>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.local.entry(place).or_default().draft.error = None;
        let original = text.clone();
        let answer = self.call(Call::Translate { text }, cx);
        let _task = cx.spawn_in(window, async move |this, cx| {
            let reply = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let send = this.translation.take().and_then(|t| t.then_send);
                this.translated(place, &original, reply, send, window, cx);
                cx.notify();
            });
        });
        self.translation = Some(Translating {
            place,
            then_send,
            _task,
        });
        cx.notify();
    }

    fn translated(
        &mut self,
        place: Place,
        original: &str,
        reply: Answered,
        then_send: Option<Config>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why = match reply {
            Ok(Reply::Translated(text)) => {
                let unchanged = then_send.is_none() && text.trim() == original.trim();
                self.put_in(place, |draft| draft.edit(text.as_str().into()), window, cx);
                self.local.entry(place).or_default().translated = Some(text);
                if unchanged {
                    self.local.entry(place).or_default().draft.error = Some(
                        "Prompt did not change (it may already be in the target language).".into(),
                    );
                }
                if let Some(config) = then_send {
                    self.send_after_translate(place, config, window, cx);
                }
                return;
            }
            Err(CallFailed::Refused(error)) if error.code == ErrorCode::NotFound => {
                self.local.entry(place).or_default().draft.error = Some(error.message);
                return cx.emit(PaneEvent::ChooseTranslator);
            }
            Err(_) if !self.store.read(cx).has(Feature::Translate) => return,
            Err(why) => why.to_string(),
            Ok(_) => "Translation failed. Try again.".into(),
        };
        self.local.entry(place).or_default().draft.error = Some(why);
    }

    fn translation_menu(&self, cx: &App) -> NativeMenu {
        let store = self.store.read(cx);
        let flags = store.translation();
        let key = crate::shortcuts::key_of(crate::shortcuts::Command::Translate, cx);
        let empty = self.field.read(cx).value().trim().is_empty();
        let busy = self.translation.is_some();
        let locked = self.current().is_some_and(|local| local.draft.locked());
        let about = features::about(Feature::Translate);
        NativeMenu::new()
            .menu_with_disabled(
                format!("Translate draft now ({key})"),
                empty || busy || locked,
                Box::new(keys::Translate),
            )
            .separator()
            .menu_with_check(
                "Auto-translate dictation",
                flags.on_dictation,
                Box::new(keys::ToggleTranslateDictation),
            )
            .menu_with_check(
                "Auto-translate on send",
                flags.on_send,
                Box::new(keys::ToggleTranslateOnSend),
            )
            .separator()
            .menu("Translation settings", Box::new(keys::ShowTranslation))
            .menu(
                format!("Turn off {}", about.name),
                Box::new(keys::TurnOff(Feature::Translate)),
            )
            .separator()
            .menu("Features", Box::new(keys::ShowFeatures))
    }

    pub(super) fn translator(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let store = self.store.read(cx);
        if !store.has(Feature::Translate) {
            return None;
        }
        let p = cx.palette();
        let flags = store.translation();
        let busy = self.translation.is_some();
        let here = self.translates_here();
        let label = if here {
            "Translating"
        } else if busy {
            "Translating in another thread"
        } else {
            ""
        };
        let key = crate::shortcuts::key_of(crate::shortcuts::Command::Translate, cx);
        let (ink, hint): (gpui::Hsla, gpui::SharedString) =
            match (here, busy, flags.on_dictation, flags.on_send) {
                (true, _, _, _) => (p.text_3, "Cancel translation, Esc".into()),
                (false, true, _, _) => (p.text_3, "Translating in another thread".into()),
                (false, false, true, true) => (
                    p.link,
                    format!("Translation: dictation and send on, {key}").into(),
                ),
                (false, false, false, true) => {
                    (p.link, format!("Translation: on send, {key}").into())
                }
                (false, false, true, false) => {
                    (p.link, format!("Translation: dictation, {key}").into())
                }
                (false, false, false, false) => {
                    (p.text_2, format!("Translation: manual only, {key}").into())
                }
            };
        let look = if busy { Look::Secondary } else { Look::Ghost };
        let about = features::about(Feature::Translate);
        let button = action("translate", look, cx)
            .debug_selector(|| "translate".into())
            .px(px(8.))
            .child(icon(about.icon, 16., ink))
            .when(!label.is_empty(), |d| d.child(label))
            .tooltip(beside_menu(move |window, cx| {
                Tooltip::new(hint.clone()).build(window, cx)
            }))
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                if this.translates_here() {
                    this.translate_draft(window, cx);
                } else {
                    let focus = window
                        .focused(cx)
                        .unwrap_or_else(|| this.field.focus_handle(cx));
                    open_menu(
                        this.translation_menu(cx),
                        &focus,
                        click.position(),
                        window,
                        cx,
                    );
                }
            }));
        Some(button.on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                let focus = window
                    .focused(cx)
                    .unwrap_or_else(|| this.field.focus_handle(cx));
                open_menu(
                    this.translation_menu(cx),
                    &focus,
                    event.position,
                    window,
                    cx,
                );
            }),
        ))
    }
}
