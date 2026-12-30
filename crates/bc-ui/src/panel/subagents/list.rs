use super::Of;
use super::tree::{Line, lines};
use crate::format::now;
use crate::output::Output;
use crate::rank;
use crate::store::{Conversation, ConversationEvent, Store, StoreEvent};
use crate::subagent::{badge_icon, calls, doing, is_bare, merged, state_of, typed};
use crate::theme::{CONTROL, GUTTER, Themed as _};
use crate::widgets::{Clock, Move, Type as _, ring};
use bc_proto::{Follow, ItemId, Millis, Status, Subagent, Subagents};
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
    store: Entity<Store>,
    of: Of,
    /// The keyboard is somewhere in the tab.
    focus: FocusHandle,
    /// The field above the rows, which gets the keyboard first.
    field: FocusHandle,
    listening: Option<Subscription>,
    threads: Option<Subscription>,
    /// All of the thread, also what is in the other list.
    all: Vec<Subagent>,
    /// What the filter compares, for those that it has seen.
    names: HashMap<ItemId, String>,
    query: String,
    lines: Vec<Line>,
    /// Where somebody moved the mark to. Before that it is on the first row, whichever that is.
    cursor: Option<ItemId>,
    scroll: UniformListScrollHandle,
    drawn: Range<usize>,
    printing: HashMap<ItemId, Printing>,
    clock: Clock,
    #[cfg(test)]
    pub drawings: usize,
    #[cfg(test)]
    pub ringed: Option<ItemId>,
}

/// The last line that some work in sight has printed.
struct Printing {
    output: Entity<Output>,
    drawn: bool,
    _news: Subscription,
}

/// Open this one.
impl EventEmitter<ItemId> for List {}

impl List {
    pub fn new(
        of: Of,
        thread: Entity<Conversation>,
        store: Entity<Store>,
        focus: FocusHandle,
        field: FocusHandle,
    ) -> Self {
        Self {
            thread,
            store,
            of,
            focus,
            field,
            listening: None,
            threads: None,
            all: vec![],
            names: HashMap::new(),
            query: String::new(),
            lines: vec![],
            cursor: None,
            scroll: UniformListScrollHandle::new(),
            drawn: 0..0,
            printing: HashMap::new(),
            clock: Clock::default(),
            #[cfg(test)]
            drawings: 0,
            #[cfg(test)]
            ringed: None,
        }
    }

    pub fn shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.listening = None;
        self.threads = None;
        if !shown {
            self.printing.clear();
            return self.clock.set(None, cx);
        }
        self.listening = Some(
            cx.subscribe(&self.thread, |this, _, event, cx| match event {
                ConversationEvent::Reset => this.read(cx),
                ConversationEvent::Subagents(news) => this.changed(news, cx),
                _ => {}
            }),
        );
        if matches!(self.of, Of::Agents) {
            self.threads = Some(cx.subscribe(&self.store, |this, _, event, cx| {
                if matches!(event, StoreEvent::Threads) {
                    this.sync_delegated(cx);
                }
            }));
        }
        self.read(cx);
        self.reveal();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx);
        let list = thread.transcript().map_or(&[][..], |t| &t.subagents);
        let all = match self.of {
            Of::Agents => merged(thread.thread(), list, self.store.read(cx)).into_owned(),
            Of::Work => list.to_vec(),
        };
        self.change(cx, |this| {
            this.all = all;
            this.names.clear();
        });
    }

    fn sync_delegated(&mut self, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx);
        let list = thread.transcript().map_or(&[][..], |t| &t.subagents);
        let next = merged(thread.thread(), list, self.store.read(cx));
        if *next != self.all {
            let next = next.into_owned();
            self.change(cx, |this| {
                this.all = next;
                this.names.clear();
            });
        } else if self.all.iter().any(|s| s.opened.is_some()) {
            cx.notify();
        }
    }

    /// The mark stays in sight when its row moves.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self)) {
        let seen = self.drawn.contains(&self.at());
        change(self);
        self.arrange(cx);
        if seen {
            self.reveal();
        }
    }

    fn changed(&mut self, news: &Subagents, cx: &mut Context<Self>) {
        let remerge = matches!(self.of, Of::Agents)
            && (news.changed.iter().any(|new| {
                new.opened.is_some_and(|child| {
                    self.all
                        .iter()
                        .any(|old| old.opened == Some(child) && old.id != new.id)
                })
            }) || news
                .removed
                .iter()
                .any(|id| Subagent::find(&self.all, *id).is_some_and(|old| old.opened.is_some())));
        if remerge {
            return self.read(cx);
        }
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
        self.change(cx, |this| {
            for new in &news.changed {
                this.names.remove(&new.id);
            }
            news.clone().apply(&mut this.all);
        });
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            self.lines = lines(&self.all, |s| self.of.has(s), |_| true);
        } else {
            for s in self.all.iter().filter(|s| self.of.has(s)) {
                self.names.entry(s.id).or_insert_with(|| {
                    let command = s.work.as_ref().map_or("", |work| &work.command);
                    rank::fold(&format!("{} {} {command}", s.title, s.sort))
                });
            }
            let query = rank::fold(&self.query);
            let words: Vec<_> = query.split_whitespace().collect();
            let matches = |s: &Subagent| {
                let name = self.names.get(&s.id);
                name.is_some_and(|name| rank::has_words(&words, name))
            };
            self.lines = lines(&self.all, |s| self.of.has(s), matches);
        }
        if self.lines.is_empty() {
            // Then it is not drawn.
            self.clock.set(None, cx);
            self.printing.clear();
        }
        cx.notify();
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        query.clone_into(&mut self.query);
        self.cursor = None;
        self.arrange(cx);
        self.reveal();
    }

    /// How many lines there are of how many.
    pub fn count(&self) -> (usize, usize) {
        (self.lines.len(), self.of.all(&self.all).count())
    }

    pub fn cursor(&self) -> Option<ItemId> {
        self.id(self.at())
    }

    fn id(&self, row: usize) -> Option<ItemId> {
        Some(self.all.get(self.lines.get(row)?.at)?.id)
    }

    /// The row of the mark.
    fn at(&self) -> usize {
        let find = |id| self.all.binary_search_by_key(&id, |s| s.id).ok();
        let at = self.cursor.and_then(find);
        at.and_then(|at| self.lines.iter().position(|line| line.at == at))
            .unwrap_or(0)
    }

    pub fn select(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.cursor = Some(id);
        self.reveal();
        cx.notify();
    }

    fn reveal(&self) {
        let row = self.at();
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    pub fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        let row = to.go(self.at(), self.lines.len(), ROW, &self.scroll);
        self.cursor = self.id(row);
        cx.notify();
    }

    /// Follows the last lines of the rows that are drawn, and lets go of any other.
    fn look_at_output(&mut self, cx: &mut Context<Self>) {
        let lines = self.lines.get(self.drawn.clone()).unwrap_or_default();
        let work = lines.iter().map(|line| &self.all[line.at]);
        // One that has ended says what it printed last until its entry does.
        let work = work.filter(|s| s.work.is_some() && s.line.is_empty());
        let work: HashMap<_, _> = work.map(|s| (s.id, s.status)).collect();
        self.printing.retain(|id, _| work.contains_key(id));
        for (item, status) in work {
            if let Some(printing) = self.printing.get_mut(&item) {
                printing.drawn = true;
            } else if status == Status::Running {
                let of = Follow { item, whole: false };
                let output = self.store.update(cx, |store, cx| store.output(of, cx));
                let news = cx.observe(&output, move |this, _, cx| this.printed(item, cx));
                let new = Printing {
                    output,
                    drawn: true,
                    _news: news,
                };
                self.printing.insert(item, new);
            }
        }
    }

    fn printed(&mut self, item: ItemId, cx: &mut Context<Self>) {
        let printing = self.printing.get_mut(&item);
        if printing.is_some_and(|printing| std::mem::take(&mut printing.drawn)) {
            cx.notify();
        } else {
            // Nobody sees a window that does not draw. The next frame follows it again.
            self.printing.remove(&item);
        }
    }

    fn row(
        &self,
        row: usize,
        mark: Option<ItemId>,
        now: Millis,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let line = self.lines.get(row)?;
        let s = self.all.get(line.at)?;
        let id = s.id;
        let depth = line.depth.min(DEEPEST);
        let printed = self.printing.get(&id).map(|p| p.output.read(cx));
        let printed = printed.and_then(|output| output.printed.as_deref());
        let line = printed.unwrap_or(&s.line);
        let store = self.store.read(cx);
        let account = s.account.and_then(|id| store.account(id));
        let command = div()
            .ml(px(8.))
            .children(typed(s).map(|text| crate::transcript::command(text.into(), p)));
        // The subagent that left it running has its place in the other list.
        let by = s.parent.filter(|_| s.work.is_some());
        let by = by.and_then(|id| Subagent::find(&self.all, id)).map(|by| {
            div()
                .cut()
                .flex_none()
                .max_w(px(200.))
                .ml(px(12.))
                .text_color(p.text_3)
                .debug_selector(|| format!("{} by {}", id.0, by.title))
                .child(format!("by {}", by.title))
        });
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
            .when(mark == Some(id), |d| {
                d.shadow(vec![ring(p.focus, 2., true)])
            })
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .child(badge_icon(s, account, Some(store), 16., cx).mr(px(8.)))
                    .child(div().cut().t13().medium().child(super::title(s, cx)))
                    .child(command.flex_1().cut().mono().text_color(p.text_3))
                    .children(state_of(s, Some(store), now, cx)),
            )
            .when(!is_bare(s) || s.calls > 0, |d| {
                let below = div().h(px(16.)).pl(px(24.)).flex().t12();
                let below = below.children(doing(s, line, cx)).children(calls(s, cx));
                d.child(below.children(by))
            })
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
        let mark = self.cursor().filter(|_| focused);
        #[cfg(test)]
        {
            self.drawings += 1;
            self.ringed = mark;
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
                    this.look_at_output(cx);
                }
                range
                    .filter_map(|row| this.row(row, mark, now, cx))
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
