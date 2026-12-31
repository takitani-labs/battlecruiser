use super::{Pane, Showing, now};
use crate::format::running;
use crate::keys::{self, Leaving, NextNeedsYou, context, in_part};
use crate::marks::{Mark, mark};
use crate::store::{CallFailed, Conversation};
use crate::theme::{Themed as _, Width};
use crate::widgets::{Clock, Look, Type as _, action, button, icon, keycap};
use bc_proto::{
    Activity, Ask, Call, Content, PendingState, Place, Reply, RequestId, State, Status, ThreadId,
    Transcript,
};
use gpui::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::InputState;
use std::collections::HashSet;
use std::time::Duration;

pub(super) struct Stopping {
    waiting: HashSet<RequestId>,
    // The daemon only sends pending changes while somebody holds this conversation.
    pub watch: Option<(Entity<Conversation>, Subscription)>,
}

#[derive(Default, PartialEq, Debug)]
enum Line {
    #[default]
    Idle,
    Stopping(i64),
    /// For the person, by this agent.
    Waiting(String, Mark),
    Retry {
        at: i64,
        attempt: u32,
        of: u32,
        why: String,
    },
    Compacting,
    Working(i64, String),
    Background(String),
    Starting(String),
    /// Git writes the files of a new worktree. In a large repository that takes a while.
    Worktree,
    Next(String),
}

fn describe(t: &Transcript, agent: &str, ask: Option<Mark>, next: Option<String>) -> Line {
    let live = &t.live;
    let turn = t.page.turns.last().filter(|t| t.end.is_none());
    match &live.activity {
        Activity::Stopping { since } => Line::Stopping(*since),
        _ if let Some(ask) = ask => Line::Waiting(agent.into(), ask),
        Activity::Retrying {
            at,
            attempt,
            of,
            why,
        } => Line::Retry {
            at: *at,
            attempt: *attempt,
            of: *of,
            why: why.clone(),
        },
        Activity::Compacting => Line::Compacting,
        Activity::Starting => Line::Starting(agent.into()),
        _ if let Some(turn) = turn => {
            let detail = if live
                .pending
                .iter()
                .any(|m| m.state == PendingState::Waiting)
            {
                format!("{agent} reads your message next")
            } else {
                t.page
                    .items
                    .iter()
                    .rev()
                    .take_while(|i| i.id.0 > turn.id.0)
                    .find_map(|i| {
                        if i.status == Status::Running
                            && let Content::Tool(tool) = &i.content
                        {
                            Some(tool.label.clone())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default()
            };
            Line::Working(turn.at, detail)
        }
        _ if !live.background.is_empty() => Line::Background(format!(
            "{} running in the background: {}",
            live.background.len(),
            live.background.join(", ")
        )),
        _ => next.map_or(Line::Idle, Line::Next),
    }
}

impl Line {
    fn text(&self, now: i64) -> String {
        match self {
            Self::Idle => String::new(),
            Self::Stopping(_) => "Stopping".into(),
            Self::Waiting(agent, Mark::Approval) => {
                format!("{agent} is waiting for your approval")
            }
            Self::Waiting(agent, _) => format!("{agent} is waiting for your answer"),
            Self::Retry {
                at,
                attempt,
                of,
                why,
            } => {
                let seconds = at.saturating_sub(now).saturating_add(999) / 1000;
                let when = if *at > now {
                    format!("in {seconds}s")
                } else {
                    "now".into()
                };
                // Not every agent counts them.
                let count = if *of > 0 {
                    format!(", try {attempt} of {of}")
                } else {
                    String::new()
                };
                let why = why.trim().trim_end_matches('.');
                let reason = if why.is_empty() {
                    String::new()
                } else {
                    format!(": {why}")
                };
                format!("Retrying {when}{count}{reason}.")
            }
            Self::Compacting => "Compacting the conversation".into(),
            Self::Working(at, _) => format!("Working for {}", running(now.saturating_sub(*at))),
            Self::Background(names) | Self::Next(names) => names.clone(),
            Self::Starting(agent) => format!("{agent} is starting"),
            Self::Worktree => "Creating the worktree".into(),
        }
    }

    /// What the button says, its key, and whether it ends the agent too.
    fn stop(&self, now: i64, escape: bool) -> Option<(&'static str, Option<&'static str>, bool)> {
        match self {
            Self::Stopping(since) if now.saturating_sub(*since) >= 10_000 => {
                Some(("Force stop", None, true))
            }
            Self::Idle | Self::Stopping(_) | Self::Waiting(..) | Self::Worktree | Self::Next(_) => {
                None
            }
            Self::Background(_) => Some(("Stop", None, true)),
            _ => Some(("Stop", Some(if escape { "Esc" } else { "Ctrl+." }), false)),
        }
    }
}

/// The person pressed it.
pub(super) struct Stop {
    pub force: bool,
}

pub(super) struct StatusLine {
    field: Entity<InputState>,
    card: FocusHandle,
    line: Line,
    /// Escape is for something in the composer first.
    pub taken: bool,
    pub width: f32,
    clock: Clock,
}

impl EventEmitter<Stop> for StatusLine {}

impl StatusLine {
    pub fn new(field: Entity<InputState>, card: FocusHandle) -> Self {
        Self {
            field,
            card,
            clock: Clock::default(),
            line: Line::Idle,
            taken: false,
            width: Width::default().most(),
        }
    }

    pub fn rest(&mut self, cx: &mut Context<Self>) {
        self.clock.set(None, cx);
    }
}

impl Render for StatusLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now();
        let interval = match &self.line {
            Line::Working(..) => Some(1000),
            Line::Retry { at, .. } if *at > now => Some(1000),
            Line::Stopping(since) if now.saturating_sub(*since) < 10_000 => {
                Some(since.saturating_add(10_000).saturating_sub(now).min(10_000) as u64)
            }
            _ => None,
        };
        self.clock.set(interval.map(Duration::from_millis), cx);
        if self.line == Line::Idle {
            return div();
        }
        let waiting = matches!(self.line, Line::Waiting(..));
        // Whoever reads the field is drawn again with its caret, and a question shows no Esc.
        let empty = !waiting
            && !self.taken
            && self.field.focus_handle(cx).is_focused(window)
            && self.field.read(cx).text().len() == 0;
        let p = cx.palette();
        let ticks = matches!(self.line, Line::Working(..) | Line::Retry { .. });
        let sign = match self.line {
            Line::Background(_) => Some(Mark::Background),
            Line::Next(_) => None,
            Line::Waiting(_, ask) => Some(ask),
            _ => Some(Mark::Working),
        };
        let detail = if let Line::Working(_, detail) = &self.line {
            Some(div().cut().text_color(p.text_2).child(detail.clone()))
        } else {
            None
        };
        let leaving = keys::leaving(cx);
        let stop = self.line.stop(now, empty && leaving.is_none());
        let text = match stop {
            Some((_, Some(key), _)) if empty && leaving == Some(Leaving::Nothing) => {
                format!("That Esc stopped nothing. {key} stops.")
            }
            _ => self.line.text(now),
        };
        let stop = stop.map(|(text, key, force)| {
            action(if force { "force-stop" } else { "stop" }, Look::Ghost, cx)
                .px(px(8.))
                .child(icon("bc/stop.svg", 16., p.text_2))
                .child(text)
                .children(key.map(|k| keycap(k, cx)))
                .debug_selector(|| "stop".into())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Stop { force })))
        });
        let away = waiting && !self.card.contains_focused(window, cx);
        // A terminal takes this key.
        let works = !in_part(window, context::TERMINAL);
        let answer = away.then(|| {
            button("answer", "Answer", Look::Ghost, cx)
                .px(px(8.))
                .children(works.then(|| keycap("Ctrl+J", cx)))
                .debug_selector(|| "answer".into())
                .on_click(|_, window, cx| window.dispatch_action(Box::new(NextNeedsYou), cx))
        });
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .justify_center()
            .px(px(16.))
            .child(
                div()
                    .debug_selector(|| format!("status {sign:?}"))
                    .w_full()
                    .max_w(px(self.width))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .t13()
                    .text_color(p.text_2)
                    .pl(px(8.))
                    .children(sign.map(|sign| mark(sign, cx)))
                    .child(
                        div()
                            .map(|d| match self.line {
                                // These are in the words of a service, or name accounts, and some are long.
                                Line::Retry { .. } | Line::Next(_) => {
                                    d.min_w_0().line_clamp(2).text_ellipsis()
                                }
                                _ => d.cut(),
                            })
                            .when(ticks, |d| d.figures())
                            .when(detail.is_some(), |d| d.flex_none())
                            .debug_selector(|| text.clone())
                            .child(text),
                    )
                    .children(detail)
                    .children(stop.or(answer).map(|s| s.ml_auto())),
            )
    }
}

impl Pane {
    pub(super) fn running(&self, cx: &App) -> bool {
        if let Some(t) = self.conversation(cx) {
            return t.page.turns.last().is_some_and(|t| t.end.is_none())
                || !matches!(t.live.activity, Activity::Resting);
        }
        // Before it is loaded: a failed thread can have something in the background too.
        matches!(self.showing, Some(Showing::Thread(id)) if self.store.read(cx).thread(id).is_some_and(|t| t.state != State::Idle))
    }

    /// The status line, while the agent waits for an answer.
    pub fn waiting(&self, cx: &App) -> Option<AnyView> {
        let waits = matches!(self.status.read(cx).line, Line::Waiting(..));
        waits.then(|| self.status.clone().into())
    }

    pub(super) fn sync_status(&self, cx: &mut Context<Self>) {
        let t = self.conversation(cx);
        let removing =
            matches!(self.showing, Some(Showing::Thread(id)) if self.store.read(cx).removing(id));
        let next = if removing {
            Some("Removing the worktree".into())
        } else {
            self.next_message(cx)
        };
        let card = self.current().and_then(|s| s.card.as_ref());
        let ask = card.map(|card| match card.ask {
            Ask::Approval { .. } => Mark::Approval,
            Ask::Questions(_) => Mark::Question,
        });
        let line = match t {
            Some(t) => describe(t, &self.agent(cx), ask, next),
            None if self.makes_worktree(cx) => Line::Worktree,
            None => {
                let all: Vec<_> = self.starts_elsewhere(cx).into_iter().chain(next).collect();
                if all.is_empty() {
                    Line::Idle
                } else {
                    Line::Next(all.join(" "))
                }
            }
        };
        self.status.update(cx, |status, cx| {
            status.line = line;
            if status.line == Line::Idle {
                status.rest(cx);
            }
            cx.notify();
        });
    }

    pub fn stop_turn(&mut self, cx: &mut Context<Self>) {
        if self.running(cx)
            && !self
                .conversation(cx)
                .is_some_and(|t| matches!(t.live.activity, Activity::Stopping { .. }))
        {
            self.stop(false, cx);
        }
    }

    pub(super) fn stop(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.read_only(cx) {
            return;
        }
        let Some(Showing::Thread(thread)) = self.showing else {
            return;
        };
        let place = Place::Thread(thread);
        let local = self.local.entry(place).or_default();
        local.draft.hold = None;
        cx.notify();
        // With those that an earlier stop has not brought back yet.
        let mut waiting = local
            .stopping
            .take()
            .map_or_else(HashSet::new, |s| s.waiting);
        waiting.extend(local.draft.sending());
        waiting.extend(
            self.conversation(cx)
                .into_iter()
                .flat_map(|t| &t.live.pending)
                .filter(|p| p.state == PendingState::Waiting)
                .map(|p| p.request),
        );
        if !waiting.is_empty() {
            self.local.entry(place).or_default().stopping = Some(Stopping {
                waiting,
                watch: None,
            });
        }
        let reply = self.call(Call::Stop { thread, force }, cx);
        cx.spawn(async move |this, cx| {
            if let Err(error) = reply.await {
                let _ = this.update(cx, |this, cx| {
                    let local = this.local.entry(place).or_default();
                    local.stopping = None;
                    local.draft.error = Some(error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn recover_pending(
        &mut self,
        open: &Entity<Conversation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = open.read(cx).thread();
        let place = Place::Thread(thread);
        let Some(local) = self.local.get_mut(&place) else {
            return;
        };
        let Some(stop) = &mut local.stopping else {
            return;
        };
        let Some(t) = open.read(cx).transcript() else {
            return;
        };
        // The agent names them one by one. They return together, in the order in which they were sent.
        let mut unread = Vec::new();
        let mut sending = local.draft.sending().filter(|id| stop.waiting.contains(id));
        for p in &t.live.pending {
            sending = sending.filter(|id| *id != p.request);
            if stop.waiting.contains(&p.request) {
                match p.state {
                    PendingState::Waiting => return,
                    PendingState::NotSent => unread.push((p.request, p.prompt.clone())),
                    PendingState::Unsure => {}
                }
            }
        }
        if sending.is_some() {
            return;
        }
        local.stopping = None;
        self.take_back(thread, unread, window, cx);
    }

    pub(super) fn take_back(
        &mut self,
        thread: ThreadId,
        messages: Vec<(RequestId, bc_proto::Prompt)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut calls = Vec::new();
        for (request, text) in messages {
            // A second press waits for the answer to the first.
            if self.asked_back.insert(request) {
                let reply = self.call(Call::TakeBack { thread, request }, cx);
                calls.push((request, text, reply));
            }
        }
        if calls.is_empty() {
            return;
        }
        let answers = async move {
            let mut answers = Vec::new();
            for (request, text, reply) in calls {
                let back = matches!(reply.await, Ok(Reply::Done) | Err(CallFailed::Unanswered));
                answers.push((request, back.then_some(text)));
            }
            answers
        };
        self.when_back(answers, window, cx, move |this, answers, window, cx| {
            let mut prompt = bc_proto::Prompt::default();
            for (request, text) in answers {
                this.asked_back.remove(&request);
                if let Some(next) = text {
                    prompt = super::message::combine(&prompt, &next);
                }
            }
            let place = Place::Thread(thread);
            this.return_prompt(place, &prompt, window, cx);
            // The person may have gone on with something else.
            let waits = this.transcript.read(cx).is_focused(window);
            if waits && !prompt.is_empty() && this.place() == Some(place) {
                this.focus_composer(window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests;
