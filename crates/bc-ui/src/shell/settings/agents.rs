use super::*;
use crate::widgets::{field, input, waiting};
use bc_proto::{AgentHint, DEFAULT_AGENT_HINT};

pub(super) struct AgentSettings {
    store: Entity<Store>,
    toggle: FocusHandle,
    enabled: bool,
    text: Entity<InputState>,
    saved: Option<AgentHint>,
    pending: Option<Task<()>>,
    error: Option<String>,
    _edit: Subscription,
}

impl AgentSettings {
    pub(super) fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).auto_grow(3, 10));
        let edit = cx.subscribe(&text, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.error = None;
                cx.notify();
            }
        });
        Self {
            store,
            toggle: cx.focus_handle().tab_stop(true),
            enabled: false,
            text,
            saved: None,
            pending: None,
            error: None,
            _edit: edit,
        }
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle.focus(window, cx);
        if self.saved.is_none() && self.pending.is_none() {
            self.ask(Call::AgentHint, window, cx);
        }
    }

    fn ask(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let answer = self.store.update(cx, |store, _| store.call(call));
        self.error = None;
        self.pending = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending = None;
                match answer {
                    Ok(Reply::AgentHint(hint)) => {
                        this.enabled = hint.enabled;
                        this.text.update(cx, |input, cx| {
                            input.set_value(hint.text.clone(), window, cx)
                        });
                        this.saved = Some(hint);
                    }
                    Err(why) => this.error = Some(why.to_string()),
                    _ => this.error = Some("Could not read the agent hint.".into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = AgentHint {
            enabled: self.enabled,
            text: self.text.read(cx).value().to_string(),
        };
        self.ask(Call::SetAgentHint(hint), window, cx);
    }
}

impl Render for AgentSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let form = div().flex().flex_col().gap(px(12.));
        let Some(saved) = &self.saved else {
            let form = form.track_focus(&self.toggle);
            return match &self.error {
                Some(why) => form
                    .child(div().text_color(p.fault).child(why.clone()))
                    .child(
                        button("retry", "Try again", Look::Secondary, cx)
                            .on_click(cx.listener(|s, _, w, cx| s.focus(w, cx))),
                    ),
                None => form.child(waiting("Loading agent hint")),
            };
        };
        let enabled = self.enabled;
        let busy = self.pending.is_some();
        let text = self.text.read(cx).value();
        let dirty = saved.enabled != enabled || saved.text != text.as_ref();
        let reset = !busy && text.as_ref() != DEFAULT_AGENT_HINT;
        let save = !busy && dirty;
        let fill = p.fill;
        let toggle = div()
            .id("agent hint")
            .debug_selector(move || format!("agent hint {enabled}"))
            .focus_stop(cx)
            .track_focus(&self.toggle)
            .flex()
            .items_center()
            .gap(px(10.))
            .p(px(8.))
            .rounded(px(CONTROL))
            .child(check(usize::from(enabled), 1, cx))
            .child(
                div()
                    .medium()
                    .child("Tell agents how to message other threads"),
            )
            .when(!busy, |d| {
                d.hover(move |d| d.bg(fill))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.enabled = !s.enabled;
                        s.error = None;
                        cx.notify();
                    }))
            });
        let editor = field(self.text.focus_handle(cx).is_focused(window), cx)
            .debug_selector(|| "agent hint text".into())
            .bg(p.display)
            .p(px(10.))
            .child(input(&self.text, busy, cx).mono());
        let restore = button(
            "default hint",
            "Restore default",
            if reset { Look::Secondary } else { Look::Off },
            cx,
        )
        .debug_selector(|| "restore agent hint".into())
        .when(reset, |d| {
            d.on_click(cx.listener(|s, _, w, cx| {
                s.text
                    .update(cx, |input, cx| input.set_value(DEFAULT_AGENT_HINT, w, cx));
            }))
        });
        let submit = button(
            "save hint",
            "Save",
            if save { Look::Primary } else { Look::Off },
            cx,
        )
        .debug_selector(move || format!("save agent hint {save}"))
        .when(save, |d| {
            d.on_click(cx.listener(|s, _, w, cx| s.save(w, cx)))
        });
        let actions = div()
            .flex()
            .items_center()
            .justify_between()
            .child(restore)
            .child(submit);
        let about = "Battlecruiser sends this text once, before your first message in a new session, across all projects and accounts. It skips resumed sessions and threads opened by agents.";
        let off =
            "Turning off the hint keeps your text and still lets agents message other threads.";
        form.child(toggle)
            .child(div().text_color(p.text_2).child(about))
            .child(editor)
            .child(div().t12().text_color(p.text_2).child(off))
            .child(actions)
            .when(busy, |d| d.child(waiting("Saving agent hint")))
            .when_some(self.error.clone(), |d, why| {
                d.child(div().text_color(p.fault).child(why))
            })
    }
}
