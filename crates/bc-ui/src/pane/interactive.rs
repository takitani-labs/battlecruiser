use super::*;
use crate::keys;
use crate::marks::Mark;
use crate::panel::{View as _, terminal::Terminal};
use crate::shortcuts::{Command, key_of};
use crate::theme::Themed as _;
use crate::widgets::{Look, Spinner, Type as _, action, icon, keycap_exact, unless_covered};
use bc_proto::{Activity, Feature, Interactive, Reply};
use gpui::{
    Div, InteractiveElement as _, ParentElement as _, Stateful, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentView {
    Native,
    Terminal,
    Split,
    #[default]
    #[serde(other)]
    Hybrid,
}

impl AgentView {
    pub const ALL: [Self; 4] = [Self::Hybrid, Self::Terminal, Self::Split, Self::Native];

    fn toggle(self, detached: bool) -> Self {
        match (self, detached) {
            (Self::Terminal, true) => Self::Split,
            (Self::Terminal | Self::Split, false) => Self::Hybrid,
            _ => Self::Terminal,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::Terminal => "Terminal",
            Self::Split => "Split",
            Self::Hybrid => "Hybrid",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Hybrid => "Write in the formatted conversation. The agent runs in a terminal.",
            Self::Terminal => "Use the agent's interactive terminal.",
            Self::Split => "See the terminal and formatted conversation side by side.",
            Self::Native => "Use the agent's structured interface without a terminal.",
        }
    }
}

impl Pane {
    pub(super) fn agent_view(&self, cx: &App) -> AgentView {
        match self.owner(cx) {
            None => AgentView::Native,
            Some(owner) => match self
                .current()
                .and_then(|l| l.view)
                .unwrap_or(self.default_view)
            {
                AgentView::Native => AgentView::Terminal,
                AgentView::Hybrid if owner.detached => AgentView::Terminal,
                view => view,
            },
        }
    }

    pub(super) fn hybrid(&self, cx: &App) -> bool {
        self.agent_view(cx) == AgentView::Hybrid
    }

    pub(super) fn owner(&self, cx: &App) -> Option<Interactive> {
        self.conversation(cx)?.live.interactive
    }

    pub(super) fn agent_working(&self, cx: &App) -> bool {
        self.terminal_activity(cx).is_some()
    }

    fn terminal_activity(&self, cx: &App) -> Option<(Mark, &'static str)> {
        let live = &self.conversation(cx)?.live;
        if let Some(kind) = live.interactive.and_then(|o| o.prompt) {
            return Some(Terminal::request(kind));
        }
        let label = match live.activity {
            Activity::Resting if live.background.is_empty() => return None,
            Activity::Resting => {
                return Some((Mark::Background, "Tasks running in the background"));
            }
            Activity::Starting => "Agent is starting",
            Activity::Working => "Agent is working",
            Activity::Compacting => "Compacting the conversation",
            Activity::Retrying { .. } => "Waiting to retry",
            Activity::Stopping { .. } => "Stopping the agent",
        };
        Some((Mark::Working, label))
    }

    pub(super) fn can_compose(&self, cx: &App) -> bool {
        !self.read_only(cx) || self.hybrid(cx)
    }

    pub(super) fn read_only(&self, cx: &App) -> bool {
        self.place()
            .is_some_and(|place| self.read_only_at(place, cx))
    }

    pub(super) fn read_only_at(&self, place: Place, cx: &App) -> bool {
        self.local
            .get(&place)
            .is_some_and(|local| local.opening_terminal)
            || (self.place() == Some(place) && self.owner(cx).is_some())
    }

    fn offers_terminal(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        store.has(Feature::Terminal)
            && (self.owner(cx).is_some()
                || self
                    .config(cx)
                    .filter(|config| config.teleport.is_none())
                    .and_then(|config| store.account(config.account))
                    .is_some_and(|account| account.in_use()))
    }

    pub(super) fn sync_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(owner) = self.owner(cx) {
            let working = self.agent_working(cx);
            if !self.hybrid(cx) && self.dictates_here() {
                self.drop_dictation(cx);
            } else if !self.dictates_here() && self.is_dictating() {
                self.finish_dictation(cx);
            }
            if let Some(place) = self.place()
                && let Some(local) = self.local.get_mut(&place)
            {
                if matches!(local.draft.hold, Some(message::Hold::Native(_))) {
                    local.draft.hold = None;
                }
                let view = local.view.get_or_insert(self.default_view);
                if *view == AgentView::Hybrid && owner.detached {
                    *view = AgentView::Terminal;
                    if let Some(terminal) = &self.terminal
                        && self.field.focus_handle(cx).is_focused(window)
                    {
                        terminal.focus_handle(cx).focus(window, cx);
                    }
                }
                if local
                    .terminal_error
                    .as_ref()
                    .is_some_and(|(_, was_working)| working != *was_working)
                {
                    local.terminal_error = None;
                }
            }
            if !self.hybrid(cx) && self.translates_here() {
                self.translation = None;
            }
        }
        let instance = self
            .owner(cx)
            .filter(|owner| owner.ready)
            .map(|owner| owner.instance);
        if instance == self.terminal.as_ref().and_then(|t| t.read(cx).instance) {
            return self.sync_prompt(window, cx);
        }
        self.checking_terminal = false;
        if let Some(place) = self.place()
            && let Some(local) = self.local.get_mut(&place)
        {
            local.returning = None;
            local.terminal_error = None;
        }
        if let Some(old) = self.terminal.take() {
            let focused = old.focus_handle(cx).is_focused(window);
            old.update(cx, |t, cx| t.shown(false, window, cx));
            if focused {
                self.focus_composer(window, cx);
            }
        }
        if let (Some(instance), Some(thread)) = (instance, self.thread()) {
            self.menu = None;
            self.slash.reset();
            self.status.update(cx, |status, cx| status.rest(cx));
            let hybrid = self.hybrid(cx);
            let terminal = cx.new(|cx| {
                let mut t = Terminal::new(thread, self.store.clone(), window, cx);
                t.instance = Some(instance);
                t.shown(true, window, cx);
                if hybrid {
                    t.connect(cx);
                }
                t
            });
            if self.field.focus_handle(cx).is_focused(window) || window.focused(cx).is_none() {
                if hybrid {
                    self.field.focus_handle(cx).focus(window, cx);
                } else {
                    terminal.focus_handle(cx).focus(window, cx);
                }
            }
            cx.subscribe_in(
                &terminal,
                window,
                |this, _, _: &crate::panel::terminal::HideCheck, w, cx| {
                    this.checking_terminal = false;
                    this.sync_prompt(w, cx);
                    this.focus_composer(w, cx);
                    cx.notify();
                },
            )
            .detach();
            self.terminal = Some(terminal);
            self.sync_prompt(window, cx);
        }
    }

    fn sync_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = &self.terminal else {
            return;
        };
        let hybrid = self.hybrid(cx);
        let prompt = self.owner(cx).filter(|_| hybrid).and_then(|o| o.prompt);
        self.checking_terminal &= hybrid && prompt.is_none() && self.running(cx);
        terminal.update(cx, |t, cx| t.inline(prompt, self.checking_terminal, cx));
        if hybrid
            && prompt.is_none()
            && !self.checking_terminal
            && terminal.focus_handle(cx).is_focused(window)
        {
            self.focus_composer(window, cx);
        }
    }

    pub(super) fn dialog_key(
        &mut self,
        key: bc_proto::terminal::Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use bc_proto::terminal::Key;
        if !self.hybrid(cx) || self.owner(cx).is_none_or(|o| o.prompt.is_none()) {
            return false;
        }
        let Some(terminal) = &self.terminal else {
            return false;
        };
        if key != Key::Escape {
            if self.menu.is_some()
                || self.current().is_none_or(|l| !l.draft.is_empty())
                || keys::held(cx)
            {
                return false;
            }
            terminal.focus_handle(cx).focus(window, cx);
        }
        terminal.update(cx, |t, cx| t.dialog_key(key, cx));
        self.clear.first = None;
        true
    }

    pub(super) fn show_history(&mut self, cx: &mut Context<Self>) {
        if self.terminal.is_some()
            && !self.hybrid(cx)
            && let Some(place) = self.place()
        {
            self.local.entry(place).or_default().view = Some(AgentView::Split);
            self.sync_agent_button(cx);
            cx.notify();
        }
    }

    pub(super) fn can_submit(&self, cx: &App) -> bool {
        self.hybrid(cx)
            && self.terminal.is_some()
            && self.conversation(cx).is_some_and(|t| {
                t.live.activity == Activity::Resting
                    && t.live.interactive.is_some_and(|o| o.prompt.is_none())
            })
            && self.store.read(cx).foreground
            && *self.store.read(cx).link() == Link::Online
            && self.current().is_some_and(|l| {
                !l.submitting
                    && !l.configuring
                    && l.returning.is_none()
                    && !l.draft.locked()
                    && !l.draft.is_blank()
            })
    }

    pub(super) fn send_hybrid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ends_dictation(cx)
            || self.translates_here()
            || message::composing(&self.field, window, cx)
        {
            return;
        }
        if !self.can_submit(cx) {
            // An older daemon may already have missed the CLI's request.
            if self.running(cx)
                && self
                    .owner(cx)
                    .is_some_and(|o| o.ready && o.prompt.is_none())
                && self
                    .current()
                    .is_some_and(|l| !l.submitting && !l.draft.locked() && !l.draft.is_blank())
            {
                self.checking_terminal = true;
                self.sync_prompt(window, cx);
                cx.notify();
            }
            return;
        }
        let (Some(place), Some(config)) = (self.place(), self.config(cx)) else {
            return;
        };
        let draft = &mut self.local.entry(place).or_default().draft;
        if let Some(why) = draft.limit() {
            draft.error = Some(why);
            cx.notify();
            return;
        }
        if !self.translate_for_send(place, config, window, cx) {
            self.submit_hybrid(window, cx);
        }
        self.focus_composer(window, cx);
    }

    pub(super) fn submit_hybrid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit(cx) || message::composing(&self.field, window, cx) {
            return;
        }
        let (Some(place), Some(owner)) = (self.place(), self.owner(cx)) else {
            return;
        };
        let local = self.local.entry(place).or_default();
        if local.draft.pending() {
            local.draft.hold = Some(message::Hold::Hybrid(owner.instance));
            self.save_tiles(place, cx);
            cx.notify();
            return;
        }
        let revision = local.draft.revision;
        let prompt = local.draft.prompt();
        local.submitting = true;
        local.draft.error = None;
        cx.notify();
        let answer = self.call(
            Call::AgentTerminal {
                instance: owner.instance,
                call: bc_proto::terminal::Call::Submit(prompt),
            },
            cx,
        );
        self.when_back(answer, window, cx, move |this, result, window, cx| {
            let Some(local) = this.local.get_mut(&place) else {
                return;
            };
            local.submitting = false;
            cx.notify();
            match result {
                Ok(Reply::Done) if local.draft.revision == revision => {
                    local.draft.put(&Default::default());
                    if this.place() == Some(place) {
                        this.restore_field(window, cx);
                    }
                    this.sync_draft(place, cx);
                }
                Err(why) => local.draft.error = Some(why.to_string()),
                _ => {}
            }
        });
    }

    fn return_to_native(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        let Some(Interactive {
            instance,
            ready: true,
            ..
        }) = self.owner(cx)
        else {
            return;
        };
        let local = self.local.entry(place).or_default();
        if local.returning.is_some() {
            return;
        }
        local.returning = Some(instance);
        local.terminal_error = None;
        cx.notify();
        let answer = self.call(Call::ReturnToNative { instance }, cx);
        self.when_back(answer, window, cx, move |this, result, window, cx| {
            let working = this.agent_working(cx);
            if let Some(local) = this.local.get_mut(&place)
                && local.returning == Some(instance)
            {
                local.returning = None;
                local.terminal_error = result.err().map(|why| (why.to_string(), working));
                if this.place() == Some(place) {
                    this.focus_composer(window, cx);
                }
                cx.notify();
            }
        });
    }

    pub(crate) fn choose_view(
        &mut self,
        view: AgentView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.store.read(cx).foreground
            || !self.offers_terminal(cx)
            || self.switching().is_some()
            || self.agent_view(cx) == view
            || self
                .owner(cx)
                .is_some_and(|owner| !owner.ready || owner.detached && view == AgentView::Hybrid)
        {
            return;
        }
        if view == AgentView::Native {
            return self.return_to_native(window, cx);
        }
        let Some(place) = self.place() else { return };
        if self.owner(cx).is_some() {
            let local = self.local.entry(place).or_default();
            if local.configuring || local.returning.is_some() {
                return;
            }
            local.view = Some(view);
            self.menu = None;
            local.terminal_error = None;
            if view != AgentView::Hybrid {
                local.draft.hold = None;
                if self.dictates_here() {
                    self.finish_dictation(cx);
                }
                self.leaves_translation(cx);
            }
            self.sync_prompt(window, cx);
            self.sync_agent_button(cx);
            self.focus_composer(window, cx);
            cx.notify();
            return;
        }
        if self.translates_here() || self.is_dictating() {
            return;
        }
        let Some(config) = self.config(cx) else {
            return;
        };
        let worktree = self.in_worktree(cx) == Some(true);
        #[cfg(unix)]
        if !self.placement_ok(place, &config, worktree, cx) {
            return;
        }
        let local = self.local.entry(place).or_default();
        if local.opening_terminal || local.draft.locked() || local.configuring {
            return;
        }
        local.view = Some(view);
        local.opening_terminal = true;
        local.draft.error = None;
        self.menu = None;
        self.slash.reset();
        self.focus_composer(window, cx);
        cx.notify();
        let answer = self.call(
            Call::Interact {
                place,
                config,
                worktree,
            },
            cx,
        );
        self.when_back(answer, window, cx, move |this, reply, window, cx| {
            let local = this.local.entry(place).or_default();
            local.opening_terminal = false;
            match reply {
                Ok(Reply::Thread(id)) if matches!(place, Place::NewIn(_)) => {
                    this.local.entry(Place::Thread(id)).or_default().view = Some(view);
                    if this.place() == Some(place) {
                        this.show(Some(Showing::Thread(id)), window, cx);
                        this.focus_composer(window, cx);
                        cx.emit(PaneEvent::Started(id));
                    }
                }
                Err(why) => local.draft.error = Some(why.to_string()),
                _ => {}
            }
            this.sync_status(cx);
            cx.notify();
        });
    }

    fn switching(&self) -> Option<&'static str> {
        let local = self.current()?;
        if local.returning.is_some() {
            Some("Returning to Native…")
        } else if local.opening_terminal {
            Some("Opening terminal…")
        } else if self.terminal.is_some() && local.configuring {
            Some("Reopening terminal…")
        } else {
            None
        }
    }

    pub(super) fn transition(&self, cx: &App) -> Option<Div> {
        let label = self.switching().or_else(|| {
            self.owner(cx)
                .filter(|o| !o.ready)
                .map(|_| "Opening terminal…")
        })?;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .t12()
                .text_color(cx.palette().text_2)
                .when(*self.store.read(cx).link() == Link::Online, |d| {
                    d.child(Spinner)
                })
                .child(label),
        )
    }

    // Reading the conversation while drawing the header would repaint a covered pane on every append.
    pub(super) fn sync_agent_button(&mut self, cx: &mut Context<Self>) {
        let view = (self.thread().is_some() && self.offers_terminal(cx)).then(|| {
            (
                self.agent_view(cx),
                self.owner(cx).is_some_and(|o| o.detached),
            )
        });
        if self.header_view != view {
            self.header_view = view;
            cx.emit(PaneEvent::AgentView);
        }
    }

    fn button_view(&self, cx: &App) -> Option<(AgentView, bool)> {
        match self.showing? {
            Showing::New(_) => self
                .offers_terminal(cx)
                .then_some((AgentView::Native, false)),
            Showing::Thread(id) if self.store.read(cx).thread(id)?.closed.is_none() => {
                self.header_view
            }
            _ => None,
        }
    }

    pub(crate) fn agent_toggle(&self, cx: &App) -> Option<AgentView> {
        let (current, detached) = self.button_view(cx)?;
        Some(current.toggle(detached))
    }

    fn agent_hint(&self, cx: &App) -> Div {
        let Some((current, detached)) = self.button_view(cx) else {
            return div();
        };
        let label = match current.toggle(detached) {
            AgentView::Split => "Show saved conversation",
            AgentView::Hybrid => "Back to Hybrid",
            _ => "Show agent terminal",
        };
        let state = match self.showing {
            Some(Showing::New(_)) => self.default_view.name(),
            _ if current == AgentView::Hybrid => self
                .terminal_activity(cx)
                .map_or("Ready", |(_, label)| label),
            _ => current.name(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .py(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(label)
                    .child(keycap_exact(key_of(Command::ToggleAgentTerminal, cx), cx)),
            )
            .child(
                div()
                    .t12()
                    .text_color(cx.palette().text_2)
                    .debug_selector(move || format!("agent hint {state}"))
                    .child(format!("{state} · Right-click for more views")),
            )
    }

    pub(crate) fn agent_button(
        &self,
        pane: gpui::WeakEntity<Self>,
        composer: bool,
        cx: &App,
    ) -> Option<Stateful<Div>> {
        let new_thread = matches!(self.showing, Some(Showing::New(_)));
        let (current, detached) = self.button_view(cx)?;
        let in_terminal = matches!(current, AgentView::Terminal | AgentView::Split);
        let next = current.toggle(detached);
        let path = match next {
            AgentView::Terminal => "bc/agent-terminal.svg",
            _ => "bc/agent-chat.svg",
        };
        let p = cx.palette();
        let (id, selector, width, activity) = if composer {
            (
                "hybrid-terminal",
                "hybrid terminal",
                32.,
                self.terminal_activity(cx),
            )
        } else {
            ("agent-view", "agent view", 28., None)
        };
        let hint = pane.clone();
        let button = action(id, Look::Ghost, cx)
            .debug_selector(move || selector.into())
            .relative()
            .w(px(width))
            .when(new_thread, |d| d.h(px(22.)))
            .px_0()
            .justify_center()
            .when(in_terminal, |d| d.bg(p.selected))
            .child(icon(path, 16., if in_terminal { p.text } else { p.text_2 }))
            .when_some(activity, |d, (mark, label)| {
                d.child(
                    div()
                        .debug_selector(move || label.into())
                        .absolute()
                        .right(px(3.))
                        .top(px(3.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(mark.color(p)),
                )
            })
            .tooltip(unless_covered(move |w, cx| {
                let pane = hint.clone();
                Tooltip::element(move |_, cx| {
                    pane.read_with(cx, |this, cx| this.agent_hint(cx))
                        .unwrap_or_else(|_| div())
                })
                .build(w, cx)
            }))
            .on_click(move |_, window, cx| {
                let _ = pane.update(cx, |this, cx| {
                    this.choose_view(next, window, cx);
                });
            });
        Some(crate::features::menu_below(
            button,
            Feature::Terminal,
            move |mut menu, _| {
                for view in AgentView::ALL {
                    menu = menu.menu_with_disabled(
                        view.name(),
                        view == current || detached && view == AgentView::Hybrid,
                        Box::new(crate::keys::SetAgentView(view)),
                    );
                }
                menu.separator()
                    .menu("Default agent view…", Box::new(crate::keys::ShowLayout))
                    .separator()
            },
        ))
    }
}
