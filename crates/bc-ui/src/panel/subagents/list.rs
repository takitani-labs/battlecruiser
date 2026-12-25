use super::tree::{Line, lines};
use crate::format::now;
use crate::rank;
use crate::store::{Conversation, ConversationEvent};
use crate::subagent::{calls, doing, state};
use crate::theme::{CONTROL, GUTTER, Themed as _};
use crate::widgets::{Clock, Move, Type as _, ring};
use bc_proto::{ItemId, Millis, Status, Subagent, Subagents};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollStrategy, StatefulInteractiveElement as _, Styled as _,
    Subscription, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

const ROW: f32 = 56.;
/// How far each level stands in, and how many do. Deeper ones have no room left for their words.
const STEP: f32 = 16.;
const DEEPEST: usize = 8;

/// The rows. They draw apart from the field above them.
pub struct List {
    thread: Entity<Conversation>,
    /// The keyboard is somewhere in the tab.
    focus: FocusHandle,
    /// The field above the rows, which gets the keyboard first.
    field: FocusHandle,
    listening: Option<Subscription>,
    all: Vec<Subagent>,
    /// What the filter compares, for those that it has seen.
    names: HashMap<ItemId, String>,
    query: String,
    lines: Vec<Line>,
    cursor: Option<ItemId>,
    scroll: UniformListScrollHandle,
    drawn: Range<usize>,
    clock: Clock,
    #[cfg(test)]
    pub drawings: usize,
    #[cfg(test)]
    pub ringed: Option<ItemId>,
}

/// Open this one.
impl EventEmitter<ItemId> for List {}

impl List {
    pub fn new(thread: Entity<Conversation>, focus: FocusHandle, field: FocusHandle) -> Self {
        Self {
            thread,
            focus,
            field,
            listening: None,
            all: vec![],
            names: HashMap::new(),
            query: String::new(),
            lines: vec![],
            cursor: None,
            scroll: UniformListScrollHandle::new(),
            drawn: 0..0,
            clock: Clock::default(),
            #[cfg(test)]
            drawings: 0,
            #[cfg(test)]
            ringed: None,
        }
    }

    pub fn shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.listening = None;
        if !shown {
            return self.clock.set(None, cx);
        }
        self.listening = Some(
            cx.subscribe(&self.thread, |this, _, event, cx| match event {
                ConversationEvent::Reset => this.read(cx),
                ConversationEvent::Subagents(news) => this.changed(news, cx),
                _ => {}
            }),
        );
        self.read(cx);
        self.reveal();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let t = self.thread.read(cx).transcript();
        self.all = t.map(|t| t.subagents.clone()).unwrap_or_default();
        self.names.clear();
        self.arrange(cx);
    }

    fn changed(&mut self, news: &Subagents, cx: &mut Context<Self>) {
        let same = |new: &Subagent| {
            Subagent::find(&self.all, new.id).is_some_and(|old| {
                (old.status, &old.title, &old.sort) == (new.status, &new.title, &new.sort)
            })
        };
        if news.removed.is_empty() && news.changed.iter().all(same) {
            let mut drawn = self.lines.get(self.drawn.clone()).into_iter().flatten();
            let seen = drawn.any(|line| {
                news.changed
                    .iter()
                    .any(|new| new.id == self.all[line.at].id)
            });
            news.clone().apply(&mut self.all);
            if seen {
                cx.notify();
            }
            return;
        }
        for new in &news.changed {
            self.names.remove(&new.id);
        }
        news.clone().apply(&mut self.all);
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            self.lines = lines(&self.all, |_| true);
        } else {
            for s in &self.all {
                self.names
                    .entry(s.id)
                    .or_insert_with(|| rank::fold(&format!("{} {}", s.title, s.sort)));
            }
            let query = rank::fold(&self.query);
            let words: Vec<_> = query.split_whitespace().collect();
            self.lines = lines(&self.all, |s| {
                self.names
                    .get(&s.id)
                    .is_some_and(|name| rank::has_words(&words, name))
            });
        }
        if self.position().is_none() {
            self.cursor = self.id(0);
        }
        if self.lines.is_empty() {
            // Then it is not drawn.
            self.clock.set(None, cx);
        }
        cx.notify();
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        query.clone_into(&mut self.query);
        self.arrange(cx);
        self.go(Move::First, cx);
    }

    /// How many lines there are of how many.
    pub fn count(&self) -> (usize, usize) {
        (self.lines.len(), self.all.len())
    }

    pub fn cursor(&self) -> Option<ItemId> {
        self.cursor
    }

    fn id(&self, row: usize) -> Option<ItemId> {
        Some(self.all.get(self.lines.get(row)?.at)?.id)
    }

    fn position(&self) -> Option<usize> {
        let at = self
            .all
            .binary_search_by_key(&self.cursor?, |s| s.id)
            .ok()?;
        self.lines.iter().position(|line| line.at == at)
    }

    pub fn select(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.cursor = Some(id);
        self.reveal();
        cx.notify();
    }

    fn reveal(&self) {
        if let Some(row) = self.position() {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    pub fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        let last = self.lines.len().saturating_sub(1);
        let height = self.scroll.0.borrow().base_handle.bounds().size.height;
        let row = to.from(
            self.position().unwrap_or(0),
            last,
            (height / px(ROW)) as usize,
        );
        self.cursor = self.id(row);
        self.reveal();
        cx.notify();
    }

    fn row(
        &self,
        row: usize,
        focused: bool,
        now: Millis,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let line = self.lines.get(row)?;
        let s = self.all.get(line.at)?;
        let id = s.id;
        let depth = line.depth.min(DEEPEST);
        let card = div()
            .id(("subagent", id.0 as u64))
            .debug_selector(|| format!("subagent {}", id.0))
            .flex_1()
            .min_w_0()
            .h(px(ROW - 4.))
            .px(px(12.))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .rounded(px(CONTROL))
            .hover(|s| s.bg(p.panel))
            .when(focused && self.cursor == Some(id), |d| {
                d.shadow(vec![ring(p.focus, 2., true)])
            })
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().cut().t13().medium().child(s.title.clone()))
                    .children(state(s, now, cx)),
            )
            .child(
                div()
                    .h(px(16.))
                    .flex()
                    .t12()
                    .children(doing(s, cx))
                    .children(calls(s, cx)),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(id)));
        // A line for each one around it, down to its last row.
        let around = (0..depth).map(|_| {
            div()
                .w(px(STEP))
                .h_full()
                .flex_none()
                .flex()
                .justify_end()
                .child(div().w(px(1.)).h_full().bg(p.line))
        });
        Some(
            div()
                .w_full()
                .h(px(ROW))
                .pl(px(8.))
                .pr(px(GUTTER))
                .flex()
                .children(around)
                .child(card),
        )
    }
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // What contains the focus is known from the frame before, which may not have had the field.
        let focused = self.field.is_focused(window) || self.focus.contains_focused(window, cx);
        #[cfg(test)]
        {
            self.drawings += 1;
            self.ringed = self.cursor.filter(|_| focused);
        }
        let now = now();
        let rows = uniform_list(
            "subagents",
            self.lines.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                // It also asks for the first row alone, to measure it.
                if range.len() > 1 || this.lines.len() == 1 || range.start != 0 {
                    this.drawn = range.clone();
                    let mut drawn = this.lines.get(range.clone()).into_iter().flatten();
                    let runs = drawn.any(|line| this.all[line.at].status == Status::Running);
                    this.clock.set(runs.then_some(Duration::from_secs(1)), cx);
                }
                range
                    .filter_map(|row| this.row(row, focused, now, cx))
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
impl List {
    pub fn rows(&self) -> Vec<(i64, usize)> {
        let rows = self.lines.iter();
        rows.map(|line| (self.all[line.at].id.0, line.depth))
            .collect()
    }

    pub fn counts(&self) -> bool {
        self.clock.runs()
    }
}
