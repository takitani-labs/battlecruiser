mod families;
mod order;
mod projects;

use super::view::{Layout, TabSwitch};
use crate::format::{age, clock, now};
use crate::keys::{
    CloseThread, RemoveWorktree, RenameThread, ReopenThread, SnoozeThread, UnsnoozeProject,
    UnsnoozeThread,
};
use crate::marks::{Mark, mark};
use crate::names::logo;
use crate::pane::Showing;
use crate::place::Apart;
use crate::rank;
use crate::shortcuts::{Command, key_of};
use crate::store::Store;
use crate::theme::{AGE, CONTROL, GUTTER, Themed as _};
use crate::widgets::{
    Clock, Move, Type as _, avatar, icon, open_menu, ring, unless_covered, unless_menu,
};
use bc_proto::{Feature, Millis, ProjectId, State, Thread, ThreadId};
use families::Families;
use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use order::Held;
pub(super) use order::{Order, hold, pull};
use projects::Stack;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const ROW: f32 = 72.;
const COMPACT: f32 = 52.;
const INSET: f32 = 8.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Thread(ThreadId),
    Project(ProjectId),
}

impl Row {
    pub fn thread(self) -> Option<ThreadId> {
        match self {
            Self::Thread(id) => Some(id),
            Self::Project(_) => None,
        }
    }
}

/// What stands at the right of a row: what the thread is up to, and since when.
#[derive(Debug, PartialEq)]
struct Label {
    state: Option<(&'static str, Mark)>,
    time: String,
}

pub(super) fn word(mark: Mark) -> &'static str {
    match mark {
        Mark::Approval => "Approval",
        Mark::Question => "Question",
        Mark::Working => "Working",
        Mark::Background => "Background",
        Mark::Limit => "Limit",
        Mark::Failed => "Failed",
        Mark::Done => "Done",
    }
}

pub(super) fn state(thread: &Thread, now: Millis) -> Option<Mark> {
    if thread.closed.is_some() {
        return None;
    }
    Some(match thread.state {
        State::Approval => Mark::Approval,
        State::Question => Mark::Question,
        State::Working => Mark::Working,
        State::Background => Mark::Background,
        State::Limited { until: Some(at) } if at <= now => return None,
        State::Limited { .. } => Mark::Limit,
        State::Failed => Mark::Failed,
        State::Idle if thread.unseen => Mark::Done,
        State::Idle => return None,
    })
}

fn label(thread: &Thread, now: Millis) -> Label {
    let state = state(thread, now).map(|m| (word(m), m));
    let time = match (thread.closed, thread.snoozed, thread.state) {
        (Some(at), _, _) => format!("Closed {}", age(now.saturating_sub(at))),
        (_, _, State::Limited { until: Some(at) }) if at <= now => "Limit over".into(),
        (_, _, State::Limited { until }) => until.map(|at| clock(at, now)).unwrap_or_default(),
        (_, Some(at), State::Idle) if !thread.unseen => {
            format!("Snoozed {}", age(now.saturating_sub(at)))
        }
        (_, _, State::Idle) => age(now.saturating_sub(thread.returned)),
        _ => age(now.saturating_sub(thread.since)),
    };
    Label { state, time }
}

/// Its last turn ended and nobody has looked.
pub(super) fn unread(thread: &Thread) -> bool {
    let ended = matches!(
        thread.state,
        State::Failed | State::Background | State::Idle
    );
    thread.unseen && ended
}

/// Priority tier of an open thread for smart Ctrl+Tab:
/// 0 = approval or question, 1 = failed or unread finished turn, 2 = other non-working thread.
fn priority_tier(thread: &Thread) -> Option<u8> {
    if !thread.is_open() || thread.state == State::Working {
        return None;
    }
    if thread.needs_you() {
        Some(0)
    } else if thread.unseen || matches!(thread.state, State::Failed) {
        Some(1)
    } else {
        Some(2)
    }
}

pub(super) struct Step {
    pub thread: ThreadId,
    pub asks: bool,
    pub smart: bool,
}

fn ordered<'a>(threads: impl Iterator<Item = &'a Thread>) -> Vec<ThreadId> {
    let mut threads: Vec<_> = threads.collect();
    threads.sort_unstable_by_key(|thread| thread.order());
    threads.into_iter().map(|thread| thread.id).collect()
}

#[derive(Default)]
pub(super) struct Names {
    pub title: String,
    pub project: String,
    pub account: String,
    folded: String,
    pub tint: usize,
    pub logo: Option<&'static str>,
}

impl Names {
    fn update(&mut self, title: &str, project: &str, account: &str) {
        if (
            self.title.as_str(),
            self.project.as_str(),
            self.account.as_str(),
        ) != (title, project, account)
        {
            title.clone_into(&mut self.title);
            project.clone_into(&mut self.project);
            account.clone_into(&mut self.account);
            self.folded = rank::fold(&format!("{title} {project} {account}"));
        }
    }
}

fn matches<'a>(
    order: &'a [ThreadId],
    names: &'a HashMap<ThreadId, Names>,
    words: &'a [&'a str],
) -> impl Iterator<Item = ThreadId> + 'a {
    order.iter().copied().filter(move |id| {
        names
            .get(id)
            .is_some_and(|name| rank::has_words(words, &name.folded))
    })
}

#[cfg(test)]
fn matching(order: &[ThreadId], names: &HashMap<ThreadId, Names>, query: &str) -> Vec<ThreadId> {
    if query.is_empty() {
        return order.to_vec();
    }
    let query = rank::fold(query);
    let words: Vec<_> = query.split_whitespace().collect();
    matches(order, names, &words).collect()
}

pub(super) fn machine(
    store: &Store,
    thread: &Thread,
    agent: Option<&str>,
    cx: &App,
) -> Option<impl IntoElement + use<>> {
    if !store.has(Feature::Machines) {
        return None;
    }
    let id = thread.id;
    let p = cx.palette();
    let (host, tip, ink, bg) = if let Some(names) = store.running_checks(id) {
        let tip = format!("Checks running on {names}");
        (names, tip, p.on_primary, p.primary)
    } else if let Some(route) = &thread.config.teleport {
        let tip = format!("Teleport tools on {}", route.machine);
        (route.machine.clone(), tip, p.point, p.selected)
    } else {
        let host = agent?;
        (
            host.to_owned(),
            format!("Agent on {host}"),
            p.point,
            p.selected,
        )
    };
    Some(
        div()
            .id(("thread-host", id.0 as u64))
            .flex_none()
            .max_w(px(100.))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(5.))
            .rounded(px(4.))
            .text_color(ink)
            .bg(bg)
            .medium()
            .child(icon("icons/network.svg", 12., ink))
            .child(div().cut().child(host.clone()))
            .debug_selector(move || format!("thread host {} {host}", id.0))
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
    )
}

pub(super) struct Threads {
    store: Entity<Store>,
    focus: FocusHandle,
    names: HashMap<ThreadId, Names>,
    /// All of them: open first, then snoozed, and those that the person closed last.
    pub order: Vec<ThreadId>,
    /// How many are open (neither snoozed nor closed).
    pub open: usize,
    /// How many are snoozed (and not closed).
    pub snoozed: usize,
    /// Without a filter the snoozed ones show only if the person expands Snoozed.
    pub show_snoozed: bool,
    /// With a filter the closed ones stay out until the person checks Show closed.
    pub filter_closed: bool,
    /// Closed threads matching the current filter when open threads have no match.
    pub hidden_matches: usize,
    pub layout: Arc<Layout>,
    stacks: HashMap<ProjectId, Stack>,
    /// The open ones as the list has them while no projects stand in it.
    flat: Vec<ThreadId>,
    families: Families,
    projects: Vec<ProjectId>,
    pub tabs: Vec<ThreadId>,
    pub tab_edges: Vec<Pixels>,
    project: Option<ProjectId>,
    filtering: bool,
    pub rows: Vec<Row>,
    selected: Option<ThreadId>,
    selected_tier: Option<u8>,
    cycled: bool,
    pub cursor: Option<Row>,
    pub held: Option<Held>,
    pub scroll: UniformListScrollHandle,
    pub clock: Clock,
}

impl EventEmitter<Row> for Threads {}

impl Threads {
    pub fn new(store: Entity<Store>, focus: FocusHandle) -> Self {
        Self {
            store,
            focus,
            names: HashMap::new(),
            order: vec![],
            open: 0,
            snoozed: 0,
            show_snoozed: false,
            filter_closed: false,
            hidden_matches: 0,
            layout: Arc::default(),
            stacks: HashMap::new(),
            flat: vec![],
            families: Families::default(),
            projects: vec![],
            tabs: vec![],
            tab_edges: vec![],
            project: None,
            filtering: false,
            rows: vec![],
            cursor: None,
            held: None,
            selected: None,
            selected_tier: None,
            cycled: false,
            scroll: UniformListScrollHandle::new(),
            clock: Clock::default(),
        }
    }

    pub fn sync(&mut self, query: &str, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        self.names.retain(|id, _| store.thread(*id).is_some());
        for t in store.threads() {
            let project = store.project(t.project).map_or("", |p| p.name.as_str());
            let account = store.account(t.config.account);
            let names = self.names.entry(t.id).or_default();
            names.logo = account.and_then(logo);
            let account = account.map_or(String::new(), |a| store.label(a));
            names.update(&t.title, project, &account);
            names.tint = store.tint(t.project);
        }
        self.order = ordered(store.threads());
        self.open = store.threads().filter(|t| t.is_open()).count();
        self.snoozed = store
            .threads()
            .filter(|t| t.closed.is_none() && t.snoozed.is_some())
            .count();
        if self.snoozed == 0 {
            self.show_snoozed = false;
        }
        if self.closed_count() == 0 {
            self.filter_closed = false;
        }
        if self
            .layout
            .folded
            .iter()
            .chain(self.layout.last.keys())
            .chain(self.layout.threads.keys())
            .chain(&self.layout.projects)
            .any(|&id| store.project(id).is_none())
        {
            let layout = Arc::make_mut(&mut self.layout);
            layout.folded.retain(|&id| store.project(id).is_some());
            layout.last.retain(|&id, _| store.project(id).is_some());
            layout.threads.retain(|&id, _| store.project(id).is_some());
            layout.projects.retain(|&id| store.project(id).is_some());
        }
        let gone = |id: &ThreadId| store.thread(*id).is_none();
        if self.layout.unfolded_families.iter().any(gone) {
            let layout = Arc::make_mut(&mut self.layout);
            layout.unfolded_families.retain(|id| !gone(id));
        }
        if let Some(id) = self.selected {
            let now_tier = store.thread(id).and_then(priority_tier);
            if now_tier != self.selected_tier {
                if self
                    .selected_tier
                    .is_some_and(|old| now_tier.is_none_or(|new| new > old))
                {
                    self.cycled = false;
                }
                self.selected_tier = now_tier;
            }
            if self.project.is_none() {
                self.project = store.thread(id).map(|t| t.project);
                self.remember(store);
            }
        }
        self.arrange(store);
        let at = self.index(self.cursor).unwrap_or(0);
        self.rebuild(query);
        if self.index(self.cursor).is_none() {
            let last = self.rows.len().saturating_sub(1);
            self.cursor = self.rows.get(at.min(last)).copied();
        }
        cx.notify();
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        self.rebuild(query);
        self.move_cursor(Move::First, cx);
    }

    fn compact(&self) -> bool {
        self.layout.grouped || self.layout.tabs
    }

    fn height(&self) -> f32 {
        if self.compact() { COMPACT } else { ROW }
    }

    pub fn closed_count(&self) -> usize {
        self.order.len() - self.open - self.snoozed
    }

    pub fn active_count(&self) -> usize {
        self.open + self.snoozed
    }

    fn rebuild(&mut self, query: &str) {
        self.filtering = !query.is_empty();
        self.hidden_matches = 0;
        self.rows.clear();
        let active = self.active_count();
        if self.filtering {
            let query = rank::fold(query);
            let words: Vec<_> = query.split_whitespace().collect();
            let pool = if self.filter_closed {
                &self.order[..]
            } else {
                &self.order[..active]
            };
            self.rows
                .extend(matches(pool, &self.names, &words).map(Row::Thread));
            if self.rows.is_empty() && !self.filter_closed && active < self.order.len() {
                self.hidden_matches = matches(&self.order[active..], &self.names, &words).count();
            }
            return;
        }
        if self.compact() {
            for &id in &self.projects {
                self.rows.push(Row::Project(id));
                if self.layout.grouped && !self.layout.folded.contains(&id) {
                    let threads = self.families.shown(&self.stacks[&id].threads);
                    self.rows.extend(threads.map(Row::Thread));
                }
            }
        } else {
            self.rows
                .extend(self.families.shown(&self.flat).map(Row::Thread));
        }
        if self.show_snoozed {
            self.rows.extend(
                self.order[self.open..active]
                    .iter()
                    .copied()
                    .map(Row::Thread),
            );
        }
    }

    pub fn open(&self) -> &[ThreadId] {
        &self.order[..self.open]
    }

    /// What is open in a project, or what is snoozed there.
    pub fn in_project(&self, project: ProjectId, snoozed: bool, cx: &App) -> Vec<ThreadId> {
        let all = if snoozed {
            &self.order[self.open..self.active_count()]
        } else {
            self.open()
        };
        let store = self.store.read(cx);
        let there = |id: &ThreadId| store.thread(*id).is_some_and(|t| t.project == project);
        all.iter().copied().filter(there).collect()
    }

    pub fn set_filter_closed(&mut self, query: &str, show: bool, cx: &mut Context<Self>) {
        if self.filter_closed == show {
            return;
        }
        self.filter_closed = show;
        self.rebuild(query);
        if self.index(self.cursor).is_none() {
            self.move_cursor(Move::First, cx);
        } else {
            cx.notify();
        }
    }

    pub fn toggle_snoozed(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_snoozed = show;
        self.rebuild("");
        if show && self.snoozed > 0 {
            let first = self.rows.len() - self.snoozed;
            self.scroll.scroll_to_item(first, ScrollStrategy::Top);
        } else if self.index(self.cursor).is_none() {
            self.cursor = self.rows.first().copied();
        }
        cx.notify();
    }

    /// The closed ones that have all the words, the last one that was closed first.
    pub fn closed(&self, query: &str) -> Vec<ThreadId> {
        let query = rank::fold(query);
        let words: Vec<_> = query.split_whitespace().collect();
        matches(&self.order[self.active_count()..], &self.names, &words).collect()
    }

    pub fn names(&self, id: ThreadId) -> Option<&Names> {
        self.names.get(&id)
    }

    pub fn opening(&self, row: Row) -> Option<ThreadId> {
        match row {
            Row::Thread(id) => Some(id),
            Row::Project(id) if !self.layout.grouped => self.project_thread(id),
            _ => None,
        }
    }

    pub fn number(&self, n: usize) -> Option<ThreadId> {
        self.rows.iter().filter_map(|&row| self.opening(row)).nth(n)
    }

    pub fn tabs_ticking(&self) -> bool {
        self.layout.tabs
            && self
                .project
                .and_then(|id| self.stacks.get(&id))
                .is_some_and(|stack| stack.ticking(now()))
    }

    /// Where to go when this leaves the list: one thread, or a project with all that is open in it.
    pub fn beside(&self, row: Row, cx: &App) -> Option<ThreadId> {
        let store = self.store.read(cx);
        let project = match row {
            Row::Thread(id) => store.thread(id)?.project,
            Row::Project(id) => id,
        };
        let leaves = |t: &Thread| match row {
            Row::Thread(id) => t.id == id,
            Row::Project(id) => t.project == id,
        };
        let other = |&one: &ThreadId| {
            let one = store.thread(one);
            one.is_some_and(|t| t.is_open() && !leaves(t))
        };
        if let Row::Thread(id) = row
            && (!self.filtering || self.layout.tabs)
            && let Some(stack) = self.stacks.get(&project)
        {
            let ids = if self.layout.tabs && self.project == Some(project) {
                self.tabs.clone()
            } else {
                self.families.shown(&stack.threads).collect()
            };
            if let Some(i) = ids.iter().position(|&one| one == id) {
                let (before, after) = ids.split_at(i);
                if let Some(next) = after.iter().chain(before.iter().rev()).copied().find(other) {
                    return Some(next);
                }
            }
        }
        let at = self
            .index(Some(row))
            .or_else(|| self.index(self.above(row.thread()?)))
            .or_else(|| self.index(Some(Row::Project(project))))
            .unwrap_or(0);
        let (before, after) = self.rows.split_at(at);
        let next = after
            .iter()
            .chain(before.iter().rev())
            .filter_map(|&row| self.opening(row))
            .find(other);
        next.or_else(|| {
            let i = self.projects.iter().position(|&p| p == project)?;
            let (above, below) = self.projects.split_at(i);
            below
                .iter()
                .chain(above.iter().rev())
                .filter_map(|&p| self.project_thread(p))
                .find(other)
        })
        .or_else(|| self.open().iter().copied().find(other))
    }

    /// The thread to go back to in a project: `previous`, or else the one that was open there last.
    pub fn back_to(
        &self,
        project: ProjectId,
        previous: Option<ThreadId>,
        cx: &App,
    ) -> Option<ThreadId> {
        let store = self.store.read(cx);
        let open = |id: ThreadId| store.thread(id).is_some_and(Thread::is_open);
        if let Some(id) = previous.filter(|&id| open(id)) {
            return Some(id);
        }
        if let Some(&id) = self.layout.last.get(&project)
            && open(id)
        {
            return Some(id);
        }
        self.open()
            .iter()
            .copied()
            .find(|&id| store.thread(id).is_some_and(|t| t.project == project))
            .or_else(|| self.open().first().copied())
    }

    pub(super) fn thread_menu(&self, id: ThreadId, cx: &App) -> Option<NativeMenu> {
        let thread = self.store.read(cx).thread(id)?;
        let other = (self.selected != Some(id)).then_some(id);
        let menu = NativeMenu::new().menu("Rename thread", Box::new(RenameThread(other)));
        let menu = if thread.closed.is_some() {
            menu.menu("Reopen thread", Box::new(ReopenThread(id)))
        } else {
            let menu = if thread.snoozed.is_some() {
                let menu = menu.menu("Unsnooze thread", Box::new(UnsnoozeThread(id)));
                let project = thread.project;
                if self.in_project(project, true, cx).len() > 1 {
                    menu.menu("Unsnooze project", Box::new(UnsnoozeProject(project)))
                } else {
                    menu
                }
            } else {
                // Then the menu names the key.
                menu.menu("Snooze thread", Box::new(SnoozeThread(other)))
            };
            menu.menu("Close thread", Box::new(CloseThread(other)))
        };
        if thread.worktree.as_ref().is_some_and(|w| !w.removed) {
            return Some(menu.separator().menu_with_disabled(
                "Remove worktree",
                self.store.read(cx).removing(id),
                Box::new(RemoveWorktree(id)),
            ));
        }
        Some(menu)
    }

    fn menu(
        &mut self,
        id: ThreadId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.thread_menu(id, cx) else {
            return;
        };
        self.cursor = Some(Row::Thread(id));
        cx.notify();
        open_menu(menu, &self.focus, at, window, cx);
    }

    pub fn select(&mut self, what: Option<Showing>, reveal: bool, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let project = match what {
            Some(Showing::Thread(id)) => store.thread(id).map(|t| t.project),
            Some(Showing::New(project)) => Some(project),
            None => None,
        };
        let selected = match what {
            Some(Showing::Thread(id)) => Some(id),
            _ => None,
        };
        self.project = project;
        if selected != self.selected {
            self.selected = selected;
            self.selected_tier = selected
                .and_then(|id| store.thread(id))
                .and_then(priority_tier);
            self.cycled = false;
        }
        self.remember(store);
        self.arrange_tabs(store);
        if let Some(row) = self.position(selected) {
            self.cursor = Some(self.rows[row]);
            if reveal || self.compact() {
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    fn remember(&mut self, store: &Store) {
        if let (Some(id), Some(project)) = (self.selected, self.project)
            && self.layout.last.get(&project) != Some(&id)
            && store.project(project).is_some()
        {
            Arc::make_mut(&mut self.layout).last.insert(project, id);
        }
    }

    fn index(&self, row: Option<Row>) -> Option<usize> {
        let row = row?;
        self.rows.iter().position(|&r| r == row)
    }

    /// The row of the thread that has this one among its subagents, when it has none of its own.
    fn above(&self, id: ThreadId) -> Option<Row> {
        self.families.hidden.get(&id).copied().map(Row::Thread)
    }

    /// The thread whose row stands for the one that shows.
    fn marked(&self) -> Option<ThreadId> {
        let id = self.selected?;
        let above = self.above(id).filter(|_| !self.filtering);
        above.and_then(Row::thread).or(Some(id))
    }

    fn selected_project(&self, id: ProjectId) -> bool {
        if self.project != Some(id) || self.filtering {
            return false;
        }
        if !self.layout.grouped {
            return self.layout.tabs;
        }
        let (Some(marked), Some(stack)) = (self.marked(), self.stacks.get(&id)) else {
            return false;
        };
        self.layout.folded.contains(&id) && stack.threads.contains(&marked)
    }

    fn position(&self, id: Option<ThreadId>) -> Option<usize> {
        self.index(id.map(Row::Thread))
            .or_else(|| self.index(self.above(id?)))
            .or_else(|| {
                let project = self.project.filter(|&p| self.selected_project(p))?;
                self.index(Some(Row::Project(project)))
            })
    }

    pub fn mark_cycled(&mut self) {
        self.cycled = true;
    }

    pub fn reset_cycle(&mut self) {
        self.cycled = false;
    }

    pub fn step(&self, forward: bool, cx: &App) -> Option<Step> {
        let max_tier = match self.layout.tab_switch {
            TabSwitch::Next => {
                return self.neighbour(forward).map(|thread| Step {
                    thread,
                    asks: false,
                    smart: false,
                });
            }
            TabSwitch::Attention => 1,
            TabSwitch::Ready => 2,
        };
        let store = self.store.read(cx);
        let mut candidates = Vec::new();
        for tier in 0..=max_tier {
            for &id in self.open() {
                if let Some(thread) = store.thread(id)
                    && priority_tier(thread) == Some(tier)
                {
                    candidates.push((id, tier));
                }
            }
        }
        if !candidates.iter().any(|&(id, _)| Some(id) != self.selected) {
            return self.neighbour(forward).map(|thread| Step {
                thread,
                asks: false,
                smart: false,
            });
        }
        let at = self
            .selected
            .and_then(|id| candidates.iter().position(|&(one, _)| one == id));
        let (thread, tier) = match at {
            Some(i) => {
                let current_tier = candidates[i].1;
                if forward && !self.cycled && candidates[0].1 < current_tier {
                    candidates[0]
                } else if forward {
                    candidates[(i + 1) % candidates.len()]
                } else {
                    candidates[(i + candidates.len() - 1) % candidates.len()]
                }
            }
            None => {
                if forward {
                    candidates[0]
                } else {
                    candidates[candidates.len() - 1]
                }
            }
        };
        Some(Step {
            thread,
            asks: tier == 0,
            smart: true,
        })
    }

    pub fn neighbour(&self, forward: bool) -> Option<ThreadId> {
        if self.layout.tabs {
            let n = self.tabs.len();
            if n == 0 {
                return None;
            }
            let at = self
                .selected
                .and_then(|id| self.tabs.iter().position(|&one| one == id));
            let next = if forward {
                at.map_or(0, |i| (i + 1) % n)
            } else {
                (at.unwrap_or(n) + n - 1) % n
            };
            return Some(self.tabs[next]);
        }
        let at = self.position(self.selected);
        if forward {
            let (before, after) = self.rows.split_at(at.map_or(0, |i| i + 1));
            after.iter().chain(before).find_map(|row| row.thread())
        } else {
            let (before, after) = self.rows.split_at(at.unwrap_or(self.rows.len()));
            after
                .iter()
                .chain(before)
                .rev()
                .find_map(|row| row.thread())
        }
    }

    pub fn move_cursor(&mut self, direction: Move, cx: &mut Context<Self>) {
        let at = self.index(self.cursor).unwrap_or(0);
        let next = direction.go(at, self.rows.len(), self.height(), &self.scroll);
        self.cursor = self.rows.get(next).copied();
        cx.notify();
    }

    fn thread_row(&self, id: ThreadId, now: Millis, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let store = self.store.read(cx);
        let thread = store.thread(id)?;
        let names = self.names.get(&id)?;
        let label = label(thread, now);
        let quiet = label.state.is_none() && self.marked() != Some(id);
        let title = div()
            .debug_selector(|| format!("thread title {}", id.0))
            .cut()
            .t13()
            .text_color(if quiet { p.text_2 } else { p.text })
            .when(unread(thread), |d| d.bold())
            .child(names.title.clone());
        let project = div()
            .cut()
            .medium()
            .text_color(p.project(names.tint).0)
            .child(names.project.clone());
        let status = label.state.map(|(word, sign)| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .medium()
                .text_color(sign.color(p))
                .child(mark(sign, cx))
                .child(word)
        });
        let time = div()
            .flex_none()
            .min_w(px(AGE))
            .text_right()
            .figures()
            .text_color(p.text_3)
            .child(label.time);
        let top = div().flex().h(px(20.)).items_center().gap(px(8.)).t12();
        let apart = Apart::of(thread).is_some();
        let sign = |path: &'static str, what: &'static str, color| {
            div()
                .debug_selector(move || format!("{what} of {}", id.0))
                .child(icon(path, 12., color))
        };
        let closed = thread.closed.is_some();
        let snoozed = !closed && thread.snoozed.is_some();
        let tucked = closed || snoozed;
        let agent_ink = |path| {
            if tucked {
                p.text_3
            } else {
                p.agent(path).unwrap_or(p.text_3)
            }
        };
        let bottom = div()
            .t12()
            .text_color(p.text_3)
            .flex()
            .items_center()
            .gap(px(4.))
            .children(names.logo.map(|path| sign(path, "agent", agent_ink(path))))
            .children(snoozed.then(|| sign("bc/snooze.svg", "snoozed", p.text_3)))
            .children(closed.then(|| sign("bc/trash.svg", "closed", p.text_3)))
            .children(apart.then(|| sign("bc/worktree.svg", "worktree", p.text_3)))
            .children(self.family_button(id, cx));
        let account = div().cut().child(names.account.clone());
        let machine = machine(store, thread, store.remote_label(), cx);
        let body = div().flex().flex_col().gap(px(2.));
        if self.compact() {
            let top = top.child(title.flex_1()).child(time);
            let bottom = bottom
                .when(self.filtering || tucked, |d| {
                    d.child(
                        project
                            .max_w(px(100.))
                            .debug_selector(|| format!("project of {}", id.0)),
                    )
                })
                .child(account.flex_1())
                .children(machine)
                .children(status);
            Some(body.child(top).child(bottom))
        } else {
            let top = top
                .child(avatar(&names.project, names.tint, 20., cx))
                .child(project.flex_1())
                .children(status)
                .child(time);
            Some(
                body.child(top)
                    .child(title)
                    .child(bottom.child(account.flex_1()).children(machine)),
            )
        }
    }

    fn row(&self, row: Row, focused: bool, now: Millis, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let (kind, id, selected) = match row {
            Row::Thread(id) => ("thread", id.0, self.marked() == Some(id)),
            Row::Project(id) => ("project", id.0, self.selected_project(id)),
        };
        let height = self.height();
        let nested = row
            .thread()
            .and_then(|id| self.families.nested.get(&id))
            .copied()
            .filter(|_| !self.filtering);
        let tucked = row.thread().is_some_and(|id| {
            let thread = self.store.read(cx).thread(id);
            thread.is_some_and(|thread| !thread.is_open())
        });
        let card = div()
            .id((kind, id as u64))
            .group("thread row")
            .relative()
            .w_full()
            .h(px(height - 4.))
            .px(px(if self.compact() { INSET } else { 12. }))
            .py(px(4.))
            .rounded(px(CONTROL))
            .when(selected, |d| {
                d.bg(p.selected)
                    .debug_selector(|| format!("selected {kind} {id}"))
            })
            .when(!selected, |d| d.hover(|s| s.bg(p.panel)))
            .when(focused && self.cursor == Some(row), |d| {
                d.debug_selector(|| "row ring".into())
                    .shadow(vec![ring(p.focus, 2., true)])
            })
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(row)))
            .when(
                self.compact() && !self.filtering && !tucked && nested.is_none(),
                |d| d.on_drag(row, hold(cx.entity())),
            )
            .when(self.holds(row), |d| {
                // A hand that shakes did click.
                d.opacity(0.4)
                    .on_drop(cx.listener(move |_, _: &Row, _, cx| cx.emit(row)))
            });
        let mut left = INSET;
        let mut guides = vec![];
        let card = match row {
            Row::Project(id) => self
                .project_card(card, id, cx)
                .child(self.project_row(id, now, cx)?),
            Row::Thread(id) => {
                let thread = self.store.read(cx).thread(id);
                let is_open = thread.is_some_and(Thread::is_open);
                let is_closed = thread.is_some_and(|t| t.closed.is_some());
                let is_snoozed = !is_closed && thread.is_some_and(|t| t.snoozed.is_some());
                if self.layout.grouped
                    && !self.filtering
                    && let Some(thread) = thread
                    && is_open
                {
                    let end = self.stacks.get(&thread.project)?.last;
                    if nested.is_none() {
                        let last = end == Some(id);
                        guides.push(
                            projects::guide(projects::BRANCH, COMPACT, last, cx)
                                .debug_selector(|| format!("branch {} {last}", id.0)),
                        );
                    } else if end != thread.opened_by {
                        guides.push(
                            projects::rail(projects::BRANCH, cx)
                                .debug_selector(|| format!("rail {}", id.0)),
                        );
                    }
                    left += projects::INDENT;
                }
                if let Some(last) = nested {
                    // Below the sign that the row above begins with.
                    let x = if self.compact() {
                        left + INSET + 6.
                    } else {
                        left + 22.
                    };
                    guides.push(
                        projects::guide(x, height, last, cx)
                            .debug_selector(|| format!("nested {} {last}", id.0)),
                    );
                    left = x + INSET;
                }
                let surface = if selected { p.selected } else { p.panel };
                let (hover_bg, press_bg) = (p.fill, p.fill_hover);
                let compact = self.compact();
                card.child(self.thread_row(id, now, cx)?)
                    .when(!is_closed, |d| {
                        let btn = div()
                            .id(("snooze-row", id.0 as u64))
                            .debug_selector(move || {
                                if is_snoozed {
                                    format!("unsnooze row {}", id.0)
                                } else {
                                    format!("snooze row {}", id.0)
                                }
                            })
                            .absolute()
                            .when(compact, |d| d.right(px(6.)).top(px(4.)).size(px(20.)))
                            .when(!compact, |d| d.right(px(8.)).bottom(px(4.)).size(px(22.)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .bg(surface)
                            .hover(move |s| s.bg(hover_bg))
                            .active(move |s| s.bg(press_bg))
                            .invisible()
                            .group_hover("thread row", |s| s.visible())
                            .child(icon(
                                "bc/snooze.svg",
                                13.,
                                if is_snoozed { p.text } else { p.text_2 },
                            ))
                            .tooltip(unless_covered(move |w, cx| {
                                let text = if is_snoozed {
                                    "Unsnooze thread".into()
                                } else {
                                    format!("Snooze thread, {}", key_of(Command::SnoozeThread, cx))
                                };
                                Tooltip::new(text).build(w, cx)
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                if is_snoozed {
                                    window.dispatch_action(Box::new(UnsnoozeThread(id)), cx);
                                } else {
                                    window.dispatch_action(Box::new(SnoozeThread(Some(id))), cx);
                                }
                            });
                        d.child(btn)
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.menu(id, event.position, window, cx)
                        }),
                    )
                    .tooltip(row_tooltip(self.store.clone(), id))
            }
        };
        Some(
            div()
                .debug_selector(move || match row {
                    Row::Thread(_) => format!("row {id}"),
                    Row::Project(_) => format!("project {id}"),
                })
                .relative()
                .w_full()
                .h(px(height))
                .pl(px(left))
                .pr(px(GUTTER))
                .children(guides)
                .child(card),
        )
    }
}

impl Render for Threads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.contains_focused(window, cx);
        let now = now();
        self.go_along(window);
        let aim = self.aim(window, cx);
        let rows = uniform_list(
            "thread-list",
            self.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                // uniform_list also asks for row zero alone to measure the row height.
                if range.len() > 1 || this.rows.len() == 1 || range.start != 0 {
                    let store = this.store.read(cx);
                    let ticking = range.clone().any(|i| {
                        let id = match this.rows[i] {
                            Row::Thread(id) => Some(id),
                            Row::Project(id) => {
                                let stack = &this.stacks[&id];
                                if stack.ticking(now) {
                                    return true;
                                }
                                stack.first
                            }
                        };
                        id.and_then(|id| store.thread(id)).is_some_and(|thread| {
                            match thread.state {
                                State::Limited { until } => until.is_some_and(|at| at > now),
                                _ => true,
                            }
                        })
                    });
                    this.clock
                        .set(ticking.then_some(Duration::from_secs(60)), cx);
                }
                range
                    .filter_map(|i| this.row(*this.rows.get(i)?, focused, now, cx))
                    .collect()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(rows)
            .children(aim.as_ref().map(|(row, order)| {
                let indent = match order {
                    Order::Threads(..) => projects::INDENT,
                    Order::Projects(_) => 0.,
                };
                let list = self.scroll.0.borrow().base_handle.clone();
                let top = px(COMPACT * *row as f32 - 3.) + list.offset().y;
                let end = (list.bounds().size.height - px(2.)).max(px(0.));
                div()
                    .debug_selector(|| "drop line".into())
                    .absolute()
                    // At the edge when that place is out of view.
                    .top(top.clamp(px(0.), end))
                    .left(px(INSET + indent))
                    .right(px(GUTTER))
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(cx.palette().focus)
            }))
            .on_drop(cx.listener(move |list, _: &Row, _, cx| {
                if let Some((_, order)) = &aim {
                    list.put(order.clone(), cx);
                }
            }))
            .child(
                div()
                    .debug_selector(|| "threads bar".into())
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }
}

#[cfg(test)]
mod tests;

pub(super) fn row_tooltip(
    store: Entity<Store>,
    id: ThreadId,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    unless_covered(thread_tooltip(store, id, |_, _, _| None))
}

/// With what has no room on a card of a closed thread.
pub(super) fn card_tooltip(
    store: Entity<Store>,
    id: ThreadId,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    unless_menu(thread_tooltip(store, id, |thread, store, cx| {
        let p = cx.palette();
        let now = now();
        let fact = |name: &'static str, text: String| {
            div()
                .flex()
                .gap(px(8.))
                .t12()
                .child(
                    div()
                        .flex_none()
                        .w(px(64.))
                        .text_color(p.text_3)
                        .child(name),
                )
                .child(div().flex_1().min_w_0().text_color(p.text_2).child(text))
        };
        let project = store.project(thread.project).map(|p| p.name.clone());
        let account = store.account(thread.config.account).map(|a| store.label(a));
        let branch = Apart::of(thread).and_then(|apart| apart.branch);
        let by = thread.opened_by.and_then(|id| store.thread(id));
        let facts = [
            project.map(|name| fact("Project", name)),
            account.map(|name| fact("Account", name)),
            branch.map(|name| fact("Branch", name.to_owned())),
            by.map(|by| fact("Opened by", by.title.clone())),
            thread.closed.map(|at| fact("Closed", clock(at, now))),
        ];
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(facts.into_iter().flatten()),
        )
    }))
}

fn thread_tooltip(
    store: Entity<Store>,
    id: ThreadId,
    facts: fn(&Thread, &Store, &App) -> Option<Div>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |window, cx| {
        let store = store.clone();
        Tooltip::element(move |_, cx| {
            let p = cx.palette();
            let store = store.read(cx);
            let Some(thread) = store.thread(id) else {
                return div();
            };
            let show_highlights = store.has(Feature::Highlights) && !thread.highlights.is_empty();
            let now = now();
            let title = div()
                .t13()
                .medium()
                .text_color(p.text)
                .child(thread.title.clone());
            let facts = facts(thread, store, cx);
            if !show_highlights {
                return div()
                    .debug_selector(|| format!("thread tip {}", id.0))
                    .max_w(px(340.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(title)
                    .children(facts);
            }
            let items = thread.highlights.iter().enumerate().map(|(i, h)| {
                let latest = i == 0;
                let dot = div()
                    .flex_none()
                    .mt(px(5.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(if latest { p.link } else { p.text_3 });
                let text = div()
                    .flex_1()
                    .min_w_0()
                    .t12()
                    .text_color(if latest { p.text } else { p.text_2 })
                    .child(h.text.clone());
                let when = div()
                    .flex_none()
                    .t12()
                    .figures()
                    .text_color(p.text_3)
                    .child(age(now.saturating_sub(h.at)));
                div()
                    .debug_selector(move || format!("highlight {} {i}", id.0))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(dot)
                    .child(text)
                    .child(when)
            });
            div()
                .debug_selector(|| format!("thread tip {}", id.0))
                .w(px(340.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(title)
                .children(facts)
                .child(div().h(px(1.)).bg(p.line))
                .child(
                    div()
                        .t12()
                        .medium()
                        .text_color(p.text_3)
                        .child("Highlights (newest first)"),
                )
                .children(items)
                .when(thread.highlights_more > 0, |d| {
                    d.child(
                        div()
                            .t12()
                            .text_color(p.text_3)
                            .child(format!("+{} earlier", thread.highlights_more)),
                    )
                })
        })
        .build(window, cx)
    }
}
