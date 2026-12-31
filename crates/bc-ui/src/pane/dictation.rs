//! What the person says into the microphone goes to the thread where they began, wherever they are by then.

use super::{Pane, PaneEvent};
use crate::features;
use crate::keys;
use crate::store::{Answered, CallFailed};
use crate::theme::{CARD, Themed as _};
use crate::widgets::{
    Clock, Look, Spinner, Type as _, action, icon, keycap, keycap_on_primary, unless_covered,
};
use bc_proto::{Call, ErrorCode, Feature, Place, Reply};
use gpui::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Stateful, StatefulInteractiveElement as _,
    Styled as _, Task, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// The microphone is not on yet.
    Starting,
    Listening(Instant),
    Writing,
}

pub(super) struct Dictation {
    place: Place,
    phase: Phase,
    bar: Entity<Recording>,
    _task: Task<()>,
}

struct Recording {
    pane: WeakEntity<Pane>,
    clock: Clock,
    levels: Option<[u8; 24]>,
    audible: bool,
}

impl Recording {
    fn meter(&self, cx: &App) -> Div {
        let Some(levels) = self.levels else {
            return div()
                .debug_selector(|| "Listening".into())
                .child("Listening");
        };
        let p = cx.palette();
        div()
            .debug_selector(|| "sound meter".into())
            .flex()
            .items_center()
            .justify_between()
            .w(px(118.))
            .h(px(24.))
            .children(levels.into_iter().enumerate().map(|(i, level)| {
                let height = if level == 0 {
                    3.
                } else {
                    5. + 19. * f32::from(level) / 255.
                };
                div()
                    .debug_selector(move || format!("sound bar {i}"))
                    .w(px(3.))
                    .h(px(height))
                    .rounded_full()
                    .bg(if level == 0 { p.text_3 } else { p.link })
            }))
    }

    fn control(&self, keep: bool, focused: bool, cx: &App) -> Stateful<Div> {
        let pane = self.pane.clone();
        let (id, label, look) = if keep {
            ("dictation-done", "Done", Look::Primary)
        } else {
            ("dictation-cancel", "Cancel", Look::Ghost)
        };
        action(id, look, cx)
            .debug_selector(move || id.into())
            .px(px(8.))
            .child(label)
            .when(focused, |button| {
                button.child(if keep {
                    keycap_on_primary("Enter", true, cx).debug_selector(|| "dictation-enter".into())
                } else {
                    keycap("Esc", cx).debug_selector(|| "dictation-esc".into())
                })
            })
            .on_click(move |_, window, cx| {
                let _ = pane.update(cx, |pane, cx| {
                    if keep {
                        pane.finish_dictation(cx);
                    } else {
                        pane.drop_dictation(cx);
                    }
                    pane.focus_composer(window, cx);
                });
            })
    }
}

impl Render for Recording {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.pane.read_with(cx, |pane, cx| {
            let phase = pane.dictation.as_ref()?.phase;
            Some((phase, pane.field.focus_handle(cx).is_focused(window)))
        });
        let Ok(Some((phase, focused))) = state else {
            return div();
        };
        let row = div().flex().items_center().gap(px(8.)).min_w_0();
        let feedback = match phase {
            Phase::Starting | Phase::Writing => {
                self.clock.set(None, cx);
                let text = if phase == Phase::Starting {
                    "Starting microphone"
                } else {
                    "Writing it down"
                };
                row.child(Spinner)
                    .child(div().debug_selector(|| text.into()).child(text))
            }
            Phase::Listening(since) => {
                self.clock.seconds_since(since, cx);
                let seconds = cx
                    .background_executor()
                    .now()
                    .duration_since(since)
                    .as_secs();
                let elapsed = format!("{}:{:02}", seconds / 60, seconds % 60);
                let p = cx.palette();
                let muted = self.levels.is_some() && !self.audible && seconds >= 2;
                row.flex_wrap()
                    .child(icon("bc/microphone.svg", 16., p.fault))
                    .child(self.meter(cx))
                    .child(
                        div()
                            .figures()
                            .medium()
                            .debug_selector(|| elapsed.clone())
                            .child(elapsed),
                    )
                    .when(muted, |row| {
                        let text = "No sound, check if muted";
                        row.child(
                            div()
                                .debug_selector(|| text.into())
                                .text_color(p.ask)
                                .child(text),
                        )
                    })
            }
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .ml_auto()
            .when(matches!(phase, Phase::Listening(_)), |d| {
                d.child(self.control(true, focused, cx))
            })
            .child(self.control(false, focused, cx));
        let p = cx.palette();
        div()
            .debug_selector(|| "recording bar".into())
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(4.))
            .py(px(4.))
            .rounded(px(CARD))
            .border_1()
            .border_color(p.line)
            .bg(p.raised)
            .t13()
            .text_color(p.text)
            .child(feedback)
            .child(controls)
    }
}

impl Pane {
    pub(super) fn recording_bar(&self, width: f32, cx: &App) -> Option<Stateful<Div>> {
        let recording = self.dictation.as_ref().filter(|_| self.dictates_here())?;
        if !self.store.read(cx).has(Feature::Dictation) {
            return None;
        }
        Some(
            div()
                .id("recording")
                .w_full()
                .max_w(px(width))
                .min_w_0()
                .child(recording.bar.clone()),
        )
    }

    pub(super) fn rest_recording(&self, cx: &mut App) {
        if let Some(d) = &self.dictation {
            d.bar.update(cx, |bar, cx| bar.clock.set(None, cx));
        }
    }

    pub(super) fn sound_level(&self, level: u8, cx: &mut App) {
        if let Some(d) = &self.dictation
            && d.phase != Phase::Writing
        {
            d.bar.update(cx, |bar, cx| {
                // The first samples can arrive before the reply to Listen.
                let levels = bar.levels.get_or_insert_default();
                levels.rotate_left(1);
                levels[levels.len() - 1] = level;
                bar.audible |= level > 0;
                if bar.clock.runs() {
                    cx.notify();
                }
            });
        }
    }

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
        self.dictates_here() && !matches!(phase, Some(Phase::Listening(_)))
    }

    /// Begins, or ends it and has it written down.
    pub fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_compose(cx) || !self.store.read(cx).foreground {
            return;
        }
        if self.dictation.is_some() {
            return self.finish_dictation(cx);
        }
        let Some(place) = self.place() else { return };
        if self.store.read(cx).is_remote() {
            self.local.entry(place).or_default().draft.error =
                Some("Dictation uses the microphone on the remote computer.".into());
            return cx.notify();
        }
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
                        dictation.phase = Phase::Listening(cx.background_executor().now());
                    }
                    cx.notify();
                    this.call(Call::Hear, cx)
                });
                let Ok(hears) = hears else { return };
                said = hears.await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.heard(place, said, window, cx);
                this.dictation = None;
                cx.notify();
            });
        });
        let pane = cx.weak_entity();
        let bar = cx.new(|_| Recording {
            pane,
            clock: Clock::default(),
            levels: None,
            audible: false,
        });
        self.dictation = Some(Dictation {
            place,
            phase: Phase::Starting,
            bar,
            _task,
        });
        cx.notify();
    }

    pub(super) fn finish_dictation(&mut self, cx: &mut Context<Self>) {
        match self.dictation.as_mut().map(|d| &mut d.phase) {
            Some(phase @ Phase::Listening(_)) => {
                *phase = Phase::Writing;
                drop(self.call(Call::StopListening { keep: true }, cx));
                cx.notify();
            }
            Some(Phase::Starting) => self.drop_dictation(cx),
            _ => {}
        }
    }

    pub(super) fn drop_dictation(&mut self, cx: &mut Context<Self>) {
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
        let store = self.store.read(cx);
        if store.is_remote() || !store.has(Feature::Dictation) {
            return None;
        }
        let p = cx.palette();
        let phase = self.dictation.as_ref().map(|d| d.phase);
        let label = match phase {
            None => "",
            Some(_) if !self.dictates_here() => "Listening in another thread",
            Some(Phase::Starting) => "Starting",
            Some(Phase::Listening(_)) => "Listening",
            Some(Phase::Writing) => "Writing",
        };
        let (ink, hint) = match phase {
            None => (p.text_2, "Dictate"),
            Some(Phase::Starting) => (p.text_3, "Do not listen"),
            Some(Phase::Listening(_)) => (p.fault, "Write it down"),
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
