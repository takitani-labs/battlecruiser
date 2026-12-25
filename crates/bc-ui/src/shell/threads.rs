use crate::format::{age, clock, now};
use crate::marks::{Mark, mark};
use crate::rank;
use crate::store::Store;
use crate::theme::{AGE, CONTROL, GUTTER, Themed as _};
use crate::widgets::{Clock, Type as _, avatar, ring};
use bc_proto::{Millis, State, Thread, ThreadId};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollStrategy, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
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

pub(super) enum Move {
    First,
    Last,
    Up,
    Down,
    PageUp,
    PageDown,
}

impl Move {
    /// The row to go to.
    pub fn row(self, at: usize, page: usize, last: usize) -> usize {
        match self {
            Self::First => 0,
            Self::Last => last,
            Self::Up => at.saturating_sub(1),
            Self::Down => (at + 1).min(last),
            Self::PageUp => at.saturating_sub(page),
            Self::PageDown => at.saturating_add(page).min(last),
        }
    }
}

pub(super) struct Threads {
    store: Entity<Store>,
    focus: FocusHandle,
    names: HashMap<ThreadId, Names>,
    pub order: Vec<ThreadId>,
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
            let account = store
                .account(t.config.account)
                .map_or(String::new(), |a| store.label(a));
            let names = self.names.entry(t.id).or_default();
            names.update(&t.title, project, &account);
            names.tint = store.tint(t.project);
        }
        self.order = ordered(store.threads());
        self.shown = matching(&self.order, &self.names, query);
        if !self.cursor.is_some_and(|id| self.shown.contains(&id)) {
            self.cursor = self.shown.first().copied();
        }
        cx.notify();
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        self.shown = matching(&self.order, &self.names, query);
        self.move_cursor(Move::First, cx);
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
        let last = self.shown.len().saturating_sub(1);
        let at = self.position(self.cursor).unwrap_or(0);
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        let page = ((height / px(ROW)) as usize).max(1);
        let next = direction.row(at, page, last);
        self.cursor = self.shown.get(next).copied();
        if self.cursor.is_some() {
            self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        }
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
                    .text_color(p.text_2)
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
                d.shadow(vec![ring(p.focus, 2., true)])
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
            .child(
                div()
                    .t12()
                    .cut()
                    .text_color(p.text_3)
                    .child(names.account.clone()),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(id)));
        Some(
            div()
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
