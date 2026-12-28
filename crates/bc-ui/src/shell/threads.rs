use crate::format::{age, clock, now};
use crate::keys::{CloseThread, RemoveWorktree, RenameThread, ReopenThread};
use crate::marks::{Mark, mark};
use crate::names::logo;
use crate::rank;
use crate::store::Store;
use crate::theme::{AGE, CONTROL, GUTTER, Themed as _};
use crate::widgets::{Clock, Move, Type as _, avatar, beside_menu, icon, open_menu, ring};
use bc_proto::{Feature, Millis, State, Thread, ThreadId};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use std::collections::HashMap;
use std::time::Duration;

const ROW: f32 = 72.;

/// What stands at the right of a row: what the thread is up to, and since when.
#[derive(Debug, PartialEq)]
struct Label {
    state: Option<(&'static str, Mark)>,
    time: String,
}

fn label(thread: &Thread, now: Millis) -> Label {
    if let Some(at) = thread.closed {
        let time = format!("Closed {}", age(now.saturating_sub(at)));
        return Label { state: None, time };
    }
    let since = if thread.state == State::Idle {
        thread.returned
    } else {
        thread.since
    };
    let age = age(now.saturating_sub(since));
    let (state, time) = match thread.state {
        State::Approval => (Some(("Approval", Mark::Approval)), age),
        State::Question => (Some(("Question", Mark::Question)), age),
        State::Working => (Some(("Working", Mark::Working)), age),
        State::Background => (Some(("Background", Mark::Background)), age),
        State::Limited { until: Some(at) } if at <= now => (None, "Limit over".into()),
        State::Limited { until } => {
            let time = until.map(|at| clock(at, now)).unwrap_or_default();
            (Some(("Limit", Mark::Limit)), time)
        }
        State::Failed => (Some(("Failed", Mark::Failed)), age),
        State::Idle if thread.unseen => (Some(("Done", Mark::Done)), age),
        State::Idle => (None, age),
    };
    Label { state, time }
}

/// Its last turn ended and nobody has looked.
fn unread(thread: &Thread) -> bool {
    let ended = matches!(
        thread.state,
        State::Failed | State::Background | State::Idle
    );
    thread.unseen && ended
}

fn ordered<'a>(threads: impl Iterator<Item = &'a Thread>) -> Vec<ThreadId> {
    let mut threads: Vec<_> = threads.collect();
    threads.sort_unstable_by_key(|thread| thread.order());
    threads.into_iter().map(|thread| thread.id).collect()
}

#[derive(Default)]
struct Names {
    title: String,
    project: String,
    account: String,
    folded: String,
    tint: usize,
    logo: Option<&'static str>,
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

fn matching(order: &[ThreadId], names: &HashMap<ThreadId, Names>, query: &str) -> Vec<ThreadId> {
    if query.is_empty() {
        return order.to_vec();
    }
    let query = rank::fold(query);
    let words: Vec<_> = query.split_whitespace().collect();
    order
        .iter()
        .copied()
        .filter(|id| {
            names
                .get(id)
                .is_some_and(|name| rank::has_words(&words, &name.folded))
        })
        .collect()
}

pub(super) struct Threads {
    store: Entity<Store>,
    focus: FocusHandle,
    names: HashMap<ThreadId, Names>,
    /// All of them. Those that the person closed come last.
    pub order: Vec<ThreadId>,
    /// How many are not closed.
    pub open: usize,
    /// Without a filter the closed ones show only if the person wants to see them.
    pub all: bool,
    pub shown: Vec<ThreadId>,
    selected: Option<ThreadId>,
    pub cursor: Option<ThreadId>,
    pub scroll: UniformListScrollHandle,
    pub clock: Clock,
}

impl EventEmitter<ThreadId> for Threads {}

impl Threads {
    pub fn new(store: Entity<Store>, focus: FocusHandle) -> Self {
        Self {
            store,
            focus,
            names: HashMap::new(),
            order: vec![],
            open: 0,
            all: false,
            shown: vec![],
            cursor: None,
            selected: None,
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
        self.open = store.threads().filter(|t| t.closed.is_none()).count();
        let at = self.position(self.cursor).unwrap_or(0);
        self.shown = self.matching(query);
        if self.position(self.cursor).is_none() {
            let last = self.shown.len().saturating_sub(1);
            self.cursor = self.shown.get(at.min(last)).copied();
        }
        cx.notify();
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        self.shown = self.matching(query);
        self.move_cursor(Move::First, cx);
    }

    fn matching(&self, query: &str) -> Vec<ThreadId> {
        let some = query.is_empty() && !self.all;
        let order = if some { self.open() } else { &self.order };
        matching(order, &self.names, query)
    }

    /// Those that are not closed.
    pub fn open(&self) -> &[ThreadId] {
        &self.order[..self.open]
    }

    /// Shows the closed ones below the others, or not any more.
    pub fn show_closed(&mut self, all: bool, cx: &mut Context<Self>) {
        self.all = all;
        self.shown = self.matching("");
        if all {
            self.scroll.scroll_to_item(self.open, ScrollStrategy::Top);
        } else if self.position(self.cursor).is_none() {
            self.cursor = self.shown.first().copied();
        }
        cx.notify();
    }

    /// Where to go from this one when it closes: the next one, or else the one before.
    pub fn beside(&self, id: ThreadId, cx: &App) -> Option<ThreadId> {
        let store = self.store.read(cx);
        let is_open = |id| store.thread(id).is_some_and(|t| t.closed.is_none());
        let other = |row: &&ThreadId| **row != id && is_open(**row);
        let at = self.position(Some(id)).unwrap_or(0);
        let (before, after) = self.shown.split_at(at);
        let beside = after.iter().find(other);
        let beside = beside.or_else(|| before.iter().rev().find(other));
        beside.or_else(|| self.open().iter().find(other)).copied()
    }

    fn menu(
        &mut self,
        id: ThreadId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.store.read(cx).thread(id) else {
            return;
        };
        let other = (self.selected != Some(id)).then_some(id);
        let menu = NativeMenu::new().menu("Rename thread", Box::new(RenameThread(other)));
        let menu = if thread.closed.is_some() {
            menu.menu("Reopen thread", Box::new(ReopenThread(id)))
        } else {
            // Then the menu names the key.
            menu.menu("Close thread", Box::new(CloseThread(other)))
        };
        let menu = if thread.worktree.as_ref().is_some_and(|w| !w.removed) {
            menu.separator().menu_with_disabled(
                "Remove worktree",
                self.store.read(cx).removing(id),
                Box::new(RemoveWorktree(id)),
            )
        } else {
            menu
        };
        self.cursor = Some(id);
        cx.notify();
        open_menu(menu, &self.focus, at, window, cx);
    }

    pub fn select(&mut self, id: Option<ThreadId>, reveal: bool, cx: &mut Context<Self>) {
        self.selected = id;
        if let Some(row) = self.position(id) {
            self.cursor = id;
            if reveal {
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    fn position(&self, id: Option<ThreadId>) -> Option<usize> {
        let id = id?;
        self.shown.iter().position(|t| *t == id)
    }

    pub fn neighbour(&self, forward: bool) -> Option<ThreadId> {
        let last = self.shown.len().checked_sub(1)?;
        let row = match (self.position(self.selected), forward) {
            (Some(i), true) if i < last => i + 1,
            (Some(i), false) if i > 0 => i - 1,
            (_, true) => 0,
            (_, false) => last,
        };
        self.shown.get(row).copied()
    }

    pub fn move_cursor(&mut self, direction: Move, cx: &mut Context<Self>) {
        let at = self.position(self.cursor).unwrap_or(0);
        let next = direction.go(at, self.shown.len(), ROW, &self.scroll);
        self.cursor = self.shown.get(next).copied();
        cx.notify();
    }

    fn row(
        &self,
        id: ThreadId,
        focused: bool,
        now: Millis,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let thread = self.store.read(cx).thread(id)?;
        let names = self.names.get(&id)?;
        let label = label(thread, now);
        let selected = self.selected == Some(id);
        let quiet = label.state.is_none() && !selected;
        let top = div()
            .flex()
            .h(px(20.))
            .items_center()
            .gap(px(8.))
            .t12()
            .child(avatar(&names.project, names.tint, 20., cx))
            .child(
                div()
                    .flex_1()
                    .cut()
                    .medium()
                    .text_color(p.project(names.tint).0)
                    .child(names.project.clone()),
            )
            .children(label.state.map(|(word, sign)| {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .medium()
                    .text_color(sign.color(p))
                    .child(mark(sign, cx))
                    .child(word)
            }))
            .child(
                div()
                    .flex_none()
                    .min_w(px(AGE))
                    .text_right()
                    .figures()
                    .text_color(p.text_3)
                    .child(label.time),
            );
        let card = div()
            .id(("thread", id.0 as u64))
            .w_full()
            .h(px(ROW - 4.))
            .px(px(12.))
            .py(px(4.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .rounded(px(CONTROL))
            .when(selected, |d| d.bg(p.selected))
            .when(!selected, |d| d.hover(|s| s.bg(p.panel)))
            .when(focused && self.cursor == Some(id), |d| {
                d.debug_selector(|| "row ring".into())
                    .shadow(vec![ring(p.focus, 2., true)])
            })
            .child(top)
            .child(
                div()
                    .cut()
                    .t13()
                    .text_color(if quiet { p.text_2 } else { p.text })
                    .when(unread(thread), |d| d.bold())
                    .child(names.title.clone()),
            )
            .child({
                let apart = thread.worktree.as_ref().is_some_and(|w| !w.removed);
                let sign = |path: &'static str, what: &'static str| {
                    div()
                        .debug_selector(move || format!("{what} of {}", id.0))
                        .child(icon(path, 12., p.text_3))
                };
                div()
                    .t12()
                    .text_color(p.text_3)
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(names.logo.map(|path| sign(path, "agent")))
                    .children(apart.then(|| sign("bc/worktree.svg", "worktree")))
                    .child(div().cut().child(names.account.clone()))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.menu(id, event.position, window, cx)
                }),
            )
            .tooltip(row_tooltip(self.store.clone(), id))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(id)));
        Some(
            div()
                .debug_selector(move || format!("row {}", id.0))
                .w_full()
                .h(px(ROW))
                .pl(px(8.))
                .pr(px(GUTTER))
                .child(card),
        )
    }
}

impl Render for Threads {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.contains_focused(window, cx);
        let now = now();
        let rows = uniform_list(
            "thread-list",
            self.shown.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                // uniform_list also asks for row zero alone to measure the row height.
                if range.len() > 1 || this.shown.len() == 1 || range.start != 0 {
                    let store = this.store.read(cx);
                    let ticking = range.clone().any(|i| {
                        this.shown
                            .get(i)
                            .and_then(|id| store.thread(*id))
                            .is_some_and(|thread| match thread.state {
                                State::Limited { until } => until.is_some_and(|at| at > now),
                                _ => true,
                            })
                    });
                    this.clock
                        .set(ticking.then_some(Duration::from_secs(60)), cx);
                }
                range
                    .filter_map(|i| this.row(*this.shown.get(i)?, focused, now, cx))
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
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }
}

#[cfg(test)]
mod tests;

fn row_tooltip(
    store: Entity<Store>,
    id: ThreadId,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    beside_menu(move |window, cx| {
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
            if !show_highlights {
                return div()
                    .debug_selector(|| format!("thread tip {}", id.0))
                    .max_w(px(340.))
                    .child(title);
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
    })
}
