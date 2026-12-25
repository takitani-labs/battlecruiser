//! What the agent of the thread handed to others: all of them, and one at a time.

mod list;
mod tree;

use super::View;
use crate::format::{count, now};
use crate::keys::{self, context};
use crate::marks::{Mark, mark};
use crate::previews::Previews;
use crate::store::{Conversation, ConversationEvent, Loaded, Store};
use crate::subagent::state;
use crate::theme::{HEIGHT, Themed as _};
use crate::transcript::{Transcript, TranscriptEvent};
use crate::widgets::{Clock, Look, Move, Type as _, action, button, field, icon, input, keycap};
use bc_proto::{ItemId, Status, Subagent};
use gpui::{
    AnyView, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use list::List;
use std::time::Duration;

pub struct Subagents {
    thread: Entity<Conversation>,
    store: Entity<Store>,
    focus: FocusHandle,
    listening: Option<Subscription>,
    there: There,
    /// Until loading takes long enough for a word.
    wait: Option<Task<()>>,
    /// The agent, while somebody has to answer it. The panel can lie over the question.
    asks: Option<(Mark, String)>,
    list: Entity<List>,
    filter: Entity<InputState>,
    /// From one to what it started. The last one shows, or the list when there is none.
    steps: Vec<Step>,
    clock: Clock,
    _subscriptions: [Subscription; 2],
}

struct Step {
    /// As the thread last had it.
    entry: Subagent,
    gone: bool,
    inside: Entity<Transcript>,
    _events: Subscription,
}

#[derive(Clone, PartialEq)]
enum There {
    Loading,
    Failed(String),
    Nothing,
    Some,
}

/// How many run, or how many there are.
pub fn says(thread: &Conversation, _: &Store) -> Option<SharedString> {
    let all = &thread.transcript()?.subagents;
    let running = all.iter().filter(|s| s.status == Status::Running).count();
    match (running, all.len()) {
        (0, 0) => None,
        (0, all) => Some(count(all as u64).into()),
        _ => Some(format!("{} running", count(running as u64)).into()),
    }
}

impl View for Subagents {
    const CACHED: bool = false;

    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter subagents"));
        let field = filter.focus_handle(cx);
        let list = cx.new(|_| List::new(thread.clone(), focus.clone(), field));
        let subscriptions = [
            cx.subscribe_in(&list, window, |this, _, id, window, cx| {
                this.step_into(*id, window, cx);
            }),
            cx.subscribe(&filter, |this, filter, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = filter.read(cx).value();
                    this.list.update(cx, |list, cx| list.filter(&query, cx));
                    cx.notify();
                }
            }),
        ];
        Self {
            thread,
            store,
            focus,
            listening: None,
            there: There::Loading,
            wait: None,
            asks: None,
            list,
            filter,
            steps: vec![],
            clock: Clock::default(),
            _subscriptions: subscriptions,
        }
    }

    fn shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        let thread = self.thread.clone();
        self.listening = shown.then(|| {
            cx.subscribe_in(&thread, window, |this, _, event, window, cx| match event {
                ConversationEvent::Appended(_) | ConversationEvent::Prepended { .. } => {}
                _ => this.look(window, cx),
            })
        });
        self.wait = None;
        self.clock.set(None, cx);
        self.top(shown, cx);
        if shown {
            self.look(window, cx);
        }
    }
}

impl Subagents {
    /// Puts what shows into sight, or takes it out of it.
    fn top(&self, shown: bool, cx: &mut Context<Self>) {
        let Some(step) = self.steps.last() else {
            return self.list.update(cx, |list, cx| list.shown(shown, cx));
        };
        step.inside.update(cx, |inside, cx| match shown {
            true => inside.show_inside(step.entry.id, &self.thread, cx),
            false => inside.let_go(cx),
        });
    }

    /// Brings what this view keeps of the thread up to date.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx);
        let t = thread.transcript();
        let there = match thread.loaded() {
            Loaded::Not => There::Loading,
            Loaded::Failed(error) => There::Failed(error.message.clone()),
            Loaded::Ready(t) if t.subagents.is_empty() => There::Nothing,
            Loaded::Ready(_) => There::Some,
        };
        let oldest = t.and_then(|t| t.live.asks.iter().min_by_key(|ask| ask.id));
        let asks = oldest.map(|open| {
            let store = self.store.read(cx);
            let config = store.thread(thread.thread()).map(|t| &t.config);
            let account = config.and_then(|config| store.account(config.account));
            let agent = account.map_or("The agent", |a| &a.agent);
            (Mark::asks(&open.ask), agent.to_owned())
        });
        let mut other = self.there != there;
        let mut changed = other || self.asks != asks;
        if let Some(t) = t {
            for step in &mut self.steps {
                let entry = Subagent::find(&t.subagents, step.entry.id);
                other |= step.gone != entry.is_none();
                step.gone = entry.is_none();
                if let Some(entry) = entry.filter(|entry| **entry != step.entry) {
                    changed = true;
                    step.entry = entry.clone();
                }
            }
        }
        self.there = there;
        self.asks = asks;
        self.wait = (self.there == There::Loading).then(|| {
            cx.spawn(async move |this, cx| {
                let short = Duration::from_millis(150);
                cx.background_executor().timer(short).await;
                let _ = this.update(cx, |this, cx| {
                    this.wait = None;
                    cx.notify();
                });
            })
        });
        // What had the keyboard may not be drawn any more.
        if other && self.focus.contains_focused(window, cx) {
            self.focus_handle(cx).focus(window, cx);
        }
        if changed || other {
            cx.notify();
        }
    }

    fn go(&self, to: Move, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| list.go(to, cx));
    }

    /// From the conversation, whatever was open before.
    pub fn open(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if self.steps.last().is_none_or(|step| step.entry.id != id) {
            self.back_to(0, window, cx);
            self.step_into(id, window, cx);
        }
    }

    fn step_into(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.thread.read(cx).transcript();
        let Some(entry) = t.and_then(|t| Subagent::find(&t.subagents, id)).cloned() else {
            return;
        };
        if self.steps.is_empty() {
            self.list.update(cx, |list, cx| list.select(id, cx));
        }
        self.top(false, cx);
        let store = self.store.clone();
        let inside = cx.new(|cx| {
            let previews = cx.new(|cx| Previews::new(store.clone(), window, cx));
            Transcript::new(store, previews, window, cx)
        });
        let events = cx.subscribe_in(&inside, window, |this, _, event, window, cx| match event {
            TranscriptEvent::Subagent(id) => this.step_into(*id, window, cx),
            TranscriptEvent::Leave => this.back_to(this.steps.len().saturating_sub(1), window, cx),
            // Nobody writes to a subagent, and it runs on the account of its thread.
            TranscriptEvent::PickAccount
            | TranscriptEvent::TakeBack(_)
            | TranscriptEvent::Pictures(..) => {}
        });
        self.steps.push(Step {
            entry,
            gone: false,
            inside,
            _events: events,
        });
        self.settle(window, cx);
    }

    /// Leaves all but the first so many steps.
    fn back_to(&mut self, steps: usize, window: &mut Window, cx: &mut Context<Self>) {
        if steps < self.steps.len() {
            self.top(false, cx);
            self.steps.truncate(steps);
            self.settle(window, cx);
        }
    }

    /// After a step.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clock.set(None, cx);
        self.top(true, cx);
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.steps.len().checked_sub(1) {
            self.back_to(before, window, cx);
        } else if !self.filter.read(cx).value().is_empty() {
            self.filter
                .update(cx, |filter, cx| filter.set_value("", window, cx));
            self.list.update(cx, |list, cx| list.filter("", cx));
            cx.notify();
        } else {
            cx.propagate();
        }
    }
}

impl Focusable for Subagents {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.steps.last() {
            Some(step) if !step.gone => step.inside.focus_handle(cx),
            None if self.there == There::Some => self.filter.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Subagents {
    /// Where one is, and the way back.
    fn way(&self, step: &Step, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let back = |steps: usize, name: SharedString| {
            action(("back", steps), Look::Ghost, cx)
                .debug_selector(move || format!("back {steps}"))
                .px(px(8.))
                .on_click(cx.listener(move |this, _, window, cx| this.back_to(steps, window, cx)))
                .when(steps == 0, |d| {
                    d.child(icon("icons/arrow-left.svg", 16., p.text_2))
                })
                // The title of the open one keeps its room for longer.
                .when(steps > 0, |d| d.flex_shrink(50.).min_w_0())
                .child(div().cut().child(name))
        };
        let into = || icon("icons/chevron-right.svg", 14., p.text_3).mx(px(4.));
        let before = self.steps.iter().rev().skip(1).rev().enumerate();
        let before = before.flat_map(|(i, step)| {
            let name = step.entry.title.clone().into();
            [
                into().into_any_element(),
                back(i + 1, name).into_any_element(),
            ]
        });
        div()
            .h(px(HEIGHT + 8.))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(8.))
            .pr(px(16.))
            .border_b_1()
            .border_color(p.line)
            .child(back(0, "All".into()))
            .children(before)
            .child(into())
            .child(
                div()
                    .debug_selector(|| "here".into())
                    .flex_auto()
                    .cut()
                    .px(px(8.))
                    .t13()
                    .bold()
                    .child(step.entry.title.clone()),
            )
            .when(!step.gone, |d| d.children(state(&step.entry, now(), cx)))
    }

    /// The list with its field, or why there is none.
    fn all(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let words = |text: SharedString| {
            div()
                .px(px(20.))
                .pt(px(16.))
                .t13()
                .text_color(p.text_2)
                .child(text)
        };
        let page = div().flex_1().min_h_0().flex().flex_col();
        match &self.there {
            There::Loading if self.wait.is_some() => return page,
            There::Loading => return page.child(words("Loading the conversation".into())),
            There::Failed(why) => return page.child(words(why.clone().into())),
            There::Nothing => {
                return page.child(words(
                    "This thread has no subagents. When its agent starts one, you can follow it here."
                        .into(),
                ));
            }
            There::Some => {}
        }
        let query = self.filter.read(cx).value();
        let (shown, all) = self.list.read(cx).count();
        let filter = field(self.filter.focus_handle(cx).is_focused(window), cx)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(HEIGHT))
            .px(px(8.))
            .bg(p.display)
            .child(icon("icons/search.svg", 16., p.text_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input(&self.filter, false, cx).t13()),
            )
            .when(!query.is_empty(), |d| {
                let of = format!("{} of {}", count(shown as u64), count(all as u64));
                d.child(
                    div()
                        .flex_none()
                        .t12()
                        .figures()
                        .text_color(p.text_2)
                        .child(of),
                )
            });
        page.child(div().flex_none().px(px(12.)).py(px(8.)).child(filter))
            .map(|d| match shown {
                0 => d.child(words(format!("No subagent matches \"{query}\".").into())),
                _ => d.child(div().flex_1().min_h_0().child(
                    AnyView::from(self.list.clone()).cached(StyleRefinement::default().size_full()),
                )),
            })
    }

    fn one(&self, step: &Step, cx: &Context<Self>) -> Div {
        let page = div().flex_1().min_h_0().flex().flex_col();
        let page = page.child(self.way(step, cx));
        if step.gone {
            let p = cx.palette();
            return page.child(
                div()
                    .debug_selector(|| "gone".into())
                    .px(px(20.))
                    .pt(px(16.))
                    .t13()
                    .text_color(p.text_2)
                    .child("The agent took this subagent back, so nothing is left of it."),
            );
        }
        page.child(div().flex_1().min_h_0().child(
            AnyView::from(step.inside.clone()).cached(StyleRefinement::default().size_full()),
        ))
    }

    fn question(&self, sign: Mark, agent: &str, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        div()
            .h(px(HEIGHT + 8.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(8.))
            .border_t_1()
            .border_color(p.line)
            .t13()
            .text_color(p.text_2)
            .child(mark(sign, cx))
            .child(
                div()
                    .flex_1()
                    .cut()
                    .child(format!("{agent} is waiting for your answer")),
            )
            .child(
                button("answer", "Answer", Look::Ghost, cx)
                    .debug_selector(|| "answer from here".into())
                    .px(px(8.))
                    .child(keycap("Ctrl+J", cx))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(keys::NextNeedsYou), cx)
                    }),
            )
    }
}

impl Render for Subagents {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.steps.last();
        let runs = step.is_some_and(|step| !step.gone && step.entry.status == Status::Running);
        self.clock.set(runs.then_some(Duration::from_secs(1)), cx);
        let page = match self.steps.last() {
            Some(step) => self.one(step, cx),
            None => self.all(window, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .when(self.steps.is_empty(), |d| {
                d.key_context(context::SUBAGENTS)
                    .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.go(Move::Up, cx)))
                    .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.go(Move::Down, cx)))
                    .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.go(Move::PageUp, cx)))
                    .on_action(cx.listener(|s, _: &keys::PageDown, _, cx| s.go(Move::PageDown, cx)))
                    .on_action(cx.listener(|s, _: &keys::First, _, cx| s.go(Move::First, cx)))
                    .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.go(Move::Last, cx)))
                    .on_action(cx.listener(|s, _: &keys::Pick, window, cx| {
                        if let Some(id) = s.list.read(cx).cursor() {
                            s.step_into(id, window, cx);
                        }
                    }))
            })
            .child(page)
            .children((self.asks.as_ref()).map(|(sign, agent)| self.question(*sign, agent, cx)))
    }
}

#[cfg(test)]
impl Subagents {
    /// The ids in the list, each with how deep it stands.
    pub fn rows(&self, cx: &App) -> Vec<(i64, usize)> {
        self.list.read(cx).rows()
    }

    pub fn cursor(&self, cx: &App) -> Option<ItemId> {
        self.list.read(cx).cursor()
    }

    /// The one that is open.
    pub fn inside(&self) -> Option<Entity<Transcript>> {
        self.steps.last().map(|step| step.inside.clone())
    }

    pub fn counts(&self, cx: &App) -> (bool, bool) {
        (self.clock.runs(), self.list.read(cx).counts())
    }

    /// How often the list was drawn.
    pub fn drawings(&self, cx: &App) -> usize {
        self.list.read(cx).drawings
    }

    /// The row that was drawn as the one that Enter opens.
    pub fn ringed(&self, cx: &App) -> Option<ItemId> {
        self.list.read(cx).ringed
    }
}
