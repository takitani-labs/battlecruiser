use super::*;
use crate::panel::{View as _, terminal::Terminal};
use crate::theme::Themed as _;
use crate::widgets::{Spinner, Type as _, pill};
use bc_proto::{Feature, Interactive, Reply};
use gpui::{
    Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, prelude::FluentBuilder as _, px,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum AgentView {
    #[default]
    Terminal,
    Split,
    Hybrid,
}

impl Pane {
    pub(super) fn hybrid(&self, cx: &App) -> bool {
        self.owner(cx).is_some_and(|owner| !owner.detached)
            && self
                .current()
                .is_some_and(|local| local.view == AgentView::Hybrid)
    }

    pub(super) fn owner(&self, cx: &App) -> Option<Interactive> {
        self.conversation(cx)?.live.interactive
    }

    pub(super) fn agent_working(&self, cx: &App) -> bool {
        self.conversation(cx).is_some_and(|t| {
            t.live.activity != bc_proto::Activity::Resting || !t.live.background.is_empty()
        })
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
                if local.view == AgentView::Hybrid && owner.detached {
                    local.view = AgentView::Terminal;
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
            return;
        }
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
            self.terminal = Some(terminal);
        }
    }

    pub(super) fn show_history(&mut self, cx: &mut Context<Self>) {
        if self.terminal.is_some()
            && !self.hybrid(cx)
            && let Some(place) = self.place()
        {
            self.local.entry(place).or_default().view = AgentView::Split;
            cx.notify();
        }
    }

    pub(super) fn can_submit(&self, cx: &App) -> bool {
        self.hybrid(cx)
            && self.terminal.is_some()
            && self
                .conversation(cx)
                .is_some_and(|t| t.live.activity == bc_proto::Activity::Resting)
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
            || !self.can_submit(cx)
            || message::composing(&self.field, window, cx)
        {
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

    pub(super) fn choose_view(
        &mut self,
        view: AgentView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.store.read(cx).foreground || !self.offers_terminal(cx) {
            return;
        }
        let Some(place) = self.place() else { return };
        if self.owner(cx).is_some() {
            let local = self.local.entry(place).or_default();
            if local.configuring || local.returning.is_some() {
                return;
            }
            local.view = view;
            self.menu = None;
            local.terminal_error = None;
            if view != AgentView::Hybrid {
                local.draft.hold = None;
                if self.dictates_here() {
                    self.finish_dictation(cx);
                }
                self.leaves_translation(cx);
            }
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
        local.view = view;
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
                    this.local.entry(Place::Thread(id)).or_default().view = view;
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

    pub(super) fn views(&self, cx: &Context<Self>) -> Option<Div> {
        if !self.offers_terminal(cx) {
            return None;
        }
        let owner = self.owner(cx);
        let local = self.current()?;
        let view = local.view;
        let opening = owner.is_some_and(|o| !o.ready) || local.opening_terminal;
        let returning = local.returning.is_some();
        let restarting = owner.is_some() && local.configuring;
        let p = cx.palette();
        let mut row = div()
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .py(px(5.))
            .t12()
            .text_color(p.text_2);
        for (name, choice) in [
            ("Native", None),
            ("Terminal", Some(AgentView::Terminal)),
            ("Split", Some(AgentView::Split)),
            ("Hybrid", Some(AgentView::Hybrid)),
        ] {
            let active = choice == owner.map(|_| view);
            let detached = choice == Some(AgentView::Hybrid) && owner.is_some_and(|o| o.detached);
            let button = pill(name, active, cx)
                .debug_selector(move || name.into())
                .when(active, |d| d.bg(p.primary).text_color(p.on_primary))
                .child(name)
                .when(
                    !opening && !returning && !restarting && !active && !detached,
                    |d| {
                        d.on_click(cx.listener(move |this, _, window, cx| match choice {
                            Some(view) => this.choose_view(view, window, cx),
                            None => this.return_to_native(window, cx),
                        }))
                    },
                );
            row = row.child(crate::features::menu(button, Feature::Terminal));
        }
        let waiting = opening || returning || restarting;
        let working = self.hybrid(cx) && self.agent_working(cx);
        Some(row.when(waiting || working, |d| {
            d.when(
                waiting && *self.store.read(cx).link() == Link::Online,
                |d| d.child(Spinner),
            )
            .child(if returning {
                "Returning to Native…"
            } else if restarting {
                "Reopening terminal…"
            } else if opening {
                "Opening terminal…"
            } else {
                "Working"
            })
        }))
    }
}
