//! The closed threads on cards, over the rest of the window. Those of the person stand by day, and those that agents
//! opened under the thread of that agent, folded.

use super::threads::{Threads, card_tooltip};
use super::*;
use crate::format::{age, count, counted, day, now};
use crate::place::Apart;
use crate::theme::{CONTROL, GUTTER, HEIGHT, LOW};
use crate::widgets::{
    Look, Move, avatar, button, field, input, keycap, open_menu, pill, ring, unless_menu,
};
use gpui::{
    AnyElement, Div, EventEmitter, MouseButton, MouseDownEvent, ScrollHandle, SharedString,
    Stateful, point,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use std::collections::{HashMap, HashSet};

/// The least width of a card.
const CARD: f32 = 272.;
const TALL: f32 = 152.;
const HEAD: f32 = 44.;
const GAP: f32 = 12.;
const SIDE: f32 = 20.;
/// Of the title with the filter, and of the row with the two kinds.
const TOP: f32 = 56.;
const KINDS: f32 = 44.;
const WIDEST: f32 = 1480.;

/// How wide and how high it is, and how far from the top of the window.
pub(super) fn frame(window: &Window) -> (f32, f32, f32) {
    let view = window.viewport_size();
    let (width, height) = (f32::from(view.width), f32::from(view.height));
    let side = (width * 0.05).clamp(GUTTER, 96.);
    let top = (height * 0.05).clamp(GUTTER, 64.);
    ((width - 2. * side).min(WIDEST), height - 2. * top, top)
}

/// What the keyboard can stop at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Card(ThreadId),
    Family(ThreadId),
}

enum What {
    Day(String),
    /// Those that the agent of this thread opened, and how many.
    Family(ThreadId, usize),
    Cards(Vec<ThreadId>),
}

struct Line {
    top: f32,
    what: What,
}

impl Line {
    fn height(&self) -> f32 {
        match self.what {
            What::Cards(_) => TALL + GAP,
            _ => HEAD,
        }
    }

    fn bottom(&self) -> f32 {
        self.top + self.height()
    }

    fn stops(&self) -> usize {
        match &self.what {
            What::Day(_) => 0,
            What::Family(..) => 1,
            What::Cards(ids) => ids.len(),
        }
    }

    fn stop(&self, at: usize) -> Option<Stop> {
        match &self.what {
            What::Day(_) => None,
            What::Family(by, _) => Some(Stop::Family(*by)),
            What::Cards(ids) => ids.get(at).copied().map(Stop::Card),
        }
    }
}

pub(super) struct Closed {
    store: Entity<Store>,
    threads: Entity<Threads>,
    field: Entity<InputState>,
    /// It shows what agents opened, and not what the person did.
    by_agents: bool,
    /// What the filter leaves of those of the person, the last one that was closed first.
    own: Vec<ThreadId>,
    /// The same of those that agents opened, by the thread of that agent.
    families: Vec<(ThreadId, Vec<ThreadId>)>,
    unfolded: HashSet<ThreadId>,
    filtering: bool,
    lines: Vec<Line>,
    columns: usize,
    /// Of what can be seen of the lines.
    height: f32,
    cursor: Option<Stop>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

/// The one to show.
impl EventEmitter<ThreadId> for Closed {}

impl Closed {
    pub fn new(
        store: Entity<Store>,
        threads: Entity<Threads>,
        query: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter by title, project or account")
                .default_value(query)
        });
        let typing = cx.subscribe(&field, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.cursor = None;
                this.scroll.set_offset(Default::default());
                this.read(cx);
            }
        });
        let news = cx.observe(&threads, |this, _, cx| this.read(cx));
        let mut this = Self {
            store,
            threads,
            field,
            by_agents: false,
            own: vec![],
            families: vec![],
            unfolded: HashSet::new(),
            filtering: false,
            lines: vec![],
            columns: 1,
            height: 0.,
            cursor: None,
            scroll: ScrollHandle::new(),
            _subscriptions: [typing, news],
        };
        this.read(cx);
        this.by_agents = this.own.is_empty() && !this.families.is_empty();
        this.arrange(cx);
        this
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.field.focus_handle(cx), cx);
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let query = self.field.read(cx).value();
        let store = self.store.read(cx);
        self.filtering = !query.trim().is_empty();
        self.own.clear();
        self.families.clear();
        let mut places = HashMap::new();
        for id in self.threads.read(cx).closed(&query) {
            let Some(by) = store.thread(id).and_then(|t| t.opened_by) else {
                self.own.push(id);
                continue;
            };
            let at = *places.entry(by).or_insert_with(|| {
                self.families.push((by, vec![]));
                self.families.len() - 1
            });
            self.families[at].1.push(id);
        }
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let now = now();
        let mut lines: Vec<Line> = vec![];
        let mut push = |what| {
            let top = lines.last().map_or(0., Line::bottom);
            lines.push(Line { top, what });
        };
        let columns = self.columns;
        if self.by_agents {
            for (by, ids) in &self.families {
                push(What::Family(*by, ids.len()));
                if self.filtering || self.unfolded.contains(by) {
                    for ids in ids.chunks(columns) {
                        push(What::Cards(ids.into()));
                    }
                }
            }
        } else {
            let at = |id: &ThreadId| store.thread(*id).and_then(|t| t.closed).unwrap_or_default();
            let days: Vec<_> = self.own.iter().map(|id| (day(at(id), now), *id)).collect();
            for same in days.chunk_by(|(a, _), (b, _)| a == b) {
                push(What::Day(same[0].0.clone()));
                for ids in same.chunks(columns) {
                    push(What::Cards(ids.iter().map(|(_, id)| *id).collect()));
                }
            }
        }
        self.lines = lines;
        if self.place().is_none() {
            self.cursor = self.lines.iter().find_map(|line| line.stop(0));
        }
        cx.notify();
    }

    fn by_agents_count(&self) -> usize {
        self.families.iter().map(|(_, ids)| ids.len()).sum()
    }

    fn switch(&mut self, by_agents: bool, cx: &mut Context<Self>) {
        if self.by_agents != by_agents {
            self.by_agents = by_agents;
            self.cursor = None;
            self.scroll.set_offset(Default::default());
            self.arrange(cx);
        }
    }

    fn fold(&mut self, by: ThreadId, cx: &mut Context<Self>) {
        if !self.unfolded.remove(&by) {
            self.unfolded.insert(by);
        }
        self.cursor = Some(Stop::Family(by));
        self.arrange(cx);
    }

    /// From the card of a thread to those that its agent opened.
    fn show_family(&mut self, by: ThreadId, cx: &mut Context<Self>) {
        self.switch(true, cx);
        self.unfolded.insert(by);
        self.cursor = Some(Stop::Family(by));
        self.arrange(cx);
        if let Some((line, _)) = self.place() {
            self.scroll_to(self.lines[line].top);
        }
    }

    /// The line of the cursor, and where it is in there.
    fn place(&self) -> Option<(usize, usize)> {
        let cursor = self.cursor?;
        self.lines.iter().enumerate().find_map(|(n, line)| {
            let mut stops = (0..line.stops()).map(|at| line.stop(at));
            Some((n, stops.position(|stop| stop == Some(cursor))?))
        })
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some((line, at)) = self.place() else {
            return;
        };
        let next = if forward {
            let same = (at + 1 < self.lines[line].stops()).then_some((line, at + 1));
            same.or_else(|| Some((self.beyond(line, true)?, 0)))
        } else {
            let same = at.checked_sub(1).map(|at| (line, at));
            same.or_else(|| {
                let line = self.beyond(line, false)?;
                Some((line, self.lines[line].stops() - 1))
            })
        };
        self.choose(next, cx);
    }

    fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        let Some((line, at)) = self.place() else {
            return;
        };
        let forward = matches!(to, Move::Down | Move::PageDown | Move::Last);
        let from = self.lines[line].top;
        let mut next = None;
        let mut n = line;
        while let Some(line) = self.beyond(n, forward) {
            let far = (self.lines[line].top - from).abs();
            let page = matches!(to, Move::PageUp | Move::PageDown);
            if page && next.is_some() && far > self.height {
                break;
            }
            next = Some((line, at.min(self.lines[line].stops() - 1)));
            n = line;
            if matches!(to, Move::Up | Move::Down) {
                break;
            }
        }
        let next = match to {
            Move::First => next.or(Some((line, 0))).map(|(line, _)| (line, 0)),
            Move::Last => next
                .or(Some((line, 0)))
                .map(|(line, _)| (line, self.lines[line].stops() - 1)),
            _ => next,
        };
        self.choose(next, cx);
    }

    /// The next line that has something to stop at.
    fn beyond(&self, line: usize, forward: bool) -> Option<usize> {
        let stops = |n: &usize| self.lines[*n].stops() > 0;
        if forward {
            (line + 1..self.lines.len()).find(stops)
        } else {
            (0..line).rev().find(stops)
        }
    }

    fn choose(&mut self, place: Option<(usize, usize)>, cx: &mut Context<Self>) {
        let Some((n, at)) = place else {
            return;
        };
        let line = &self.lines[n];
        self.cursor = line.stop(at);
        // With the heading, when that is the line above.
        let above = n.checked_sub(1).map(|n| &self.lines[n]);
        let head = above.filter(|above| !matches!(above.what, What::Cards(_)));
        let (start, end) = (head.unwrap_or(line).top, line.bottom());
        let top = -f32::from(self.scroll.offset().y);
        self.scroll_to(top.max(end - self.height).min(start));
        cx.notify();
    }

    fn scroll_to(&mut self, top: f32) {
        let end = self.lines.last().map_or(0., Line::bottom) - self.height;
        let top = top.min(end).max(0.);
        self.scroll.set_offset(point(px(0.), px(-top)));
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        match self.cursor {
            Some(Stop::Card(id)) => cx.emit(id),
            Some(Stop::Family(by)) if !self.filtering => self.fold(by, cx),
            _ => {}
        }
    }

    fn day(title: &str, cx: &App) -> Div {
        div()
            .h(px(HEAD))
            .flex()
            .items_center()
            .debug_selector(|| format!("closed on {title}"))
            .t14()
            .medium()
            .text_color(cx.palette().text_2)
            .child(title.to_owned())
    }

    fn family(&self, by: ThreadId, n: usize, marked: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let list = self.threads.read(cx);
        let names = list.names(by);
        let unfolded = self.filtering || self.unfolded.contains(&by);
        let arrow = if unfolded {
            "icons/chevron-down.svg"
        } else {
            "icons/chevron-right.svg"
        };
        let title = names.map_or("A thread that is gone", |names| names.title.as_str());
        let fill = p.fill;
        div()
            .id(("family", by.0 as u64))
            .debug_selector(|| format!("closed family {} {n} {unfolded}", by.0))
            .h(px(HEAD - 6.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(CONTROL))
            .when(marked, |d| d.shadow(vec![ring(p.focus, 2., true)]))
            .when(!self.filtering, |d| {
                d.hover(move |s| s.bg(fill))
                    .on_click(cx.listener(move |s, _, _, cx| s.fold(by, cx)))
            })
            .child(icon(arrow, 14., p.text_2))
            .children(names.map(|names| avatar(&names.project, names.tint, 20., cx)))
            .child(div().cut().t14().medium().child(title.to_owned()))
            .child(
                div()
                    .flex_none()
                    .t12()
                    .figures()
                    .text_color(p.text_3)
                    .child(counted(n as u64, "thread")),
            )
    }

    fn card(
        &self,
        id: ThreadId,
        width: f32,
        marked: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let p = cx.palette();
        let store = self.store.read(cx);
        let list = self.threads.read(cx);
        let (thread, names) = (store.thread(id)?, list.names(id)?);
        let at = thread.closed?;
        let said = store
            .has(Feature::Highlights)
            .then(|| thread.highlights.first())
            .flatten();
        let opened = self.families.iter().find(|(by, _)| *by == id);
        let hover = p.fill;
        let top = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(20.))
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
            .child(
                div()
                    .flex_none()
                    .figures()
                    .text_color(p.text_3)
                    .child(age(now() - at)),
            );
        let bottom = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(16.))
            .mt_auto()
            .t12()
            .text_color(p.text_3)
            .children(names.logo.map(|path| icon(path, 12., p.text_3)))
            .children(
                Apart::of(thread)
                    .is_some()
                    .then(|| icon("bc/worktree.svg", 12., p.text_3)),
            )
            .child(div().flex_1().cut().child(names.account.clone()))
            .children(opened.map(|(_, ids)| self.opened(id, ids.len(), cx)));
        let card = div()
            .id(("closed", id.0 as u64))
            .debug_selector(|| format!("closed card {}", id.0))
            .w(px(width))
            .h(px(TALL))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .rounded(px(CONTROL))
            .border_1()
            .border_color(p.line)
            .bg(p.panel)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(marked, |d| d.shadow(vec![ring(p.focus, 2., false)]))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(id)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, event: &MouseDownEvent, window, cx| {
                    s.cursor = Some(Stop::Card(id));
                    cx.notify();
                    if let Some(menu) = s.threads.read(cx).thread_menu(id, cx) {
                        let focus = s.field.focus_handle(cx);
                        open_menu(menu, &focus, event.position, window, cx);
                    }
                }),
            )
            .tooltip(card_tooltip(self.store.clone(), id))
            .child(top)
            .child(
                div()
                    .t14()
                    .medium()
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(names.title.clone()),
            )
            .children(said.map(|said| {
                div()
                    .t12()
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_color(p.text_2)
                    .child(said.text.clone())
            }))
            .child(bottom);
        Some(card.into_any_element())
    }

    /// Leads to those that its agent opened.
    fn opened(&self, by: ThreadId, n: usize, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let hover = p.fill_hover;
        let tip = format!("{} opened by its agent", counted(n as u64, "thread"));
        div()
            .id(("opened", by.0 as u64))
            .debug_selector(|| format!("closed opened {} {n}", by.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(4.))
            .rounded(px(5.))
            .bg(p.fill)
            .hover(move |s| s.bg(hover))
            .text_color(p.text_2)
            .figures()
            .child(icon("icons/chevron-right.svg", 12., p.text_2))
            .child(count(n as u64))
            .tooltip(unless_menu(move |w, cx| {
                Tooltip::new(tip.clone()).build(w, cx)
            }))
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                s.show_family(by, cx);
            }))
    }

    fn kind(&self, by_agents: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let on = self.by_agents == by_agents;
        let (id, name, n) = if by_agents {
            ("by-agents", "Opened by agents", self.by_agents_count())
        } else {
            ("yours", "Yours", self.own.len())
        };
        pill(id, on, cx)
            .debug_selector(|| format!("closed {id} {n} {on}"))
            .when(on, |d| d.bg(p.fill_hover))
            .child(name)
            .child(
                div()
                    .t12()
                    .figures()
                    .text_color(if on { p.text_2 } else { p.text_3 })
                    .child(count(n as u64)),
            )
            .on_click(cx.listener(move |s, _, window, cx| {
                s.focus(window, cx);
                s.switch(by_agents, cx);
            }))
    }

    /// What stands there without a card, and the way to the other kind when that one has some.
    fn nothing(&self, cx: &Context<Self>) -> Div {
        let (whose, others) = if self.by_agents {
            ("closed thread that an agent opened", self.own.len())
        } else {
            ("closed thread of yours", self.by_agents_count())
        };
        let query = self.field.read(cx).value();
        let text = if self.filtering {
            format!("No {whose} matches \"{query}\".")
        } else {
            format!("There is no {whose}.")
        };
        let to = !self.by_agents;
        let other = if to { "opened by agents" } else { "of yours" };
        div()
            .p(px(SIDE))
            .text_color(cx.palette().text_2)
            .child(text)
            .when(others > 0, |d| {
                let label = format!("Show {} {other}", count(others as u64));
                d.child(
                    div().mt(px(12.)).flex().child(
                        button("other-kind", label, Look::Secondary, cx)
                            .debug_selector(|| "closed other kind".into())
                            .on_click(cx.listener(move |s, _, _, cx| s.switch(to, cx))),
                    ),
                )
            })
    }
}

impl Render for Closed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (width, height, _) = frame(window);
        // Without the line around it.
        let room = width - 2. - SIDE - GUTTER - 4.;
        self.height = height - 2. - TOP - KINDS;
        let columns = (((room + GAP) / (CARD + GAP)) as usize).max(1);
        if columns != self.columns {
            self.columns = columns;
            self.arrange(cx);
        }
        let wide = (room - GAP * (columns - 1) as f32) / columns as f32;
        let p = cx.palette();
        let top = -f32::from(self.scroll.offset().y);
        let first = self.lines.partition_point(|l| l.bottom() <= top);
        let seen = self.lines[first..]
            .iter()
            .take_while(|l| l.top < top + self.height)
            .map(|line| {
                let row = div()
                    .absolute()
                    .top(px(line.top))
                    .left(px(SIDE))
                    .w(px(room));
                match &line.what {
                    What::Day(title) => row.child(Self::day(title, cx)),
                    What::Family(by, n) => {
                        let marked = self.cursor == Some(Stop::Family(*by));
                        row.child(self.family(*by, *n, marked, cx))
                    }
                    What::Cards(ids) => {
                        row.flex()
                            .gap(px(GAP))
                            .children(ids.iter().filter_map(|id| {
                                let marked = self.cursor == Some(Stop::Card(*id));
                                self.card(*id, wide, marked, cx)
                            }))
                    }
                }
            });
        let all = self.lines.last().map_or(0., Line::bottom);
        let lines = div().relative().w_full().h(px(all)).children(seen);
        div()
            .debug_selector(|| "closed dialog".into())
            .key_context(context::CLOSED)
            .on_action(cx.listener(|s, _: &keys::Left, _, cx| s.step(false, cx)))
            .on_action(cx.listener(|s, _: &keys::Right, _, cx| s.step(true, cx)))
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.go(Move::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.go(Move::Down, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.go(Move::PageUp, cx)))
            .on_action(cx.listener(|s, _: &keys::PageDown, _, cx| s.go(Move::PageDown, cx)))
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.go(Move::First, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.go(Move::Last, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, _, cx| s.pick(cx)))
            .on_action(cx.listener(|s, _: &keys::NextThread, _, cx| s.switch(!s.by_agents, cx)))
            .on_action(cx.listener(|s, _: &keys::PreviousThread, _, cx| s.switch(!s.by_agents, cx)))
            .h(px(height - 2.))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(TOP))
                    .flex_none()
                    .pl(px(SIDE))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon("bc/trash.svg", 20., p.text_2))
                    .child(div().flex_none().t16().child("Closed threads"))
                    .child(
                        field(true, cx)
                            .flex_1()
                            .min_w_0()
                            .h(px(HEIGHT))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .bg(p.display)
                            .child(icon("icons/search.svg", 16., p.text_3))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(input(&self.field, false, cx).t13()),
                            ),
                    )
                    .child(
                        button("close", "Close", Look::Ghost, cx)
                            .debug_selector(|| "leave closed".into())
                            .px(px(6.))
                            .child(keycap("Esc", cx))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(keys::Back), cx)
                            }),
                    ),
            )
            .child(
                div()
                    .h(px(KINDS))
                    .flex_none()
                    .px(px(SIDE))
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .border_b_1()
                    .border_color(p.line)
                    .min_h(px(LOW))
                    .child(self.kind(false, cx))
                    .child(self.kind(true, cx)),
            )
            .child(if self.lines.is_empty() {
                self.nothing(cx)
            } else {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("closed-cards")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(lines),
                    )
                    .vertical_scrollbar(&self.scroll)
            })
    }
}
