//! A compact corner card showing the open thread's subagents and delegated threads while the side panel is closed.

use crate::format::{count, counted, now};
use crate::keys;
use crate::marks::{Mark, mark};
use crate::store::{Conversation, ConversationEvent, Store, StoreEvent};
use crate::subagent::{attention, badge_icon, merged, time};
use crate::theme::{CARD, CONTROL, GUTTER, Themed as _, column};
use crate::widgets::{Clock, Look, Type as _, action, icon};
use bc_proto::{AccountId, ItemId, Millis, Status, Subagent, ThreadId};
use gpui::{
    Context, Div, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::tooltip::Tooltip;
use std::ops::Range;
use std::time::Duration;

const CARD_WIDTH: f32 = 264.;
const RUNNING_ROW: f32 = 32.;
const PREVIOUS_ROW: f32 = 30.;
const MAX_RUNNING: f32 = 192.;
const MAX_PREVIOUS: f32 = 180.;
const ROOMY: f32 = 640.;

pub(super) enum CornerEvent {
    Open(ItemId),
    OpenPanel,
}

#[derive(PartialEq, Eq)]
struct Key {
    id: ItemId,
    status: Status,
    title: String,
    account: Option<AccountId>,
    engine: Option<String>,
    opened: Option<ThreadId>,
    at: Millis,
    ended: Option<Millis>,
    attention: Option<Mark>,
}

fn summary(s: &Subagent, store: &Store) -> Key {
    Key {
        id: s.id,
        status: s.status,
        title: s.title.clone(),
        account: s.account,
        engine: s.engine.clone(),
        opened: s.opened,
        at: s.at,
        ended: s.ended,
        attention: attention(s, Some(store)).map(|(m, _)| m),
    }
}

pub(super) struct Corner {
    store: Entity<Store>,
    thread: Option<Entity<Conversation>>,
    shown: bool,
    pub(super) pane_width: Pixels,
    running: Vec<Subagent>,
    previous: Vec<Subagent>,
    summary: Vec<Key>,
    /// `None` follows the default rule for room and activity; `Some` honours a click to expand or collapse.
    user_expanded: Option<bool>,
    previous_open: bool,
    running_scroll: UniformListScrollHandle,
    previous_scroll: UniformListScrollHandle,
    clock: Clock,
    _conv: Option<Subscription>,
    _store: Option<Subscription>,
}

impl EventEmitter<CornerEvent> for Corner {}

impl Corner {
    pub(super) fn new(store: Entity<Store>) -> Self {
        Self {
            store,
            thread: None,
            shown: false,
            pane_width: px(0.),
            running: vec![],
            previous: vec![],
            summary: vec![],
            user_expanded: None,
            previous_open: false,
            running_scroll: UniformListScrollHandle::new(),
            previous_scroll: UniformListScrollHandle::new(),
            clock: Clock::default(),
            _conv: None,
            _store: None,
        }
    }

    pub(super) fn sync(
        &mut self,
        thread: Option<Entity<Conversation>>,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        let same_thread = self.thread == thread;
        let thread = match thread {
            Some(thread) if shown => thread,
            other => {
                if !same_thread {
                    self.thread = other;
                    self.reset_state();
                }
                if self.shown || self._conv.is_some() {
                    self.shown = false;
                    self._conv = None;
                    self._store = None;
                    self.clock.set(None, cx);
                    cx.notify();
                }
                return;
            }
        };
        if !same_thread {
            self.thread = Some(thread.clone());
            self.reset_state();
        }
        if !self.shown || !same_thread {
            self.shown = true;
            self._conv = Some(cx.subscribe(&thread, |this, _, event, cx| match event {
                ConversationEvent::Reset | ConversationEvent::Subagents(_) => this.refresh(cx),
                _ => {}
            }));
            self._store = Some(cx.subscribe(&self.store, |this, _, event, cx| {
                if matches!(event, StoreEvent::Threads | StoreEvent::Accounts) {
                    this.refresh(cx);
                }
            }));
            self.refresh(cx);
            cx.notify();
        }
    }

    fn reset_state(&mut self) {
        self.running.clear();
        self.previous.clear();
        self.summary.clear();
        self.user_expanded = None;
        self.previous_open = false;
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = &self.thread else {
            return;
        };
        let conv = thread.read(cx);
        let list = conv.transcript().map_or(&[][..], |t| &t.subagents);
        let store = self.store.read(cx);
        let all = merged(conv.thread(), list, store);
        let mut running = vec![];
        let mut previous = vec![];
        for s in all.iter().filter(|s| s.work.is_none()) {
            if s.status == Status::Running {
                running.push(s.clone());
            } else {
                previous.push(s.clone());
            }
        }
        previous.reverse();
        let next_summary: Vec<Key> = running
            .iter()
            .chain(previous.iter())
            .map(|s| summary(s, store))
            .collect();
        if next_summary == self.summary {
            return;
        }
        self.running = running;
        self.previous = previous;
        self.summary = next_summary;
        if self.previous.is_empty() {
            self.previous_open = false;
        }
        cx.notify();
    }

    fn expanded(&self, cx: &Context<Self>) -> bool {
        if let Some(expanded) = self.user_expanded {
            return expanded;
        }
        let width = f32::from(self.pane_width);
        let margin = (width - column(cx)) / 2.;
        let has_margin = margin >= CARD_WIDTH + 24.;
        (!self.running.is_empty() && width >= ROOMY) || has_margin
    }

    fn running_row(
        &self,
        row: usize,
        now: Millis,
        scrolls: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let s = self.running.get(row)?;
        let p = cx.palette();
        let store = self.store.read(cx);
        let account = s.account.and_then(|id| store.account(id));
        let need = attention(s, Some(store));
        let dot = need.map_or(p.working, |(m, _)| m.color(p));
        let id = s.id;
        let elapsed = time(s, now);
        Some(
            div()
                .w_full()
                .h(px(RUNNING_ROW))
                .pl(px(4.))
                .pr(px(if scrolls { 12. } else { 4. }))
                .flex()
                .items_center()
                .child(
                    div()
                        .id(("corner-run", id.0 as u64))
                        .debug_selector(|| format!("corner agent {}", id.0))
                        .flex_1()
                        .min_w_0()
                        .h(px(RUNNING_ROW - 2.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(CONTROL))
                        .hover(|s| s.bg(p.panel))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CornerEvent::Open(id))))
                        .child(
                            div()
                                .relative()
                                .size(px(20.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(badge_icon(s, account, Some(store), 15., cx))
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(-1.))
                                        .right(px(-2.))
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(dot),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .cut()
                                .t12()
                                .medium()
                                .text_color(p.text)
                                .child(s.title.clone()),
                        )
                        .when_some(need, |d, (m, word)| {
                            d.child(
                                div()
                                    .flex_none()
                                    .t12()
                                    .medium()
                                    .text_color(m.color(p))
                                    .child(word),
                            )
                        })
                        .when_some(elapsed, |d, elapsed| {
                            d.child(
                                div()
                                    .flex_none()
                                    .t12()
                                    .figures()
                                    .text_color(p.text_3)
                                    .child(elapsed),
                            )
                        }),
                ),
        )
    }

    fn previous_row(
        &self,
        row: usize,
        now: Millis,
        scrolls: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let s = self.previous.get(row)?;
        let p = cx.palette();
        let store = self.store.read(cx);
        let account = s.account.and_then(|id| store.account(id));
        let id = s.id;
        let failed = s.status == Status::Failed;
        let elapsed = time(s, now);
        Some(
            div()
                .w_full()
                .h(px(PREVIOUS_ROW))
                .pl(px(4.))
                .pr(px(if scrolls { 12. } else { 4. }))
                .flex()
                .items_center()
                .child(
                    div()
                        .id(("corner-prev", id.0 as u64))
                        .debug_selector(|| format!("corner agent {}", id.0))
                        .flex_1()
                        .min_w_0()
                        .h(px(PREVIOUS_ROW - 2.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(CONTROL))
                        .hover(|s| s.bg(p.panel))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CornerEvent::Open(id))))
                        .child(
                            div()
                                .size(px(18.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(badge_icon(s, account, Some(store), 14., cx)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .cut()
                                .t12()
                                .text_color(if failed { p.fault } else { p.text_2 })
                                .child(s.title.clone()),
                        )
                        .when(failed, |d| d.child(mark(Mark::Failed, cx)))
                        .when_some(elapsed, |d, elapsed| {
                            d.child(
                                div()
                                    .flex_none()
                                    .t12()
                                    .figures()
                                    .text_color(p.text_3)
                                    .child(elapsed),
                            )
                        }),
                ),
        )
    }

    fn pill(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let store = self.store.read(cx);
        let running = self.running.len();
        let need = self
            .running
            .iter()
            .find_map(|s| attention(s, Some(store)).map(|(m, _)| m));
        let label = if running > 0 {
            format!("{} running", count(running as u64))
        } else {
            counted(self.previous.len() as u64, "agent")
        };
        let pill = div()
            .id("corner-pill")
            .debug_selector(|| "corner pill".into())
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .hover(|s| s.bg(p.panel))
            .occlude()
            .block_mouse_except_scroll()
            .on_click(cx.listener(|this, _, _, cx| {
                this.user_expanded = Some(true);
                cx.notify();
            }))
            .map(|d| {
                if running > 0 {
                    d.child(mark(need.unwrap_or(Mark::Working), cx))
                } else {
                    d.child(icon("bc/branches.svg", 14., p.text_2))
                }
            })
            .child(
                div()
                    .t12()
                    .medium()
                    .figures()
                    .text_color(if running > 0 { p.text } else { p.text_2 })
                    .child(label),
            )
            .child(icon("icons/chevron-down.svg", 14., p.text_3));
        div().absolute().top(px(10.)).right(px(GUTTER)).child(pill)
    }

    fn card(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let now = now();
        let running = self.running.len();
        let heading = if running > 0 {
            format!("Subagents · {} running", count(running as u64))
        } else {
            "Subagents".into()
        };
        let header = div()
            .h(px(32.))
            .pl(px(12.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .cut()
                    .t12()
                    .medium()
                    .figures()
                    .text_color(p.text_2)
                    .child(heading),
            )
            .child(
                action("corner-open-panel", Look::Ghost, cx)
                    .debug_selector(|| "corner open panel".into())
                    .size(px(24.))
                    .px(px(0.))
                    .child(icon("icons/panel-right.svg", 14., p.text_2))
                    .tooltip(|window, cx| {
                        Tooltip::new(format!(
                            "Open Subagents panel ({})",
                            keys::called("Ctrl+Shift+S")
                        ))
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(CornerEvent::OpenPanel))),
            )
            .child(
                action("corner-collapse", Look::Ghost, cx)
                    .debug_selector(|| "corner toggle".into())
                    .size(px(24.))
                    .px(px(0.))
                    .child(icon("icons/chevron-up.svg", 14., p.text_2))
                    .tooltip(|window, cx| Tooltip::new("Collapse").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.user_expanded = Some(false);
                        cx.notify();
                    })),
            );

        let running_list = (!self.running.is_empty()).then(|| {
            let total = self.running.len() as f32 * RUNNING_ROW;
            let scrolls = total > MAX_RUNNING;
            let h = total.min(MAX_RUNNING);
            let list = uniform_list(
                "corner-running",
                self.running.len(),
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    range
                        .filter_map(|row| this.running_row(row, now, scrolls, cx))
                        .collect()
                }),
            )
            .size_full()
            .track_scroll(&self.running_scroll);
            div()
                .relative()
                .w_full()
                .h(px(h))
                .overflow_hidden()
                .child(list)
                .when(scrolls, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Scrollbar::vertical(&self.running_scroll)),
                    )
                })
        });

        let previous_count = self.previous.len();
        let previous = (previous_count > 0).then(|| {
            let chevron = if self.previous_open {
                "icons/chevron-down.svg"
            } else {
                "icons/chevron-right.svg"
            };
            let toggle = div()
                .id("corner-previous")
                .debug_selector(|| "corner previous".into())
                .h(px(PREVIOUS_ROW))
                .mx(px(4.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(CONTROL))
                .hover(|s| s.bg(p.panel))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.previous_open = !this.previous_open;
                    cx.notify();
                }))
                .child(icon("bc/branches.svg", 14., p.text_3))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .cut()
                        .t12()
                        .text_color(p.text_2)
                        .child("Previous agents"),
                )
                .child(
                    div()
                        .flex_none()
                        .t12()
                        .figures()
                        .text_color(p.text_3)
                        .child(count(previous_count as u64)),
                )
                .child(icon(chevron, 14., p.text_3));

            let list = self.previous_open.then(|| {
                let total = previous_count as f32 * PREVIOUS_ROW;
                let scrolls = total > MAX_PREVIOUS;
                let h = total.min(MAX_PREVIOUS);
                let list = uniform_list(
                    "corner-previous-list",
                    previous_count,
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|row| this.previous_row(row, now, scrolls, cx))
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.previous_scroll);
                div()
                    .relative()
                    .w_full()
                    .h(px(h))
                    .overflow_hidden()
                    .child(list)
                    .when(scrolls, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .child(Scrollbar::vertical(&self.previous_scroll)),
                        )
                    })
            });

            div()
                .when(!self.running.is_empty(), |d| {
                    d.mt(px(4.)).pt(px(4.)).border_t_1().border_color(p.line)
                })
                .child(toggle)
                .children(list)
        });

        let max_w = (f32::from(self.pane_width) - 2. * GUTTER).max(180.);
        let card = div()
            .id("corner-subagents")
            .debug_selector(|| "corner subagents".into())
            .w(px(CARD_WIDTH.min(max_w)))
            .pb(px(4.))
            .flex()
            .flex_col()
            .rounded(px(CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .occlude()
            .block_mouse_except_scroll()
            .child(header)
            .children(running_list)
            .children(previous);
        div().absolute().top(px(10.)).right(px(GUTTER)).child(card)
    }
}

impl Render for Corner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.shown || (self.running.is_empty() && self.previous.is_empty()) {
            self.clock.set(None, cx);
            return div().absolute().size_0().into_any_element();
        }
        let expanded = self.expanded(cx);
        let ticks = expanded && !self.running.is_empty();
        self.clock.set(ticks.then_some(Duration::from_secs(1)), cx);
        if expanded {
            self.card(cx).into_any_element()
        } else {
            self.pill(cx).into_any_element()
        }
    }
}

#[cfg(test)]
impl Corner {
    pub(super) fn counts(&self) -> bool {
        self.clock.runs()
    }
}
