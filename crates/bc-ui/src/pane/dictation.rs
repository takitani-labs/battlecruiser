//! What the person says into the microphone goes to the thread where they began, wherever they are by then.

use super::{Pane, PaneEvent};
use crate::features;
use crate::keys;
use crate::store::{Answered, CallFailed};
use crate::theme::Themed as _;
use crate::widgets::{Look, action, icon, unless_covered};
use bc_proto::{Call, ErrorCode, Feature, Place, Reply};
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// The microphone is not on yet.
    Starting,
    Listening,
    Writing,
}

pub(super) struct Dictation {
    place: Place,
    phase: Phase,
    _task: Task<()>,
}

impl Pane {
    pub(crate) fn is_dictating(&self) -> bool {
        self.dictation.is_some()
    }

    pub(super) fn dictates_here(&self) -> bool {
        let place = self.dictation.as_ref().map(|d| d.place);
        place.is_some() && place == self.place()
    }

    /// Nothing can be sent here until they are there.
    pub(super) fn waits_for_words(&self) -> bool {
        let phase = self.dictation.as_ref().map(|d| d.phase);
        self.dictates_here() && phase != Some(Phase::Listening)
    }

    /// Begins, or ends it and has it written down.
    pub fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation.is_some() {
            return self.finish_dictation(cx);
        }
        let Some(place) = self.place() else { return };
        if !self.store.read(cx).has(Feature::Dictation) {
            return;
        }
        self.focus_composer(window, cx);
        self.local.entry(place).or_default().draft.error = None;
        let on = self.call(Call::Listen, cx);
        let _task = cx.spawn_in(window, async move |this, cx| {
            let mut said = on.await;
            if said.is_ok() {
                let hears = this.update(cx, |this, cx| {
                    if let Some(dictation) = &mut this.dictation {
                        dictation.phase = Phase::Listening;
                    }
                    cx.notify();
                    this.call(Call::Hear, cx)
                });
                let Ok(hears) = hears else { return };
                said = hears.await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.dictation = None;
                this.heard(place, said, window, cx);
                cx.notify();
            });
        });
        self.dictation = Some(Dictation {
            place,
            phase: Phase::Starting,
            _task,
        });
        cx.notify();
    }

    fn finish_dictation(&mut self, cx: &mut Context<Self>) {
        match self.dictation.as_mut().map(|d| &mut d.phase) {
            Some(phase @ Phase::Listening) => {
                *phase = Phase::Writing;
                drop(self.call(Call::StopListening { keep: true }, cx));
                cx.notify();
            }
            Some(Phase::Starting) => self.drop_dictation(cx),
            _ => {}
        }
    }

    fn drop_dictation(&mut self, cx: &mut Context<Self>) {
        self.dictation = None;
        drop(self.call(Call::StopListening { keep: false }, cx));
        cx.notify();
    }

    /// Whether Enter, or the button beside it, was for the microphone. What was said is there to be read first.
    pub(super) fn ends_dictation(&mut self, cx: &mut Context<Self>) -> bool {
        let here = self.dictates_here();
        if here && !keys::held(cx) {
            self.finish_dictation(cx);
        }
        here
    }

    /// Whether Escape was for the microphone. The next one must not stop the agent.
    pub(super) fn leaves_dictation(&mut self, cx: &mut Context<Self>) -> bool {
        let here = self.dictates_here();
        if here {
            self.drop_dictation(cx);
            keys::stepped(cx);
        }
        here
    }

    fn heard(&mut self, place: Place, said: Answered, window: &mut Window, cx: &mut Context<Self>) {
        let why = match said {
            Ok(Reply::Heard { text, translated }) => {
                let already_translated = self.local.get(&place).is_none_or(|local| {
                    local.draft.text.to_string().trim().is_empty()
                        || local.translated.as_deref()
                            == Some(local.draft.text.to_string().as_str())
                });
                let locked = |local: &super::Local| local.draft.locked();
                let in_field = self.place() == Some(place) && !self.current().is_some_and(locked);
                if in_field {
                    self.write_tags(&text, window, cx);
                    // The field itself tells it later, and an edit takes the reason away.
                    let text = self.field.read(cx).text().clone();
                    self.before_edit(place, &text, cx);
                    self.local.entry(place).or_default().draft.edit(text);
                } else {
                    let add = |draft: &mut super::Draft| draft.append(&text.as_str().into());
                    self.put_in(place, add, window, cx);
                }
                let local = self.local.entry(place).or_default();
                match translated {
                    Some(Ok(())) if already_translated => {
                        local.translated = Some(local.draft.text.to_string());
                    }
                    Some(Err(why)) => local.draft.error = Some(format!("Not translated. {why}")),
                    _ => {}
                }
                return;
            }
            Err(CallFailed::Refused(error)) if error.code == ErrorCode::NotFound => {
                return cx.emit(PaneEvent::ChooseScribe);
            }
            // Somebody turned it off.
            Err(_) if !self.store.read(cx).has(Feature::Dictation) => return,
            Err(why) => why.to_string(),
            Ok(_) => return,
        };
        self.local.entry(place).or_default().draft.error = Some(why);
    }

    pub(super) fn microphone(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        if !self.store.read(cx).has(Feature::Dictation) {
            return None;
        }
        let p = cx.palette();
        let phase = self.dictation.as_ref().map(|d| d.phase);
        let label = match phase {
            None => "",
            Some(_) if !self.dictates_here() => "Listening in another thread",
            Some(Phase::Starting) => "Starting",
            Some(Phase::Listening) => "Listening",
            Some(Phase::Writing) => "Writing",
        };
        let (ink, hint) = match phase {
            None => (p.text_2, "Dictate"),
            Some(Phase::Starting) => (p.text_3, "Do not listen"),
            Some(Phase::Listening) => (p.fault, "Write it down"),
            Some(Phase::Writing) => (p.text_3, "What you said is being written down"),
        };
        let look = match phase {
            None => Look::Ghost,
            _ => Look::Secondary,
        };
        let about = features::about(Feature::Dictation);
        let hint = format!("{hint}, {}", about.key);
        let button = action("microphone", look, cx)
            .debug_selector(|| "microphone".into())
            .px(px(8.))
            .child(icon(about.icon, 16., ink))
            .when(!label.is_empty(), |d| d.child(label))
            .tooltip(unless_covered(move |window, cx| {
                Tooltip::new(hint.clone()).build(window, cx)
            }))
            .on_click(cx.listener(|this, _, window, cx| this.dictate(window, cx)));
        Some(features::menu(button, Feature::Dictation))
    }
}
