//! The calls that are subagents, and a transcript that is one.

use super::Transcript;
use super::rows::{Key, Kind, Row};
use crate::store::{Conversation, ConversationEvent, Loaded};
use bc_proto::{Activity, ItemId, Subagent, Subagents};
use gpui::{App, Context, Entity, FocusHandle, Focusable};
use std::collections::HashSet;

pub(super) enum Inside {
    Delegated,
    Subagent { outside: Option<String> },
}

/// The call when it is a subagent. Other work unfolds where it stands.
pub(super) fn agent(all: &[Subagent], id: ItemId) -> Option<&Subagent> {
    Subagent::find(all, id).filter(|s| s.work.is_none())
}

impl Transcript {
    /// What a subagent of `thread` does, or what other work of it prints. After `let_go` it comes back to the same place.
    pub fn show_inside(
        &mut self,
        entry: &Subagent,
        thread: &Entity<Conversation>,
        cx: &mut Context<Self>,
    ) {
        self.inside = Some(if entry.opened.is_some() {
            Inside::Delegated
        } else {
            Inside::Subagent {
                outside: entry.engine.clone(),
            }
        });
        self.within = entry.opened.is_none().then(|| {
            let changed = cx.subscribe(thread, |this, _, event, cx| match event {
                ConversationEvent::Subagents(news) => {
                    this.subagents_changed(news, cx);
                    this.look_again(event, cx);
                }
                ConversationEvent::Reset => this.rebuild(cx),
                _ => {}
            });
            (thread.clone(), changed)
        });
        let id = entry.thread();
        let open = (self.store).update(cx, |store, cx| store.conversation(id, cx));
        if self.rows.is_empty() {
            return self.show(Some(open), cx);
        }
        self.returning = true;
        let here = !matches!(open.read(cx).loaded(), Loaded::Not);
        self.listen(open, cx);
        if here {
            self.heard(&ConversationEvent::Reset, cx);
        }
    }

    /// Out of sight nothing is asked or computed for it. It keeps its rows.
    pub fn let_go(&mut self, cx: &mut Context<Self>) {
        self.rest(cx);
        self.forget_find(cx);
        self.open = None;
        self.within = None;
        self.printing.clear();
        self.parsing.clear();
        self.loading = None;
        self.refresh = None;
    }

    pub(super) fn listen(&mut self, open: Entity<Conversation>, cx: &mut Context<Self>) {
        let changed = cx.subscribe(&open, |this, _, event, cx| this.heard(event, cx));
        self.open = Some((open, changed));
    }

    fn heard(&mut self, event: &ConversationEvent, cx: &mut Context<Self>) {
        if !self.returning {
            self.changed(event, cx);
            self.look_again(event, cx);
            return self.seek(cx);
        }
        if self.behind(cx) {
            if let Some(open) = self.conversation() {
                open.update(cx, |open, cx| open.load_older(cx));
            }
        } else {
            self.returning = false;
            self.changed(&ConversationEvent::Reset, cx);
            self.seek(cx);
        }
    }

    /// The row at the top is older than all that is here again.
    fn behind(&self, cx: &App) -> bool {
        let Some(open) = self.conversation().map(|open| open.read(cx)) else {
            return false;
        };
        let more = open.transcript().and_then(|t| t.page.more);
        let top = self.rows.get(self.list.logical_scroll_top().item_ix);
        open.missing().is_none() && more.zip(top).is_some_and(|(more, top)| top.before(more))
    }

    /// Some models of Codex do not say what they asked an agent, and only a message brings the space above it.
    pub(super) fn begins_without_words(&self, cx: &App) -> bool {
        let whole = |open: &Conversation| open.transcript().is_none_or(|t| t.page.more.is_none());
        let first = self.rows.first().map(|row| &row.kind);
        !matches!(first, None | Some(Kind::Message { .. }))
            && self.conversation().is_some_and(|open| whole(open.read(cx)))
    }

    /// Notice shown when an outside subagent produced no readable session log.
    pub(super) fn empty_outside(&self, cx: &App) -> Option<&'static str> {
        let Some(Inside::Subagent {
            outside: Some(engine),
        }) = &self.inside
        else {
            return None;
        };
        let Loaded::Ready(data) = self.conversation()?.read(cx).loaded() else {
            return None;
        };
        if !data.page.items.is_empty() || data.page.more.is_some() {
            return None;
        }
        if self
            .rows
            .iter()
            .any(|row| !matches!(row.kind, Kind::Footer { .. }))
        {
            return None;
        }
        Some(match (engine.as_str(), &data.live.activity) {
            ("codex" | "claude", Activity::Working) => {
                "No session log yet. If this run does not save sessions (such as --ephemeral), its conversation will not appear here."
            }
            ("codex" | "claude", _) => {
                "No session log was written for this run, so its conversation cannot be shown here."
            }
            _ => {
                "Battlecruiser detects outside runs of this agent, but cannot read its session log to show the conversation here."
            }
        })
    }

    pub(crate) fn subagents<'a>(&self, cx: &'a App) -> &'a [Subagent] {
        let thread = self.within.as_ref().or(self.open.as_ref());
        thread
            .and_then(|(thread, _)| thread.read(cx).transcript())
            .map_or(&[], |t| &t.subagents)
    }

    /// Tells the calls among these rows that are subagents.
    pub(super) fn with_subagents(&self, mut rows: Vec<Row>, cx: &App) -> Vec<Row> {
        let all = self.subagents(cx);
        for row in &mut rows {
            if let (Key::Call(id), Kind::Call { inside, .. }) = (row.key, &mut row.kind) {
                *inside = agent(all, id).cloned().map(Box::new);
            }
        }
        rows
    }

    pub(super) fn subagents_changed(&mut self, news: &Subagents, cx: &mut Context<Self>) {
        let changed = news.changed.iter().filter(|s| s.work.is_none());
        let changed = changed.map(|s| s.id);
        let ids: HashSet<_> = changed.chain(news.removed.iter().copied()).collect();
        let ours = |row: &Row| matches!(row.key, Key::Call(id) if ids.contains(&id));
        let mut unfolded = false;
        for id in &ids {
            unfolded |= self.model.open.remove(&Key::Call(*id));
        }
        // Any call becomes one with the first thing that happens in it. From then on it does not unfold here.
        if unfolded {
            return self.rebuild(cx);
        }
        let seen = self.visible().any(|(row, _)| ours(row));
        let all = self.subagents(cx);
        for (ix, row) in self.rows.iter_mut().enumerate() {
            if let (Key::Call(id), Kind::Call { inside, .. }) = (row.key, &mut row.kind)
                && ids.contains(&id)
            {
                let now = agent(all, id).cloned().map(Box::new);
                if inside.is_some() != now.is_some() {
                    self.list.remeasure_items(ix..ix + 1);
                }
                *inside = now;
            }
        }
        if seen {
            cx.notify();
        }
    }
}

impl Focusable for Transcript {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
