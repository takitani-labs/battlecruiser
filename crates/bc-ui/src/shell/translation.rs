//! Prompt translation settings: when to translate, target language, Ollama or custom command.

use super::accounts::check;
use super::*;
use crate::theme::CONTROL;
use crate::widgets::{Focusable as _, button, field, input};
use bc_proto::{
    Call, DEFAULT_OLLAMA_MODEL, DEFAULT_OLLAMA_URL, DEFAULT_TARGET, Reply, Translation, Translator,
};
use gpui::{Stateful, Subscription};

pub(super) struct TranslationSettings {
    store: Entity<Store>,
    /// Dictation toggle, send toggle, Ollama row, keep-alive toggle, command row.
    rows: [FocusHandle; 5],
    target: Entity<InputState>,
    ollama_url: Entity<InputState>,
    model: Entity<InputState>,
    command: Entity<InputState>,
    /// What the daemon has, and which models Ollama reports.
    known: Option<(Translation, Vec<String>)>,
    error: Option<String>,
    asking: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl TranslationSettings {
    pub(super) fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target = cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_TARGET));
        let ollama_url = cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_OLLAMA_URL));
        let model = cx.new(|cx| InputState::new(window, cx).placeholder(DEFAULT_OLLAMA_MODEL));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("en"));
        let mut subscriptions = Vec::new();
        for (entity, refresh) in [
            (&target, false),
            (&ollama_url, true),
            (&model, false),
            (&command, false),
        ] {
            subscriptions.push(cx.subscribe_in(
                entity,
                window,
                move |this, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.save_fields(refresh, window, cx);
                    }
                    _ => {}
                },
            ));
        }
        Self {
            store,
            rows: [(); 5].map(|()| cx.focus_handle().tab_stop(true)),
            target,
            ollama_url,
            model,
            command,
            known: None,
            error: None,
            asking: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rows[0].focus(window, cx);
        self.ask(Call::Translation, false, window, cx);
    }

    fn chosen(&self) -> Translator {
        self.known
            .as_ref()
            .and_then(|(t, _)| t.translator)
            .unwrap_or(Translator::Ollama)
    }

    fn draft(&self, cx: &App) -> Translation {
        let base = self
            .known
            .as_ref()
            .map(|(t, _)| t.clone())
            .unwrap_or_default();
        Translation {
            ollama_url: self.ollama_url.read(cx).value().trim().to_owned(),
            model: self.model.read(cx).value().trim().to_owned(),
            command: self.command.read(cx).value().trim().to_owned(),
            target: self.target.read(cx).value().trim().to_owned(),
            ..base
        }
    }

    fn ask(
        &mut self,
        call: Call,
        refresh_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = self.store.update(cx, |store, _| store.call(call.clone()));
        self.error = None;
        self.asking = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = None;
                match (answer, call) {
                    (
                        Ok(Reply::Translation {
                            translation,
                            models,
                        }),
                        _,
                    ) => {
                        let target = translation.target.clone();
                        let url = translation.ollama_url.clone();
                        let model = translation.model.clone();
                        let command = translation.command.clone();
                        this.target
                            .update(cx, |i, cx| i.set_value(target, window, cx));
                        this.ollama_url
                            .update(cx, |i, cx| i.set_value(url, window, cx));
                        this.model
                            .update(cx, |i, cx| i.set_value(model, window, cx));
                        this.command
                            .update(cx, |i, cx| i.set_value(command, window, cx));
                        this.known = Some((translation, models));
                    }
                    (Ok(_), Call::TranslateWith(translation)) => {
                        if let Some((known, _)) = &mut this.known {
                            *known = translation;
                        }
                        if refresh_after {
                            this.ask(Call::Translation, false, window, cx);
                            return;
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

    fn save(
        &mut self,
        next: Translation,
        refresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking.is_some() || self.known.is_none() {
            return;
        }
        if self.known.as_ref().is_some_and(|(known, _)| *known == next) {
            if refresh {
                self.ask(Call::Translation, false, window, cx);
            }
            return;
        }
        self.ask(Call::TranslateWith(next), refresh, window, cx);
    }

    fn save_fields(&mut self, refresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.draft(cx);
        self.save(next, refresh, window, cx);
    }

    fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.draft(cx);
        next.on_dictation = !next.on_dictation;
        self.save(next, false, window, cx);
    }

    fn toggle_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.draft(cx);
        next.on_send = !next.on_send;
        self.save(next, false, window, cx);
    }

    fn toggle_keep_alive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.draft(cx);
        next.keep_alive = !next.keep_alive;
        self.save(next, false, window, cx);
    }

    fn choose(&mut self, translator: Translator, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.draft(cx);
        if translator == Translator::Command {
            window.focus(&self.command.focus_handle(cx), cx);
            if next.command.is_empty() {
                self.error = Some("Write the command first.".into());
                return cx.notify();
            }
        }
        next.translator = Some(translator);
        self.save(next, translator == Translator::Ollama, window, cx);
    }

    fn pick_model(&mut self, model: String, window: &mut Window, cx: &mut Context<Self>) {
        self.model
            .update(cx, |i, cx| i.set_value(model.clone(), window, cx));
        let mut next = self.draft(cx);
        next.translator = Some(Translator::Ollama);
        next.model = model;
        self.save(next, false, window, cx);
    }

    fn step(&self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.target.focus_handle(cx);
        let url = self.ollama_url.focus_handle(cx);
        let model = self.model.focus_handle(cx);
        let command = self.command.focus_handle(cx);
        let all = [
            &self.rows[0],
            &self.rows[1],
            &target,
            &self.rows[2],
            &url,
            &model,
            &self.rows[3],
            &self.rows[4],
            &command,
        ];
        let at = all.iter().position(|row| row.is_focused(window));
        let next = match (at, down) {
            (Some(at), true) => (at + 1).min(all.len() - 1),
            (Some(at), false) => at.saturating_sub(1),
            (None, _) => 0,
        };
        window.focus(all[next], cx);
        cx.notify();
    }

    fn toggle_row(
        &self,
        at: usize,
        name: &'static str,
        text: &'static str,
        on: bool,
        click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.palette();
        let fill = p.fill;
        div()
            .id(("translate-toggle", at))
            .debug_selector(move || format!("translate {name} {on}"))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[at])
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(on), 1, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child(name))
                    .child(div().t12().text_color(p.text_2).child(text)),
            )
            .on_click(cx.listener(move |s, _, w, cx| click(s, w, cx)))
    }

    fn labeled_field(
        &self,
        label: &'static str,
        entity: &Entity<InputState>,
        mono: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let focused = entity.focus_handle(cx).is_focused(window);
        let control = field(focused, cx)
            .debug_selector(move || format!("translate field {label}"))
            .bg(p.display)
            .px(px(10.))
            .h(px(34.))
            .flex()
            .items_center()
            .child(if mono {
                input(entity, false, cx).mono()
            } else {
                input(entity, false, cx)
            });
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .ml(px(38.))
            .mr(px(10.))
            .child(
                div()
                    .w(px(72.))
                    .flex_none()
                    .t12()
                    .text_color(p.text_2)
                    .child(label),
            )
            .child(control.flex_1().min_w_0())
    }
}

impl Render for TranslationSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let (on_dictation, on_send, keep_alive, current_model, models) = match &self.known {
            Some((t, models)) => (
                t.on_dictation,
                t.on_send,
                t.keep_alive,
                t.model.clone(),
                models.clone(),
            ),
            None => (false, false, true, String::new(), vec![]),
        };
        let chosen = self.chosen();
        let ollama_note = match &self.known {
            None => "",
            Some((_, models)) if models.is_empty() => "Not reachable",
            Some((_, models)) if models.len() == 1 => "1 model",
            Some((_, _)) => "",
        };
        let ollama_count = self
            .known
            .as_ref()
            .filter(|(_, m)| m.len() > 1)
            .map(|(_, m)| format!("{} models", m.len()));
        let ollama_status = ollama_count.unwrap_or_else(|| ollama_note.into());

        let fill = p.fill;
        let ollama_row = div()
            .id("translator-ollama")
            .debug_selector(|| format!("translator Ollama {}", chosen == Translator::Ollama))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[2])
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(chosen == Translator::Ollama), 1, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child("Ollama"))
                    .child(
                        div()
                            .t12()
                            .text_color(p.text_2)
                            .child("Uses your local Ollama server and detects installed models."),
                    ),
            )
            .when(!ollama_status.is_empty(), |d| {
                d.child(div().t12().text_color(p.text_3).child(ollama_status))
            })
            .on_click(cx.listener(|s, _, w, cx| s.choose(Translator::Ollama, w, cx)));

        let command_row = div()
            .id("translator-command")
            .debug_selector(|| format!("translator Command {}", chosen == Translator::Command))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[4])
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(chosen == Translator::Command), 1, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child("Your own command"))
                    .child(div().t12().text_color(p.text_2).child(
                        "Runs this in a shell. Standard input is the prompt, and standard output is the translation.",
                    )),
            )
            .on_click(cx.listener(|s, _, w, cx| s.choose(Translator::Command, w, cx)));

        let chips = (!models.is_empty()).then(|| {
            let effective = if current_model.is_empty() {
                if models.iter().any(|m| m == DEFAULT_OLLAMA_MODEL) {
                    DEFAULT_OLLAMA_MODEL.to_owned()
                } else {
                    models[0].clone()
                }
            } else {
                current_model.clone()
            };
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .ml(px(120.))
                .mr(px(10.))
                .children(models.into_iter().enumerate().map(|(i, name)| {
                    let active = name == effective;
                    let picked = name.clone();
                    button(
                        ("ollama-model", i),
                        name.clone(),
                        if active { Look::Secondary } else { Look::Ghost },
                        cx,
                    )
                    .h(px(26.))
                    .px(px(8.))
                    .t12()
                    .when(active, |d| d.bg(p.selected).text_color(p.text))
                    .on_click(cx.listener(move |s, _, w, cx| s.pick_model(picked.clone(), w, cx)))
                }))
        });

        div()
            .debug_selector(|| "translation settings".into())
            .key_context(context::TRANSLATION)
            .flex()
            .flex_col()
            .gap(px(4.))
            .on_action(cx.listener(|s, _: &keys::Up, w, cx| s.step(false, w, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, w, cx| s.step(true, w, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| {
                if keys::held(cx) {
                    return;
                }
                if s.rows[0].is_focused(w) {
                    s.toggle_dictation(w, cx);
                } else if s.rows[1].is_focused(w) {
                    s.toggle_send(w, cx);
                } else if s.rows[2].is_focused(w) {
                    s.choose(Translator::Ollama, w, cx);
                } else if s.rows[3].is_focused(w) {
                    s.toggle_keep_alive(w, cx);
                } else if s.rows[4].is_focused(w) {
                    s.choose(Translator::Command, w, cx);
                }
            }))
            .child(
                div()
                    .text_color(p.text_2)
                    .pb(px(4.))
                    .child("Translate prompts into English or another language before agents see them."),
            )
            .child(self.toggle_row(
                0,
                "Translate dictation",
                "Translates spoken words right after dictation writes them down, here and on your phone.",
                on_dictation,
                Self::toggle_dictation,
                cx,
            ))
            .child(self.toggle_row(
                1,
                "Translate on send",
                "Translates typed messages automatically when you press Enter. Press Esc while translating to cancel.",
                on_send,
                Self::toggle_send,
                cx,
            ))
            .child(
                div()
                    .pt(px(4.))
                    .pb(px(4.))
                    .child(self.labeled_field("Target", &self.target, false, window, cx)),
            )
            .child(ollama_row)
            .child(self.labeled_field("URL", &self.ollama_url, true, window, cx))
            .child(self.labeled_field("Model", &self.model, true, window, cx))
            .children(chips)
            .child(
                div().ml(px(28.)).child(self.toggle_row(
                    3,
                    "Keep model loaded (keep_alive)",
                    "Keeps the Ollama model warm in GPU memory for 30 minutes for ~200 ms translations. Turn off to unload immediately and free VRAM after each translation.",
                    keep_alive,
                    Self::toggle_keep_alive,
                    cx,
                )),
            )
            .child(
                div()
                    .ml(px(38.))
                    .mr(px(10.))
                    .mt(px(4.))
                    .p(px(10.))
                    .rounded(px(CONTROL))
                    .bg(p.well)
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .t12()
                    .text_color(p.text_2)
                    .child(div().medium().text_color(p.text).child("Setting up Ollama for fast translation"))
                    .child("1. Install Ollama and run it locally (ollama serve, or enable the systemd service).")
                    .child("2. Pull a small instruct model, e.g. ollama pull qwen2.5:3b-instruct.")
                    .child("3. For sub-second speed (~200 ms), pick a model that fits in free GPU VRAM alongside your desktop and dictation. Larger models (7B+) that spill into system RAM drop to several seconds per message."),
            )
            .child(div().pt(px(4.)).child(command_row))
            .child(self.labeled_field("Command", &self.command, true, window, cx))
            .child(
                div()
                    .ml(px(120.))
                    .mr(px(10.))
                    .t12()
                    .text_color(p.text_3)
                    .child("Any CLI or API wrapper works: it receives the prompt on stdin and prints only the translation on stdout."),
            )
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
