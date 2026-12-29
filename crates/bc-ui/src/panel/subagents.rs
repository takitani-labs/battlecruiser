//! What works for the thread besides its agent, or did: all of it, and one at a time. Subagents have one tab, and what
//! an agent left running has another.

mod list;
mod tree;

use super::listed::{Listed, There};
use super::{About, Says, Tab, View, make};
use crate::format::{count, now};
use crate::keys;
use crate::previews::{FEW, Previews};
use crate::store::{Conversation, ConversationEvent, Loaded, Store, StoreEvent};
use crate::subagent::{merged, state_of, typed};
use crate::theme::{HEIGHT, Themed as _};
use crate::transcript::{Transcript, TranscriptEvent};
use crate::widgets::{Clock, Look, Move, Type as _, action, icon};
use bc_proto::{ItemId, Status, Subagent};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::tooltip::Tooltip;
use list::List;
use std::time::Duration;

fn title(entry: &Subagent, cx: &App) -> AnyElement {
    let title = SharedString::from(entry.title.clone());
    if entry
        .work
        .as_ref()
        .is_some_and(|work| work.command == entry.title)
    {
        crate::transcript::command(title, cx.palette()).into_any_element()
    } else {
        title.into_any_element()
    }
}

pub const ABOUT: About = About {
    feature: Some(bc_proto::Feature::Subagents),
    tab: Tab::Subagents,
    name: "Subagents",
    icon: "bc/branches.svg",
    key: "Ctrl+Shift+S",
    says: |thread, store| Of::Agents.says(thread, store),
    make: make::<Subagents>,
};

pub const BACKGROUND: About = About {
    feature: Some(bc_proto::Feature::Background),
    tab: Tab::Background,
    name: "Background",
    icon: "bc/background.svg",
    key: "Ctrl+Shift+B",
    says: |thread, store| Of::Work.says(thread, store),
    make: |thread, store, window, cx| {
        Box::new(cx.new(|cx| Subagents::with(Of::Work, thread, store, window, cx)))
    },
};

/// What a tab has of the list of its thread.
#[derive(Clone, Copy)]
enum Of {
    Agents,
    Work,
}

impl Of {
    fn has(self, s: &Subagent) -> bool {
        matches!(self, Self::Work) == s.work.is_some()
    }

    fn all(self, all: &[Subagent]) -> impl Iterator<Item = &Subagent> {
        all.iter().filter(move |s| self.has(s))
    }

    /// How many run. A bare count of those that are over would look as if they did.
    fn says(self, thread: &Conversation, store: &Store) -> Says {
        let list = thread.transcript().map_or(&[][..], |t| &t.subagents);
        let all = match self {
            Self::Agents => merged(thread.thread(), list, store),
            Self::Work => std::borrow::Cow::Borrowed(list),
        };
        let running = |s: &&Subagent| s.status == Status::Running;
        match (self, self.all(&all).filter(running).count()) {
            (Self::Agents, 0) if self.all(&all).next().is_some() => Says::Quiet,
            (_, 0) => Says::Nothing,
            (_, running) => Says::Text(format!("{} running", count(running as u64)).into()),
        }
    }
}

pub struct Subagents {
    thread: Entity<Conversation>,
    store: Entity<Store>,
    of: Of,
    focus: FocusHandle,
    listening: Option<Subscription>,
    threads: Option<Subscription>,
    there: There,
    /// Until loading takes long enough for a word.
    wait: Option<Task<()>>,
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

impl View for Subagents {
    const CACHED: bool = false;

    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with(Of::Agents, thread, store, window, cx)
    }

    fn shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        let thread = self.thread.clone();
        self.listening = shown.then(|| {
            cx.subscribe_in(&thread, window, |this, _, event, window, cx| match event {
                ConversationEvent::Appended(_) | ConversationEvent::Prepended { .. } => {}
                _ => this.look(window, cx),
            })
        });
        let store = self.store.clone();
        self.threads = (shown && matches!(self.of, Of::Agents)).then(|| {
            cx.subscribe_in(&store, window, |this, _, event, window, cx| {
                if matches!(event, StoreEvent::Threads) {
                    this.look(window, cx);
                }
            })
        });
        self.wait = None;
        self.clock.set(None, cx);
        self.top(shown, cx);
        if shown {
            self.look(window, cx);
        }
    }

    fn copy_selected(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let step = self.steps.last();
        step.is_some_and(|step| {
            step.inside
                .update(cx, |inside, cx| inside.copy_selected(cx))
        })
    }

    /// In the list that is what the filter does.
    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.steps.last().filter(|step| !step.gone) {
            Some(step) => step
                .inside
                .update(cx, |inside, cx| inside.find(false, window, cx)),
            None => self.focus_handle(cx).focus(window, cx),
        }
    }
}

impl Subagents {
    fn with(
        of: Of,
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let field = filter.focus_handle(cx);
        let list = cx.new(|_| List::new(of, thread.clone(), store.clone(), focus.clone(), field));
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
            of,
            focus,
            listening: None,
            threads: None,
            there: There::Loading,
            wait: None,
            list,
            filter,
            steps: vec![],
            clock: Clock::default(),
            _subscriptions: subscriptions,
        }
    }

    fn has_list(&self, cx: &App) -> bool {
        matches!(self.of, Of::Work) || self.store.read(cx).has(bc_proto::Feature::Subagents)
    }

    /// Puts what shows into sight, or takes it out of it.
    fn top(&self, shown: bool, cx: &mut Context<Self>) {
        let Some(step) = self.steps.last() else {
            if self.has_list(cx) {
                self.list.update(cx, |list, cx| list.shown(shown, cx));
            }
            return;
        };
        step.inside.update(cx, |inside, cx| match shown {
            true => inside.show_inside(&step.entry, &self.thread, cx),
            false => inside.let_go(cx),
        });
    }

    /// Brings what this view keeps of the thread up to date.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx);
        let thread_id = thread.thread();
        let store = self.store.read(cx);
        let all = thread.transcript().map(|t| match self.of {
            Of::Agents => merged(thread_id, &t.subagents, store),
            Of::Work => std::borrow::Cow::Borrowed(t.subagents.as_slice()),
        });
        let there = match thread.loaded() {
            Loaded::Not => There::Loading,
            Loaded::Failed(error) => There::Failed(error.message.clone()),
            Loaded::Ready(_)
                if all
                    .as_deref()
                    .is_none_or(|all| self.of.all(all).next().is_none()) =>
            {
                There::Nothing
            }
            Loaded::Ready(_) => There::Some,
        };
        let mut other = self.there != there;
        let mut changed = false;
        if let Some(all) = all.as_deref() {
            let mut parent_subagents: Option<Vec<Subagent>> = None;
            for step in &mut self.steps {
                let entry = Subagent::find(all, step.entry.id).or_else(|| {
                    parent_subagents
                        .as_deref()
                        .and_then(|list| Subagent::find(list, step.entry.id))
                });
                other |= step.gone != entry.is_none();
                step.gone = entry.is_none();
                if let Some(entry) = entry.filter(|entry| **entry != step.entry) {
                    changed = true;
                    step.entry = entry.clone();
                }
                if step.entry.opened.is_some() {
                    parent_subagents = Some(step.inside.read(cx).subagents(cx).to_vec());
                }
            }
        }
        self.there = there;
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

    /// Shows the full list of subagents.
    pub fn show_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.back_to(0, window, cx);
    }

    /// From the conversation, whatever was open before.
    pub fn open(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        if self.steps.last().is_none_or(|step| step.entry.id != id) {
            self.back_to(0, window, cx);
            self.step_into(id, window, cx);
        }
    }

    pub fn reveal(&mut self, subagent: ItemId, item: ItemId, cx: &mut Context<Self>) {
        if let Some(step) = self.steps.last()
            && step.entry.id == subagent
        {
            step.inside.update(cx, |inside, cx| inside.reveal(item, cx));
        }
    }

    fn step_into(&mut self, id: ItemId, window: &mut Window, cx: &mut Context<Self>) {
        let entry = {
            let thread = self.thread.read(cx);
            let store = self.store.read(cx);
            let from_thread = thread.transcript().and_then(|t| {
                let all = merged(thread.thread(), &t.subagents, store);
                Subagent::find(&all, id).cloned()
            });
            from_thread.or_else(|| {
                self.steps.last().and_then(|step| {
                    Subagent::find(step.inside.read(cx).subagents(cx), id).cloned()
                })
            })
        };
        let Some(entry) = entry else {
            return;
        };
        if self.steps.is_empty() {
            self.list.update(cx, |list, cx| list.select(id, cx));
        }
        self.top(false, cx);
        let store = self.store.clone();
        let inside = cx.new(|cx| {
            let previews = cx.new(|cx| Previews::new(store.clone(), FEW, window, cx));
            Transcript::new(store, previews, window, cx)
        });
        let events = cx.subscribe_in(&inside, window, |this, _, event, window, cx| match event {
            TranscriptEvent::Subagent(id) => this.step_into(*id, window, cx),
            TranscriptEvent::Picture(item, index) => {
                window.dispatch_action(Box::new(keys::ShowPicture(*item, *index)), cx);
            }
            TranscriptEvent::File(named) => {
                window.dispatch_action(
                    Box::new(keys::OpenFile(
                        named.clone(),
                        crate::transcript::Wish::Open,
                        None,
                    )),
                    cx,
                );
            }
            // Nobody writes to a subagent, and it runs on the account of its thread.
            TranscriptEvent::Leave
            | TranscriptEvent::PickAccount
            | TranscriptEvent::SignIn(_)
            | TranscriptEvent::TakeBack(_)
            | TranscriptEvent::Pending(..) => {}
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

    /// After a step. Out of sight it waits for `shown`.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listening.is_none() {
            return;
        }
        self.clock.set(None, cx);
        self.top(true, cx);
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.steps.len() == 1 && !self.has_list(cx) {
            cx.propagate();
        } else if let Some(before) = self.steps.len().checked_sub(1) {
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
                .when(steps > 0, |d| d.flex_shrink(50.).min_w(px(40.)))
                .child(div().cut().child(name))
        };
        let into = || icon("icons/chevron-right.svg", 14., p.text_3).mx(px(4.));
        let before = self.steps.iter().rev().skip(1).rev().enumerate();
        let before = before.flat_map(|(i, step)| {
            let name = step.entry.title.clone().into();
            [
                back(i + 1, name).into_any_element(),
                into().into_any_element(),
            ]
        });
        let command = typed(&step.entry);
        // A letter of each step and a word of the last one. Without room for that beside it, the state goes below.
        let least = px(96. + 62. * self.steps.len() as f32);
        let path = div()
            .h(px(HEIGHT + 8.))
            .flex_1()
            .min_w(least)
            .flex()
            .items_center()
            .when(self.has_list(cx), |d| {
                d.child(back(0, "All".into())).child(into())
            })
            .children(before)
            .child(
                div()
                    .debug_selector(|| "here".into())
                    .when(command.is_none(), |d| d.flex_auto())
                    .cut()
                    .px(px(8.))
                    .t13()
                    .bold()
                    .child(title(&step.entry, cx)),
            )
            .children(command.map(|command| {
                let line = div().flex_1().cut().mono().text_color(p.text_3);
                line.child(crate::transcript::command(command.into(), p))
            }));
        let store = self.store.read(cx);
        let state = (!step.gone).then(|| state_of(&step.entry, Some(store), now(), cx));
        let open_thread = step.entry.opened.filter(|_| !step.gone).map(|child| {
            action("open-delegated-thread", Look::Ghost, cx)
                .debug_selector(|| "open thread".into())
                .px(px(6.))
                .ml(px(6.))
                .child(icon("icons/external-link.svg", 14., p.text_2))
                .tooltip(|window, cx| Tooltip::new("Open thread").build(window, cx))
                .on_click(move |_, window, cx| {
                    window.dispatch_action(Box::new(keys::OpenThread(child)), cx);
                })
        });
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .pl(px(8.))
            .pr(px(16.))
            .border_b_1()
            .border_color(p.line)
            .child(path)
            .children(state.map(|state| {
                let line = div().h(px(24.)).my(px(8.)).ml_auto();
                line.flex()
                    .items_center()
                    .children(state)
                    .children(open_thread)
            }))
    }

    fn all(&self, window: &Window, cx: &Context<Self>) -> Div {
        let (nothing, no_one) = match self.of {
            Of::Agents => (
                "The agent works alone so far. When it starts a subagent, you can follow that here.",
                "No subagent",
            ),
            Of::Work => (
                "Nothing runs in the background. When the agent leaves a command running, you can follow that here.",
                "Nothing",
            ),
        };
        let listed = Listed {
            there: &self.there,
            waits: self.wait.is_some(),
            nothing,
            no_one,
            filter: &self.filter,
            count: self.list.read(cx).count(),
            list: self.list.clone().into(),
        };
        listed.draw(window, cx)
    }

    fn one(&self, step: &Step, cx: &Context<Self>) -> Div {
        let page = div().flex_1().min_h_0().flex().flex_col();
        let page = page.child(self.way(step, cx));
        if step.gone {
            let p = cx.palette();
            let words = match step.entry.work {
                None => "The agent took this back, so nothing is left of it.",
                Some(_) => {
                    "This is not listed any more. An agent that works in it is under Subagents."
                }
            };
            return page.child(
                div()
                    .debug_selector(|| "gone".into())
                    .px(px(20.))
                    .pt(px(16.))
                    .t13()
                    .text_color(p.text_2)
                    .child(words),
            );
        }
        page.child(div().flex_1().min_h_0().child(
            AnyView::from(step.inside.clone()).cached(StyleRefinement::default().size_full()),
        ))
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
                d.on_action(cx.listener(|s, _: &keys::Up, _, cx| s.go(Move::Up, cx)))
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
