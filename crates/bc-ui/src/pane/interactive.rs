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
                    .is_some_and(|account| account.engine == "claude" && account.in_use()))
    }

    pub(super) fn sync_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.owner(cx).is_some() {
            if self.dictates_here() {
                self.drop_dictation(cx);
            } else if self.is_dictating() {
                self.finish_dictation(cx);
            }
            if let Some(place) = self.place()
                && let Some(local) = self.local.get_mut(&place)
            {
                local.draft.hold = None;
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

    fn choose_view(&mut self, split: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).foreground || !self.offers_terminal(cx) {
            return;
        }
        let Some(place) = self.place() else { return };
        if self.owner(cx).is_some() {
            self.local.entry(place).or_default().split = split;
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
        let split = self.current()?.split;
        let waiting = owner.is_some_and(|o| !o.ready) || self.current()?.opening_terminal;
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
                .when_some(choice, |d, split| {
                    d.on_click(
                        cx.listener(move |this, _, window, cx| this.choose_view(split, window, cx)),
                    )
                });
            row = row.child(crate::features::menu(button, Feature::Terminal));
        }
        Some(row.when(waiting, |d| {
            d.when(*self.store.read(cx).link() == Link::Online, |d| {
                d.child(Spinner)
            })
            .child("Opening Claude Code…")
        }))
    }
}
