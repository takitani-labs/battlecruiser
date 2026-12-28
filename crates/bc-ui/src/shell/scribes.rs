//! Which program writes down what the person says.

use super::accounts::check;
use super::*;
use crate::theme::CONTROL;
use crate::widgets::{Focusable as _, field, input};
use bc_proto::{Call, Dictation, Reply, Scribe};
use gpui::Stateful;

const ALL: [Scribe; 3] = [Scribe::Voxtype, Scribe::Superwhisper, Scribe::Command];

pub(super) struct Scribes {
    store: Entity<Store>,
    /// Of the first two. The last one has the field.
    rows: [FocusHandle; 2],
    command: Entity<InputState>,
    /// What the daemon has, and which programs are there.
    known: Option<(Dictation, Vec<Scribe>)>,
    error: Option<String>,
    asking: Option<Task<()>>,
}

const fn about(scribe: Scribe) -> (&'static str, &'static str) {
    match scribe {
        Scribe::Voxtype => (
            "Voxtype",
            "It listens by itself, with the microphone and the limit in its own settings.",
        ),
        Scribe::Superwhisper => (
            "Superwhisper",
            "Battlecruiser records, and Superwhisper writes it down in its current mode.",
        ),
        Scribe::Command => (
            "Your own command",
            "Battlecruiser records and runs this in a shell. $AUDIO is the recording, a WAV file, and the command prints the text.",
        ),
    }
}

impl Scribes {
    pub(super) fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let command = cx
            .new(|cx| InputState::new(window, cx).placeholder("whisper-cli -nt -np -f \"$AUDIO\""));
        Self {
            store,
            rows: [(); 2].map(|()| cx.focus_handle().tab_stop(true)),
            command,
            known: None,
            error: None,
            asking: None,
        }
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rows[0].focus(window, cx);
        self.ask(Call::Dictation, window, cx);
    }

    fn chosen(&self) -> Option<Scribe> {
        let (dictation, found) = self.known.as_ref()?;
        dictation.scribe.or(found.first().copied())
    }

    fn ask(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let answer = self.store.update(cx, |store, _| store.call(call.clone()));
        self.error = None;
        self.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = None;
                match (answer, call) {
                    (Ok(Reply::Dictation { dictation, found }), _) => {
                        let command = dictation.command.clone();
                        this.command
                            .update(cx, |input, cx| input.set_value(command, window, cx));
                        this.known = Some((dictation, found));
                    }
                    (Ok(_), Call::DictateWith(dictation)) => {
                        if let Some((known, _)) = &mut this.known {
                            *known = dictation;
                        }
                    }
                    (Err(why), _) => this.error = Some(why.to_string()),
                    _ => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose(&mut self, scribe: Scribe, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_some() || self.known.is_none() {
            return;
        }
        let command = self.command.read(cx).value().trim().to_owned();
        if scribe == Scribe::Command {
            window.focus(&self.command.focus_handle(cx), cx);
            if command.is_empty() {
                self.error = Some("Write the command first.".into());
                return cx.notify();
            }
        }
        let scribe = Some(scribe);
        let dictation = Dictation { scribe, command };
        self.ask(Call::DictateWith(dictation), window, cx);
    }

    fn step(&self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.command.focus_handle(cx);
        let all = [&self.rows[0], &self.rows[1], &command];
        let at = all.iter().position(|row| row.is_focused(window));
        let next = match (at, down) {
            (Some(at), true) => (at + 1).min(all.len() - 1),
            (Some(at), false) => at.saturating_sub(1),
            (None, _) => 0,
        };
        window.focus(all[next], cx);
        cx.notify();
    }

    fn row(&self, at: usize, scribe: Scribe, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let (name, text) = about(scribe);
        let on = self.chosen() == Some(scribe);
        let found = |(_, found): &(Dictation, Vec<Scribe>)| found.contains(&scribe);
        let missing = scribe != Scribe::Command && self.known.as_ref().is_some_and(|k| !found(k));
        let fill = p.fill;
        div()
            .id(("scribe", at))
            .debug_selector(|| format!("scribe {name}"))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .when_some(self.rows.get(at), |d, focus| {
                d.focus_stop(cx).track_focus(focus)
            })
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(on), 1, cx).debug_selector(|| format!("{name} {on}")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child(name))
                    .child(div().t12().text_color(p.text_2).child(text)),
            )
            .when(missing, |d| {
                d.child(
                    div()
                        .t12()
                        .text_color(p.text_3)
                        .debug_selector(|| format!("no {name}"))
                        .child("Not installed"),
                )
            })
            .on_click(cx.listener(move |s, _, w, cx| s.choose(scribe, w, cx)))
    }
}

impl Render for Scribes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let writes = self.command.focus_handle(cx).is_focused(window);
        let command = field(writes, cx)
            .debug_selector(|| "command".into())
            .bg(p.display)
            .ml(px(38.))
            .mr(px(10.))
            .px(px(10.))
            .h(px(36.))
            .flex()
            .items_center()
            .child(input(&self.command, false, cx).mono());
        div()
            .debug_selector(|| "scribes".into())
            .key_context(context::SCRIBES)
            .flex()
            .flex_col()
            .on_action(cx.listener(|s, _: &keys::Up, w, cx| s.step(false, w, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, w, cx| s.step(true, w, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| {
                if !keys::held(cx) {
                    s.choose(Scribe::Command, w, cx)
                }
            }))
            .child(
                div()
                    .text_color(p.text_2)
                    .pb(px(8.))
                    .child("Which program writes down what you say, here and on your phone."),
            )
            .children(ALL.iter().enumerate().map(|(at, &s)| self.row(at, s, cx)))
            .child(command)
            .children(self.error.clone().map(|why| {
                div()
                    .pt(px(8.))
                    .px(px(10.))
                    .text_color(p.fault)
                    .debug_selector(|| why.clone())
                    .child(why)
            }))
    }
}
