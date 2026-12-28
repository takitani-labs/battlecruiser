//! Translating a prompt in place or right before sending.

use super::{Pane, PaneEvent};
use crate::features;
use crate::keys;
use crate::store::{Answered, CallFailed};
use crate::theme::Themed as _;
use crate::widgets::{Look, action, beside_menu, icon, open_menu};
use bc_proto::{Call, Config, ErrorCode, Feature, Place, Reply};
use gpui::{
    Context, Div, InteractiveElement as _, MouseButton, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, prelude::FluentBuilder as _, px,
};
use gpui_component::native_menu::NativeMenu;
use gpui_component::tooltip::Tooltip;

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
        if self.translation.is_some() {
            return;
        }
        let Some(place) = self.place() else { return };
        if !self.store.read(cx).has(Feature::Translate) {
            return;
        }
        let locked = |local: &super::Local| local.draft.locked();
        if self.current().is_some_and(locked) {
            return;
        }
        let text = self.field.read(cx).text().to_string();
        if text.trim().is_empty() {
            return;
        }
        self.focus_composer(window, cx);
        self.begin_translation(place, text, None, window, cx);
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
        let answer = self.call(Call::Translate { text }, cx);
        let _task = cx.spawn_in(window, async move |this, cx| {
            let reply = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let send = this.translation.take().and_then(|t| t.then_send);
                this.translated(place, reply, send, window, cx);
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
        reply: Answered,
        then_send: Option<Config>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let why = match reply {
            Ok(Reply::Translated(text)) => {
                self.put_in(place, |draft| draft.edit(text.as_str().into()), window, cx);
                self.local.entry(place).or_default().translated = Some(text);
                if let Some(config) = then_send {
                    self.send_after_translate(place, config, window, cx);
                }
                return;
            }
            Err(CallFailed::Refused(error)) if error.code == ErrorCode::NotFound => {
                return cx.emit(PaneEvent::ChooseTranslator);
            }
            Err(_) if !self.store.read(cx).has(Feature::Translate) => return,
            Err(why) => why.to_string(),
            Ok(_) => return,
        };
        self.local.entry(place).or_default().draft.error = Some(why);
    }

    pub(super) fn translator(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let store = self.store.read(cx);
        if !store.has(Feature::Translate) {
            return None;
        }
        let p = cx.palette();
        let auto = store.translation().on_send;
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
        let (ink, hint): (gpui::Hsla, gpui::SharedString) = match (here, busy, auto) {
            (true, _, _) => (p.text_3, "Cancel translation, Esc".into()),
            (false, true, _) => (p.text_3, "Translating in another thread".into()),
            (false, false, true) => (
                p.link,
                format!("Translate draft (auto-translate on send is on), {key}").into(),
            ),
            (false, false, false) => (p.text_2, format!("Translate draft, {key}").into()),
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
            .on_click(cx.listener(|this, _, window, cx| this.translate_draft(window, cx)));
        Some(
            button.on_mouse_down(MouseButton::Right, move |event, w, cx| {
                let menu = NativeMenu::new()
                    .menu("Translation settings", Box::new(keys::ShowTranslation))
                    .menu(
                        format!("Turn off {}", about.name),
                        Box::new(keys::TurnOff(Feature::Translate)),
                    )
                    .separator()
                    .menu("Features", Box::new(keys::ShowFeatures));
                if let Some(focus) = w.focused(cx) {
                    open_menu(menu, &focus, event.position, w, cx);
                }
            }),
        )
    }
}
