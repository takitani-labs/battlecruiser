//! The window owns navigation. The pane owns the open conversation.

mod accounts;
mod add_project;
mod browser_tabs;
mod closed;
mod closing;
mod corner;
mod dialog;
mod folders;
mod header;
mod kept;
mod links;
#[cfg(unix)]
pub mod machines;
mod panel;
mod phone;
mod pictures;
mod releases;
pub mod reload;
mod resume;
mod scribes;
mod sessions;
mod settings;
mod shortcuts;
mod sidebar;
mod start;
mod starts;
mod strip;
#[cfg(test)]
mod tests;
mod threads;
mod translation;
pub mod view;

use crate::keys::{self, context, in_part};
use crate::login::Login;
use crate::pane::{Pane, PaneEvent, Setting, Showing};
use crate::panel::Panel;
use crate::store::Store;
use crate::theme::{BAR, NARROW, Themed as _};
use crate::widgets::{Look, Type as _, action, focused_field, icon, reveal_caret};
use bc_proto::{AskId, Feature, ProjectId, ThreadId};
use corner::{Corner, CornerEvent};
use dialog::Layer;
use gpui::{
    App, AppContext as _, Context, Div, Entity, EntityInputHandler as _, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, KeyContext, MouseButton,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::WindowExt as _;
use gpui_component::input::{Copy, InputEvent, InputState, Paste};
use kept::{Bars, kept};
use reload::{Reload, Step};
use std::collections::BTreeSet;
use std::time::Duration;
use threads::{Row, Threads};
use view::Saved;

pub struct Shell {
    #[cfg(unix)]
    fleet: Option<gpui::WeakEntity<machines::Fleet>>,
    paused: Option<crate::theme::Scheme>,
    store: Entity<Store>,
    pane: Entity<Pane>,
    links: Entity<links::Links>,
    showing_links: bool,
    corner: Entity<Corner>,
    panel: Panel,
    focus: FocusHandle,
    sidebar: FocusHandle,
    threads: Entity<Threads>,
    pasted: bool,
    filter: Entity<InputState>,
    show_closed: FocusHandle,
    hidden: bool,
    overlay: bool,
    layer: Option<Layer>,
    /// The first snapshot was looked at.
    begun: bool,
    asked: bool,
    /// The stopped agents that the person was asked about.
    offered: BTreeSet<ThreadId>,
    starting: bool,
    delay: Option<Task<()>>,
    copying: Option<Task<()>>,
    finding_file: Option<Task<()>>,
    bars: Bars,
    strip: strip::Strip,
    /// What to show before anybody chose something.
    first: Option<Showing>,
    /// Thread shown before opening a new-thread composer.
    before_new: Option<ThreadId>,
    saved: Option<Saved>,
    reload: Reload,
    /// `None` where the window cannot turn it on or off.
    pub login: Option<Login>,
    _subscriptions: Vec<Subscription>,
}

/// Where F6 goes, from left to right.
#[derive(PartialEq)]
enum Part {
    Sidebar,
    Transcript,
    Composer,
    Panel,
}

/// What has the focus, with the question if it is the card of one.
pub type Keyboard = (FocusHandle, Option<AskId>);

fn narrow(window: &Window) -> bool {
    window.viewport_size().width < px(NARROW)
}

impl Shell {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let sidebar = cx.focus_handle();
        let show_closed = cx.focus_handle().tab_stop(true);
        let pane = cx.new(|cx| Pane::new(store.clone(), window, cx));
        let links = cx.new(|cx| links::Links::new(store.clone(), window, cx));
        let corner = cx.new(|_| Corner::new(store.clone()));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter threads"));
        let threads = cx.new(|_| Threads::new(store.clone(), sidebar.clone()));
        let subscriptions = vec![
            cx.on_focus_lost(window, |_, w, cx| cx.defer_in(w, Self::restore)),
            cx.on_focus(&focus, window, |_, w, cx| cx.defer_in(w, Self::restore)),
            // A sidebar that opens with the focus in it is drawn before the window knows that.
            cx.on_focus_in(&sidebar, window, |this, _, cx| {
                this.threads.update(cx, |_, cx| cx.notify())
            }),
            cx.observe_in(&store, window, |this, _, window, cx| this.sync(window, cx)),
            cx.subscribe_in(&threads, window, |this, _, row, window, cx| {
                this.pick_row(*row, false, window, cx);
            }),
            cx.subscribe_in(&links, window, |this, _, event, window, cx| match event {
                links::LinksEvent::Attach(marks) => {
                    this.showing_links = false;
                    if this.pane.read(cx).can_add_tabs(cx) {
                        this.pane
                            .update(cx, |pane, cx| pane.write_tags(marks, window, cx));
                    }
                    this.overlay = false;
                    this.uncover(window, cx);
                    this.focus_main(window, cx);
                    cx.notify();
                }
                links::LinksEvent::NewThread { project, marks } => {
                    this.showing_links = false;
                    this.open(Showing::New(*project), window, cx);
                    if this.pane.read(cx).can_add_tabs(cx) {
                        this.pane
                            .update(cx, |pane, cx| pane.write_tags(marks, window, cx));
                    }
                    this.overlay = false;
                    this.uncover(window, cx);
                    this.focus_main(window, cx);
                    cx.notify();
                }
                links::LinksEvent::OpenThread(id) => {
                    this.showing_links = false;
                    this.open(Showing::Thread(*id), window, cx);
                    cx.notify();
                }
                links::LinksEvent::OpenFile(path) => {
                    this.open_file(
                        &keys::OpenFile(
                            crate::transcript::Named {
                                path: path.clone(),
                                lines: None,
                            },
                            crate::transcript::Wish::Open,
                            None,
                        ),
                        window,
                        cx,
                    );
                }
                links::LinksEvent::OpenSettings => {
                    this.settings(settings::Section::Links, None, window, cx);
                }
                links::LinksEvent::Close => {
                    this.showing_links = false;
                    this.focus_main(window, cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&corner, window, |this, _, event, window, cx| match event {
                CornerEvent::Open(id) => this.open_subagent(*id, window, cx),
                CornerEvent::OpenPanel => this.open_subagents_list(window, cx),
            }),
            cx.subscribe_in(&pane, window, |this, _, event, window, cx| match event {
                PaneEvent::ChooseAccounts => this.choose_accounts(window, cx),
                PaneEvent::ChooseScribe => {
                    this.settings(settings::Section::Dictation, None, window, cx)
                }
                PaneEvent::ChooseTranslator => {
                    this.settings(settings::Section::Translation, None, window, cx)
                }
                PaneEvent::Refused => {
                    if matches!(this.reload.at, Step::Saving) {
                        this.reload.at = Step::Rest;
                    }
                    this.uncover(window, cx)
                }
                PaneEvent::Saved if this.paused.is_some() => {}
                PaneEvent::Saved if matches!(this.reload.at, Step::Saving) => {
                    this.all_saved(window, cx)
                }
                PaneEvent::Saved => this.quit(window, cx),
                PaneEvent::AgentView => cx.notify(),
                PaneEvent::Started(id) => {
                    this.before_new = None;
                    this.threads.update(cx, |list, cx| {
                        list.select(Some(Showing::Thread(*id)), false, cx)
                    });
                    // The person waits for an answer, so nothing covers it.
                    let tab = this.panel.tab().filter(|_| this.beside(window).is_some());
                    this.show_tab(tab, window, cx);
                }
                PaneEvent::Pictures(shots, at) => {
                    this.pictures(shots.clone(), *at, None, window, cx)
                }
                PaneEvent::Picture(item, index) => this.show_picture(*item, *index, window, cx),
                PaneEvent::Subagent(id) => this.open_subagent(*id, window, cx),
                PaneEvent::File(named) => this.open_file(
                    &keys::OpenFile(named.clone(), crate::transcript::Wish::Open, None),
                    window,
                    cx,
                ),
                PaneEvent::Finding => this.sync_corner(cx),
            }),
            cx.subscribe(&store, |this, store, event, cx| {
                if let crate::store::StoreEvent::Removal {
                    thread,
                    from_tab,
                    why,
                } = event
                {
                    this.removal(*thread, *from_tab, why.as_deref(), cx);
                }
                if *event == crate::store::StoreEvent::Link
                    && *store.read(cx).link() == crate::store::Link::Online
                {
                    this.reconnect_picture(cx);
                }
                if *event == crate::store::StoreEvent::Recent {
                    this.refresh_places(cx);
                }
            }),
            cx.subscribe(&filter, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refilter(cx);
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.paused.is_some() {
                    return;
                }
                this.overlay = false;
                this.settle(window, cx);
                if !this.visible(window) && this.sidebar.contains_focused(window, cx) {
                    this.focus_main(window, cx);
                }
                cx.notify();
            }),
        ];
        let mut shell = Self {
            #[cfg(unix)]
            fleet: None,
            paused: None,
            panel: Panel::new(store.clone(), px(panel::FIRST)),
            store,
            pane,
            links,
            showing_links: false,
            corner,
            focus,
            sidebar,
            threads,
            pasted: false,
            filter,
            show_closed,
            hidden: false,
            overlay: false,
            layer: None,
            begun: false,
            asked: false,
            offered: BTreeSet::new(),
            starting: false,
            delay: None,
            copying: None,
            finding_file: None,
            bars: Bars::new(cx),
            strip: strip::Strip::default(),
            first: None,
            before_new: None,
            saved: None,
            reload: Reload::default(),
            login: None,
            _subscriptions: subscriptions,
        };
        if !shell.store.read(cx).is_known() {
            shell.delay = Some(cx.spawn(async |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.starting = true;
                    cx.notify();
                });
            }));
        }
        shell.sync(window, cx);
        shell
    }

    pub(crate) fn store(&self) -> &Entity<Store> {
        &self.store
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.paused.is_some() {
            return;
        }
        self.panel.refresh(cx);
        self.sync_corner(cx);
        if self.store.read(cx).is_known() {
            self.put_away(window, cx);
        }
        self.check_version(window, cx);
        if self.store.read(cx).is_known() {
            self.delay = None;
            let query = self.filter.read(cx).value();
            self.threads.update(cx, |list, cx| list.sync(&query, cx));
            let store = self.store.read(cx);
            let missing = match self.pane.read(cx).showing() {
                None => !self.threads.read(cx).open().is_empty(),
                Some(Showing::New(id)) => store.project(id).is_none(),
                Some(Showing::Thread(id)) => store.thread(id).is_none(),
            };
            let first = self.first.take().filter(|first| match first {
                Showing::New(id) => store.project(*id).is_some(),
                Showing::Thread(id) => store.thread(*id).is_some(),
            });
            if missing || first.is_some() {
                let newest = self.threads.read(cx).open().first().copied();
                let reveal = first.is_some();
                let what = first.or(newest.map(Showing::Thread));
                self.show(what, reveal, window, cx);
            }
            let store = self.store.read(cx);
            let bare = store.projects().next().is_none() && store.accounts().any(|a| a.in_use());
            let first = !std::mem::replace(&mut self.begun, true);
            self.first_choice(window, cx);
            if first && bare && self.layer.is_none() {
                self.add_project(window, cx);
            }
            self.offer_to_resume(window, cx);
        }
        cx.notify();
    }

    fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing_links && !self.store.read(cx).has(Feature::Links) {
            self.showing_links = false;
            self.focus_main(window, cx);
        }
        if self.panel.tab().is_some_and(|tab| !self.panel.has(tab)) {
            self.close_panel(window, cx);
        }
        self.panel.forget_off();
        let layer = self.layer.as_ref().map(|layer| &layer.content);
        let feature = match layer {
            Some(dialog::Dialog::Phone(..)) => Feature::Phone,
            Some(dialog::Dialog::Releases(_)) => Feature::Releases,
            Some(dialog::Dialog::BrowserTabs(..)) => Feature::BrowserTabs,
            Some(dialog::Dialog::Sessions(..)) => Feature::Continue,
            Some(dialog::Dialog::Settings(view, _)) => {
                return view
                    .clone()
                    .update(cx, |view, cx| view.put_away(window, cx));
            }
            _ => return,
        };
        if !self.store.read(cx).has(feature) {
            self.dismiss(window, cx);
        }
    }

    pub(crate) fn open(&mut self, what: Showing, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Some(what), false, window, cx);
    }

    fn show(
        &mut self,
        what: Option<Showing>,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.showing_links = false;
        // Whatever somebody does to a thread there, they see it behind.
        if matches!(
            self.layer.as_ref().map(|l| &l.content),
            Some(dialog::Dialog::Closed(..))
        ) {
            self.layer = None;
        }
        let previous = self.pane.read(cx).showing();
        match (previous, what) {
            (Some(Showing::Thread(id)), Some(Showing::New(_))) => self.before_new = Some(id),
            (_, Some(Showing::New(_))) => {}
            _ => self.before_new = None,
        }
        if previous != what {
            self.finding_file = None;
            self.uncover(window, cx);
        }
        self.pane.update(cx, |pane, cx| pane.show(what, window, cx));
        self.panel.from = None;
        self.show_tab(self.panel.tab(), window, cx);
        self.threads
            .update(cx, |list, cx| list.select(what, reveal, cx));
        if self.layer.is_none() {
            self.overlay = false;
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    fn keyboard(&self, window: &Window, cx: &App) -> Option<Keyboard> {
        let ask = self.pane.read(cx).ask();
        let ask = ask.filter(|_| in_part(window, context::CARD));
        Some((window.focused(cx)?, ask))
    }

    fn go_back(&mut self, (to, ask): Keyboard, window: &mut Window, cx: &mut Context<Self>) {
        if self.paused.is_some() {
            return;
        }
        // Nobody has read another question yet, and it takes a single key as its answer.
        if ask.is_some() && ask != self.pane.read(cx).ask() {
            self.focus_main(window, cx);
        } else {
            to.focus(window, cx);
        }
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.paused.is_some() {
            return;
        }
        if let Some(layer) = &self.layer {
            layer.focus.focus(window, cx);
        } else if self.overlay {
            self.sidebar.focus(window, cx);
        } else {
            self.focus_main(window, cx);
        }
    }

    /// The composer, or the panel over it.
    fn focus_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.paused.is_some() {
            return;
        }
        self.settle(window, cx);
        if self.covered(window) {
            return self.focus_panel(window, cx);
        }
        self.panel.from = None;
        if self.pane.read(cx).showing().is_some() {
            self.pane
                .update(cx, |pane, cx| pane.focus_composer(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
    }

    /// What is selected looks as if it would be copied, wherever the focus is.
    fn copy_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(layer) = &self.layer {
            if let dialog::Dialog::Releases(notice) = &layer.content {
                notice.view.update(cx, |view, cx| view.copy_selected(cx));
            }
            return;
        }
        let (here, covered) = (in_part(window, context::PANEL), self.covered(window));
        for panel in [here, !here] {
            let there = if panel {
                (self.panel.made()).is_some_and(|made| made.copy_selected(window, cx))
            } else {
                !covered && self.pane.update(cx, |pane, cx| pane.copy_selected(cx))
            };
            if there {
                return;
            }
        }
    }

    fn current_project(&self, cx: &App) -> Option<ProjectId> {
        let store = self.store.read(cx);
        let current = match self.pane.read(cx).showing() {
            Some(Showing::Thread(id)) => store.thread(id).map(|t| t.project),
            Some(Showing::New(id)) => Some(id),
            None => None,
        };
        current
            .or_else(|| store.newest(None).map(|t| t.project))
            .or_else(|| {
                let mut projects = store.projects();
                let one = projects.next()?;
                projects.next().is_none().then_some(one.id)
            })
    }

    fn new_thread(&mut self, choose: bool, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_project(cx);
        if let Some(id) = current
            && !choose
        {
            self.open(Showing::New(id), window, cx);
        } else {
            self.choose_project(current, window, cx);
        }
    }

    fn new_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choose = self.store.read(cx).projects().nth(1).is_some();
        self.new_thread(choose, window, cx);
    }

    fn open_row(&mut self, id: Option<ThreadId>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = id {
            self.show(Some(Showing::Thread(id)), true, window, cx);
        }
    }

    fn set_tab_switch(
        &mut self,
        mode: view::TabSwitch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.threads.update(cx, |list, _| {
            std::sync::Arc::make_mut(&mut list.layout).tab_switch = mode;
            list.reset_cycle();
        });
        self.save_view_now(window, cx);
        cx.notify();
    }

    fn step_thread(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(step) = self.threads.read(cx).step(forward, cx) else {
            return;
        };
        self.open_row(Some(step.thread), window, cx);
        if step.smart {
            self.threads.update(cx, |list, _| list.mark_cycled());
        }
        if step.asks {
            self.pane.update(cx, |pane, cx| pane.await_ask(window, cx));
        }
    }

    fn needs_you(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.update(cx, |pane, cx| pane.go_to_ask(window, cx)) {
            self.uncover(window, cx);
            self.overlay = false;
            cx.notify();
            return;
        }
        let store = self.store.read(cx);
        let order = &self.threads.read(cx).order;
        let current = self.pane.read(cx).showing();
        let news = |id| store.thread(id).is_some_and(|t| t.unseen);
        if matches!(current, Some(Showing::Thread(id)) if news(id)) && self.covered(window) {
            self.uncover(window, cx);
            return self.close_overlay(window, cx);
        }
        let start = order
            .iter()
            .position(|id| current == Some(Showing::Thread(*id)))
            .map_or(0, |i| i + 1);
        let mut others = order
            .iter()
            .cycle()
            .skip(start)
            .take(order.len())
            .filter(|id| current != Some(Showing::Thread(**id)))
            .filter_map(|id| store.thread(*id))
            .filter(|t| t.is_open());
        let next = others
            .clone()
            .find(|t| t.needs_you())
            .or_else(|| others.find(|t| t.unseen))
            .map(|t| (t.id, t.needs_you()));
        if let Some((id, asks)) = next {
            self.open_row(Some(id), window, cx);
            if asks {
                self.pane.update(cx, |pane, cx| pane.await_ask(window, cx));
            }
        }
    }

    fn visible(&self, window: &Window) -> bool {
        if narrow(window) {
            self.overlay
        } else {
            !self.hidden
        }
    }

    fn toggle(&mut self, filter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let show = filter || !self.visible(window);
        if narrow(window) {
            self.overlay = show;
        } else {
            self.hidden = !show;
        }
        self.settle(window, cx);
        if filter {
            window.focus(&self.filter.focus_handle(cx), cx);
        } else if show && narrow(window) {
            self.sidebar.focus(window, cx);
        } else if !in_part(window, context::PANEL) {
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    fn cycle(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.covered(window);
        let thread = self.pane.read(cx).thread().is_some();
        // The panel can show a transcript too.
        let here = if in_part(window, context::SIDEBAR) {
            Part::Sidebar
        } else if in_part(window, context::PANEL) {
            Part::Panel
        } else if in_part(window, context::TRANSCRIPT) {
            Part::Transcript
        } else {
            Part::Composer
        };
        let mut parts = vec![];
        for (part, there) in [
            (Part::Sidebar, self.visible(window)),
            (Part::Transcript, thread && !covered),
            (Part::Composer, !covered),
            (Part::Panel, self.panel.made().is_some()),
        ] {
            if there {
                parts.push(part);
            }
        }
        if !forward {
            parts.reverse();
        }
        let at = parts.iter().position(|part| *part == here);
        let next = at.map_or(0, |at| (at + 1) % parts.len());
        let Some(next) = parts.get(next) else {
            return;
        };
        self.overlay &= *next == Part::Sidebar;
        if !covered {
            self.panel.from = None;
        }
        match next {
            Part::Sidebar => self.sidebar.focus(window, cx),
            Part::Transcript => self
                .pane
                .update(cx, |pane, cx| pane.focus_transcript(window, cx)),
            Part::Composer => self.focus_main(window, cx),
            Part::Panel => self.focus_panel(window, cx),
        }
        cx.notify();
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        let in_filter =
            self.filter.focus_handle(cx).is_focused(window) || self.show_closed.is_focused(window);
        if self.layer.is_some() {
            self.dismiss(window, cx);
        } else if in_filter && !self.filter.read(cx).value().is_empty() {
            self.threads
                .update(cx, |list, _| list.filter_closed = false);
            self.filter
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.refilter(cx);
            window.focus(&self.filter.focus_handle(cx), cx);
        } else if self.overlay || in_part(window, context::SIDEBAR) {
            if self.filter.read(cx).value().is_empty() {
                self.threads
                    .update(cx, |list, cx| list.set_filter_closed("", false, cx));
            }
            self.close_overlay(window, cx);
        } else if self.covered(window) {
            self.close_panel(window, cx);
        } else if in_part(window, context::PANEL) {
            self.focus_main(window, cx);
        }
    }

    /// In what the panel shows for whoever is in it, and otherwise in the conversation.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if in_part(window, context::PANEL) {
            if let Some(made) = self.panel.made() {
                made.find(window, cx);
            }
        } else if self.pane.read(cx).thread().is_some() {
            self.overlay = false;
            self.uncover(window, cx);
            self.pane.update(cx, |pane, cx| pane.find(window, cx));
            cx.notify();
        }
    }

    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = false;
        self.focus_main(window, cx);
        cx.notify();
    }

    /// What the menu of a closed thread has, also where a dialog lists it.
    fn on_closed(&self, root: Div, cx: &Context<Self>) -> Div {
        root.on_action(cx.listener(|s, one: &keys::RenameThread, w, cx| s.rename(one.0, w, cx)))
            .on_action(cx.listener(|s, one: &keys::ReopenThread, w, cx| s.reopen(one.0, w, cx)))
            .on_action(cx.listener(|s, one: &keys::RemoveWorktree, w, cx| {
                s.uncover(w, cx);
                s.open(Showing::Thread(one.0), w, cx);
                s.store
                    .update(cx, |store, cx| store.remove_worktree(one.0, false, cx));
            }))
    }

    fn globals(&self, root: Div, cx: &Context<Self>) -> Div {
        let root = self.on_closed(root, cx);
        root.on_key_down(cx.listener(|s, event, window, cx| {
            let field = in_part(window, "Input") || in_part(window, context::TERMINAL);
            if !field && !s.covered(window) && s.pane.read(cx).showing().is_some() {
                s.pane
                    .update(cx, |pane, cx| pane.type_in_composer(event, window, cx));
                if s.overlay && !s.sidebar.contains_focused(window, cx) {
                    s.overlay = false;
                    cx.notify();
                }
            }
        }))
        .on_action(cx.listener(|s, _: &keys::NewThread, w, cx| s.new_thread(false, w, cx)))
        .on_action(cx.listener(|s, _: &keys::NewThreadIn, w, cx| s.new_thread(true, w, cx)))
        .on_action(cx.listener(|s, _: &keys::AddProject, w, cx| s.add_project(w, cx)))
        .on_action(cx.listener(|s, _: &keys::ShowBrowserTabs, w, cx| s.browser_tabs(w, cx)))
        .on_action(cx.listener(|s, _: &keys::ShowLinks, w, cx| s.toggle_links(w, cx)))
        .on_action(cx.listener(|s, _: &keys::ContinueSession, w, cx| s.sessions(w, cx)))
        .on_action(cx.listener(|s, _: &keys::FilterThreads, w, cx| s.toggle(true, w, cx)))
        .on_action(cx.listener(|s, _: &keys::Find, w, cx| s.find(w, cx)))
        .on_action(cx.listener(|s, _: &keys::PreviousPrompt, w, cx| {
            if !s.showing_links && !s.covered(w) {
                s.pane.update(cx, |pane, cx| pane.step_prompt(false, cx));
            }
        }))
        .on_action(cx.listener(|s, _: &keys::NextPrompt, w, cx| {
            if !s.showing_links && !s.covered(w) {
                s.pane.update(cx, |pane, cx| pane.step_prompt(true, cx));
            }
        }))
        .on_action(cx.listener(|s, _: &keys::ToggleSidebar, w, cx| s.toggle(false, w, cx)))
        .on_action(cx.listener(|s, _: &keys::NextThread, w, cx| s.step_thread(true, w, cx)))
        .on_action(cx.listener(|s, _: &keys::PreviousThread, w, cx| s.step_thread(false, w, cx)))
        .on_action(cx.listener(|s, row: &keys::OpenRow, w, cx| {
            s.open_row(s.threads.read(cx).number(row.0), w, cx)
        }))
        .on_action(cx.listener(|s, _: &keys::NextNeedsYou, w, cx| s.needs_you(w, cx)))
        .on_action(cx.listener(|s, one: &keys::SnoozeThread, w, cx| s.snooze(one.0, w, cx)))
        .on_action(cx.listener(|s, one: &keys::UnsnoozeThread, w, cx| s.unsnooze(one.0, w, cx)))
        .on_action(
            cx.listener(|s, all: &keys::SnoozeProject, w, cx| s.snooze_project(all.0, w, cx)),
        )
        .on_action(
            cx.listener(|s, all: &keys::UnsnoozeProject, w, cx| s.unsnooze_project(all.0, w, cx)),
        )
        .on_action(cx.listener(|s, one: &keys::CloseThread, w, cx| s.close(one.0, w, cx)))
        .on_action(cx.listener(|s, _: &keys::PickAccount, w, cx| s.pick(Setting::Account, w, cx)))
        .on_action(cx.listener(|s, _: &keys::PickModel, w, cx| s.pick(Setting::Model, w, cx)))
        .on_action(cx.listener(|s, _: &keys::PickEffort, w, cx| s.pick(Setting::Effort, w, cx)))
        .on_action(cx.listener(|s, _: &keys::ToggleWorktree, _, cx| {
            if s.store.read(cx).has(Feature::Worktree) {
                s.pane.update(cx, |pane, cx| pane.toggle_worktree(cx))
            } else {
                cx.propagate();
            }
        }))
        .on_action(cx.listener(|s, to: &keys::StartHere, _, cx| {
            s.pane
                .update(cx, |pane, cx| pane.start_here(to.0, to.1, cx))
        }))
        .on_action(cx.listener(|s, _: &keys::ShowStarts, w, cx| {
            s.settings(settings::Section::Worktrees, None, w, cx)
        }))
        .on_action(cx.listener(|s, _: &keys::ShowSkills, w, cx| {
            s.settings(settings::Section::Skills, None, w, cx)
        }))
        .on_action(cx.listener(|s, with: &keys::WorkWith, _, cx| {
            s.pane.update(cx, |pane, cx| pane.work_with(with.0, cx))
        }))
        .on_action(cx.listener(|s, one: &keys::OpenThread, w, cx| {
            s.uncover(w, cx);
            s.open(Showing::Thread(one.0), w, cx);
        }))
        .on_action(cx.listener(|s, _: &keys::Dictate, w, cx| s.dictate(w, cx)))
        .on_action(cx.listener(|s, _: &keys::Translate, w, cx| s.translate(w, cx)))
        .on_action(cx.listener(|s, _: &keys::ToggleTranslateDictation, w, cx| {
            s.pane.update(cx, |p, cx| {
                p.toggle_translation(crate::pane::TranslationMode::Dictation, w, cx)
            })
        }))
        .on_action(cx.listener(|s, _: &keys::ToggleTranslateOnSend, w, cx| {
            s.pane.update(cx, |p, cx| {
                p.toggle_translation(crate::pane::TranslationMode::Send, w, cx)
            })
        }))
        .on_action(cx.listener(|s, _: &keys::ShowTranslation, w, cx| {
            s.settings(settings::Section::Translation, None, w, cx)
        }))
        .on_action(cx.listener(|s, _: &keys::NextPart, w, cx| s.cycle(true, w, cx)))
        .on_action(cx.listener(|s, _: &keys::PreviousPart, w, cx| s.cycle(false, w, cx)))
        .on_action(cx.listener(|s, _: &keys::ShowKeys, w, cx| s.keys(w, cx)))
        .on_action(cx.listener(|s, tab: &keys::OpenTab, w, cx| s.tab_key(tab.0, w, cx)))
        .on_action(cx.listener(|s, _: &keys::ShowSettings, w, cx| s.choose_accounts(w, cx)))
        .on_action(cx.listener(|s, _: &keys::ShowFeatures, w, cx| {
            s.settings(settings::Section::Features, None, w, cx)
        }))
        .on_action(cx.listener(|s, _: &keys::ShowLayout, w, cx| {
            s.settings(settings::Section::Layout, None, w, cx)
        }))
        .on_action(cx.listener(|s, project: &keys::NewInProject, w, cx| {
            if s.store.read(cx).project(project.0).is_some() {
                s.open(Showing::New(project.0), w, cx);
            }
        }))
        .on_action(cx.listener(|s, action: &keys::FoldAll, _, cx| {
            s.threads
                .update(cx, |list, cx| list.fold(None, action.0, cx));
            cx.notify();
        }))
        .on_action(cx.listener(|s, of: &keys::SortAgain, _, cx| {
            s.threads.update(cx, |list, cx| list.sort_again(of.0, cx));
            cx.notify();
        }))
        .on_action(cx.listener(|s, action: &keys::SetAgentView, w, cx| {
            s.pane.update(cx, |p, cx| p.choose_view(action.0, w, cx))
        }))
        .on_action(cx.listener(|s, _: &keys::ToggleAgentTerminal, w, cx| {
            if !keys::held(cx)
                && !s.showing_links
                && !s.overlay
                && let Some(next) = s.pane.read(cx).agent_toggle(cx)
            {
                s.uncover(w, cx);
                s.pane.update(cx, |p, cx| p.choose_view(next, w, cx));
            }
        }))
        .on_action(cx.listener(|s, off: &keys::TurnOff, w, cx| s.turn_off(off.0, w, cx)))
        .on_action(cx.listener(|s, _: &keys::ShowPhone, w, cx| s.phone(w, cx)))
        .on_action(cx.listener(|s, _: &keys::Reload, w, cx| s.reload(w, cx)))
        .on_action(cx.listener(|s, _: &keys::Quit, w, cx| s.quit(w, cx)))
        .on_action(
            cx.listener(|s, one: &keys::ShowPicture, w, cx| s.show_picture(one.0, one.1, w, cx)),
        )
        .on_action(cx.listener(Self::use_prompt))
        .on_action(cx.listener(Self::open_file))
    }

    fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).has(Feature::Dictation) {
            return cx.propagate();
        }
        if keys::held(cx) {
            return;
        }
        // It ends from anywhere, and the person stays there.
        if !self.pane.read(cx).is_dictating() {
            self.overlay = false;
            self.uncover(window, cx);
        }
        self.pane.update(cx, |pane, cx| pane.dictate(window, cx));
        cx.notify();
    }

    fn translate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).has(Feature::Translate) {
            return cx.propagate();
        }
        if keys::held(cx) {
            return;
        }
        self.pane
            .update(cx, |pane, cx| pane.translate_draft(window, cx));
        cx.notify();
    }

    fn toggle_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).has(Feature::Links) {
            cx.propagate();
            return;
        }
        if self.showing_links {
            self.showing_links = false;
            self.focus_main(window, cx);
            cx.notify();
            return;
        }
        let target = if self.pane.read(cx).can_add_tabs(cx) {
            match self.pane.read(cx).showing() {
                Some(Showing::Thread(id)) => self
                    .store
                    .read(cx)
                    .thread(id)
                    .map(|t| {
                        let raw = t.title.trim();
                        if raw.is_empty() {
                            "current thread".into()
                        } else {
                            let mut chars = raw.chars();
                            let mut short: String = chars.by_ref().take(32).collect();
                            if chars.next().is_some() {
                                short.push('…');
                            }
                            short
                        }
                    })
                    .or_else(|| Some("current thread".into())),
                Some(Showing::New(pid)) => self
                    .store
                    .read(cx)
                    .project(pid)
                    .map(|p| format!("new thread in {}", p.name)),
                None => None,
            }
        } else {
            None
        };
        self.showing_links = true;
        self.overlay = false;
        self.links.update(cx, |links, cx| {
            links.set_active_target(target, cx);
            links.open(window, cx);
        });
        cx.notify();
    }

    fn pick(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = false;
        self.uncover(window, cx);
        self.pane
            .update(cx, |pane, cx| pane.pick(setting, window, cx));
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.load_picture(window, cx);
        self.save_view(window, cx);
        if std::mem::take(&mut self.pasted) {
            reveal_caret(window.focused_input(cx), window, cx);
        }
        if !cx.has_active_drag() && self.threads.read(cx).held.is_some() {
            self.threads.update(cx, |list, _| list.held = None);
        }
        let visible = self.visible(window);
        if !visible || self.threads.read(cx).rows.is_empty() {
            self.threads.update(cx, |list, cx| list.clock.set(None, cx));
        }
        let ticking = self.threads.read(cx).tabs_ticking();
        self.strip
            .clock
            .set(ticking.then_some(Duration::from_secs(60)), cx);
        let covered = self.covered(window);
        let pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(narrow(window), |d| {
                let p = cx.palette();
                let pane = self.pane.read(cx);
                let machine = if !self.showing_links && pane.thread().is_some() {
                    pane.machine_badge(cx)
                } else {
                    None
                };
                d.child(
                    div()
                        .h(px(if machine.is_some() { BAR } else { 36. }))
                        .justify_between()
                        .px(px(4.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .bg(p.sidebar)
                        .border_b_1()
                        .border_color(p.line)
                        .child(
                            action("threads", Look::Ghost, cx)
                                .child(icon("icons/panel-left.svg", 16., p.text_2))
                                .child("Threads")
                                .on_click(cx.listener(|s, _, w, cx| s.toggle(false, w, cx))),
                        )
                        .children(machine.map(|badge| badge.w(px(260.)))),
                )
            })
            .children(self.banner(cx))
            .when(
                !self.showing_links
                    && self.threads.read(cx).layout.tabs
                    && self.pane.read(cx).showing().is_some(),
                |d| d.child(kept(&self.bars.strip, strip::HEIGHT, cx)),
            )
            .when(
                !self.showing_links && self.pane.read(cx).thread().is_some(),
                |d| d.child(kept(&self.bars.header, BAR, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!covered, |d| {
                        let room = self.room(window);
                        let panel = (!self.showing_links && self.panel.made().is_some())
                            .then(|| self.beside(window))
                            .flatten()
                            .unwrap_or(px(0.));
                        let pane_width = room - panel;
                        self.corner.update(cx, |c, _| c.pane_width = room);
                        self.pane
                            .update(cx, |p, cx| p.set_pane_width(pane_width, window, cx));
                        // As a block it gives a pane with a long approval the width of its content.
                        d.child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .map(|d| {
                                    if self.showing_links {
                                        d.child(self.links.clone())
                                    } else if self.pane.read(cx).showing().is_some() {
                                        d.child(self.pane.clone()).child(self.corner.clone())
                                    } else {
                                        d.child(self.start(window, cx))
                                    }
                                }),
                        )
                    })
                    .when(!self.showing_links, |d| d.children(self.side(window, cx))),
            );
        let p = cx.palette();
        let mut own = KeyContext::default();
        own.add(context::SHELL);
        if self.layer.is_some() {
            own.add(context::COVERED);
        }
        div()
            .relative()
            .size_full()
            .flex()
            .bg(p.display)
            .text_color(p.text)
            .t13()
            .key_context(own)
            .track_focus(&self.focus)
            .capture_key_up(keys::released)
            .capture_any_mouse_down(|_, _, cx| keys::stay(cx))
            .capture_action(cx.listener(|s, _: &Paste, window, cx| {
                if in_part(window, context::COMPOSER) || in_part(window, context::CARD) {
                    return;
                }
                cx.stop_propagation();
                // Every other field has one line.
                let text = crate::clipboard::text(cx).map(|text| text.replace('\n', ""));
                if let Some(text) = text.filter(|text| !text.is_empty())
                    && let Some(field) = focused_field(window, cx)
                {
                    field.update(cx, |field, cx| {
                        field.replace_text_in_range(None, &text, window, cx)
                    });
                    s.pasted = true;
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|s, _: &Copy, window, cx| {
                let field = focused_field(window, cx);
                if field.is_none_or(|field| field.read(cx).selected_range().is_empty()) {
                    s.copy_selected(window, cx);
                }
            }))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(|s, _: &keys::StopTurn, _, cx| {
                s.pane.update(cx, |pane, cx| pane.stop_turn(cx));
            }))
            .when(self.layer.is_none(), |d| self.globals(d, cx))
            .when(visible && !self.overlay, |d| {
                d.child(self.sidebar(window, cx))
            })
            .child(pane)
            .when(self.overlay, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(p.scrim)
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|s, _, window, cx| s.close_overlay(window, cx)),
                        ),
                )
                .child(
                    self.sidebar(window, cx)
                        .absolute()
                        .top_0()
                        .left_0()
                        .occlude(),
                )
            })
            .children(self.dialog(window, cx))
    }
}
