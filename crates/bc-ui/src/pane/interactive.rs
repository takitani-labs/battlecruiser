use super::*;
use crate::panel::{View as _, terminal::Terminal};
use crate::theme::Themed as _;
use crate::widgets::{Spinner, Type as _, pill};
use bc_proto::{Feature, Interactive, Reply};
use gpui::{
    Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, prelude::FluentBuilder as _, px,
};

impl Pane {
    pub(super) fn owner(&self, cx: &App) -> Option<Interactive> {
        self.conversation(cx)?.live.interactive
    }

    fn agent_working(&self, cx: &App) -> bool {
        self.conversation(cx).is_some_and(|t| {
            t.live.activity != bc_proto::Activity::Resting || !t.live.background.is_empty()
        })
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
        if self.owner(cx).is_some() {
            let working = self.agent_working(cx);
            if self.dictates_here() {
                self.drop_dictation(cx);
            } else if self.is_dictating() {
                self.finish_dictation(cx);
            }
            if let Some(place) = self.place()
                && let Some(local) = self.local.get_mut(&place)
            {
                local.draft.hold = None;
                if local
                    .terminal_error
                    .as_ref()
                    .is_some_and(|(_, was_working)| working != *was_working)
                {
                    local.terminal_error = None;
                }
            }
            if self.translates_here() {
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
            let terminal = cx.new(|cx| {
                let mut t = Terminal::new(thread, self.store.clone(), window, cx);
                t.instance = Some(instance);
                t.shown(true, window, cx);
                t
            });
            if self.field.focus_handle(cx).is_focused(window) || window.focused(cx).is_none() {
                terminal.focus_handle(cx).focus(window, cx);
            }
            self.terminal = Some(terminal);
        }
    }

    pub(super) fn show_history(&mut self, cx: &mut Context<Self>) {
        if self.terminal.is_some()
            && let Some(place) = self.place()
        {
            self.local.entry(place).or_default().split = true;
            cx.notify();
        }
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

    fn choose_view(&mut self, split: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).foreground || !self.offers_terminal(cx) {
            return;
        }
        let Some(place) = self.place() else { return };
        if self.owner(cx).is_some() {
            let local = self.local.entry(place).or_default();
            local.split = split;
            local.terminal_error = None;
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
        local.split = split;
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
                    this.local.entry(Place::Thread(id)).or_default().split = split;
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
        let split = local.split;
        let opening = owner.is_some_and(|o| !o.ready) || local.opening_terminal;
        let returning = local.returning.is_some();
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
            ("Terminal", Some(false)),
            ("Split", Some(true)),
        ] {
            let active = choice == owner.map(|_| split);
            let button = pill(name, active, cx)
                .debug_selector(move || name.into())
                .when(active, |d| d.bg(p.primary).text_color(p.on_primary))
                .child(name)
                .when(!opening && !returning && !active, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| match choice {
                        Some(split) => this.choose_view(split, window, cx),
                        None => this.return_to_native(window, cx),
                    }))
                });
            row = row.child(crate::features::menu(button, Feature::Terminal));
        }
        Some(row.when(opening || returning, |d| {
            d.when(*self.store.read(cx).link() == Link::Online, |d| {
                d.child(Spinner)
            })
            .child(if returning {
                "Returning to Native…"
            } else {
                "Opening terminal…"
            })
        }))
    }
}
