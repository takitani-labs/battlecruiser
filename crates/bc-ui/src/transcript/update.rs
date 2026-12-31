use super::body::{Body, is_tail};
use super::document::{Checkpoint, Document};
use super::find::Place;
use super::rows::{Key, Kind, PartId, Row, markdown_rows, missing, thinking_detail};
use super::subagents::agent;
use super::{Transcript, now};
use crate::code::Language;
use crate::store::{CallFailed, ConversationEvent};
use bc_proto::{Call, Content, Format, Item, ItemId, Page, Part, Reply, Status, ToolKind};
use gpui::{AppContext as _, Context, ListOffset};
use std::collections::HashMap;
use std::ops::Range;

pub(super) fn item(page: &Page, id: ItemId) -> Option<&Item> {
    let i = page.items.binary_search_by_key(&id, |i| i.id).ok()?;
    page.items.get(i)
}

impl Transcript {
    pub(super) fn changed(&mut self, event: &ConversationEvent, cx: &mut Context<Self>) {
        let Some(open) = self.conversation().cloned() else {
            return;
        };
        let Some(data) = open.read(cx).transcript() else {
            self.list.splice(0..self.rows.len(), 0);
            self.rows.clear();
            self.rail.clear(cx);
            self.cursor = None;
            self.seeing = None;
            cx.notify();
            return;
        };
        let page = &data.page;
        match event {
            ConversationEvent::Appended(append) => {
                if let Some(item) = item(page, append.item) {
                    self.parse(item, true, cx);
                    cx.notify();
                }
                return;
            }
            ConversationEvent::Subagents(news) => return self.subagents_changed(news, cx),
            ConversationEvent::Albums | ConversationEvent::Unsent(_) => return,
            // A subagent is one turn, whose rows belong together over all of its pages.
            ConversationEvent::Prepended { turns: 0, items }
                if page.items.first().is_some_and(|i| i.turn.is_some()) =>
            {
                for item in &page.items[..(*items).min(page.items.len())] {
                    self.parse(item, false, cx);
                }
                self.model
                    .protect(page, &self.rows, self.list.is_following_tail());
                self.rebuild(cx);
                self.finish_seeking_older_prompt(cx);
                return;
            }
            ConversationEvent::Prepended { turns, items } => {
                let first = page
                    .turns
                    .get(*turns)
                    .map(|t| t.id.0)
                    .into_iter()
                    .chain(page.items.get(*items).map(|i| i.id.0))
                    .min()
                    .unwrap_or(i64::MAX);
                let older = &page.items[..(*items).min(page.items.len())];
                for item in older {
                    self.parse(item, false, cx);
                }
                self.model.accounts(page);
                let turns = (*turns).min(page.turns.len());
                let rows = self.model.page(page, 0..turns, 0..older.len(), now());
                let rows = self.with_subagents(rows, cx);
                let end = self.rows.partition_point(|row| row.before(first));
                self.replace(0..end, rows);
                // It may go on with what the agent did by itself in the one before.
                if let Some(turn) = page.turns.get(turns).filter(|turn| turn.by_agent) {
                    self.build(Some(turn.id), cx);
                }
                self.finish_seeking_older_prompt(cx);
                cx.notify();
                return;
            }
            ConversationEvent::Reset => {
                self.loading = None;
                self.parsing.clear();
                self.model
                    .documents
                    .retain(|id, _| item(page, *id).is_some());
                self.model.alone = self.within.is_some() && page.turns.is_empty();
                let agents = self.subagents(cx);
                self.model.open.retain(|key| match *key {
                    Key::Work(id) => page.turns.iter().any(|t| t.id == id),
                    Key::Call(id) => item(page, id).is_some() && agent(agents, id).is_none(),
                    Key::Group(id) | Key::Thinking(id) | Key::Message(id, _) => {
                        item(page, id).is_some()
                    }
                    Key::Pending(id, _) => data.live.pending.iter().any(|p| p.request == id),
                    Key::More((id, n), _) => item(page, id)
                        .and_then(|i| i.parts.get(n as usize))
                        .is_some(),
                    _ => false,
                });
                if self.model.alone {
                    let calls = page.items.iter().map(|item| Key::Call(item.id));
                    self.model.open.extend(calls);
                }
                for item in &page.items {
                    self.parse(item, false, cx);
                }
            }
            ConversationEvent::Changed(change) => {
                for id in change
                    .removed
                    .iter()
                    .copied()
                    .chain(change.items.iter().map(|i| i.id))
                {
                    self.parsing.remove(&id);
                    if let Some(item) = item(page, id) {
                        self.parse(item, false, cx);
                    } else {
                        self.model.documents.remove(&id);
                    }
                }
            }
        }
        self.model
            .protect(page, &self.rows, self.list.is_following_tail());
        self.model.accounts(page);
        let mut again = vec![];
        self.model.bodies.retain(|&(id, n), (part, result)| {
            let Some(item) = item(page, id) else {
                return false;
            };
            let Some(now) = item.parts.get(n as usize).filter(|now| *now == part) else {
                // What it printed so far stays until its end is in sight again.
                let output = |part: &Part| part.format == Format::Output;
                let stays = is_tail(part) || output(part) && item.status != Status::Running;
                return stays && item.parts.get(n as usize).is_some_and(output);
            };
            // An answer marks a choice, and the text keeps its length.
            let question =
                matches!(&item.content, Content::Tool(t) if t.kind == ToolKind::Question);
            let is_lost =
                |body: &Body| body.gone && body.lines == 0 && item.status != Status::Running;
            let failed = match result {
                Some(Ok(body)) => is_lost(body),
                Some(Err(_)) => true,
                None => false,
            };
            let old = match event {
                ConversationEvent::Reset => question || failed,
                // The daemon may have kept it meanwhile.
                ConversationEvent::Changed(change) => {
                    (question || failed && now.bytes == 0)
                        && change.items.iter().any(|i| i.id == id)
                }
                _ => false,
            };
            let open = self.model.open.contains(&Key::Call(id));
            if old && open {
                again.push(((id, n), now.clone()));
            }
            !old || open
        });
        let top = self.list.logical_scroll_top();
        let anchor = self.rows.get(top.item_ix).map(|r| r.key);
        let from = match event {
            ConversationEvent::Changed(change) if change.removed.is_empty() => {
                let last = page.turns.last().map(|t| t.id);
                if change.items.iter().all(|i| i.turn == last)
                    && change.turns.iter().all(|t| Some(t.id) == last)
                {
                    // Adding a turn can remove the buttons on the preceding failure.
                    page.turns
                        .iter()
                        .rev()
                        .nth(usize::from(!change.turns.is_empty()))
                        .map(|t| t.id)
                } else {
                    None
                }
            }
            _ => None,
        };
        let waiting: Vec<_> = self
            .model
            .open
            .iter()
            .filter_map(|k| match *k {
                Key::Call(id) => Some(id),
                _ => None,
            })
            .collect();
        for (id, part) in again {
            self.request_part(id, part, cx);
        }
        for id in waiting {
            self.fetch(id, false, cx);
        }
        self.build(from, cx);
        self.finish_seeking_older_prompt(cx);
        cx.notify();
        if matches!(event, ConversationEvent::Reset) && !self.list.is_following_tail() {
            if let Some(item_ix) = anchor.and_then(|key| self.index(key)) {
                self.list.scroll_to(ListOffset { item_ix, ..top });
            } else if self.code.is_none() {
                self.begin(cx);
            }
        }
    }

    fn parse(&mut self, current: &Item, append: bool, cx: &Context<Self>) {
        let id = current.id;
        let (Content::Text(text) | Content::Thinking(text)) = &current.content else {
            self.model.documents.remove(&id);
            return;
        };
        if self.parsing.contains_key(&id) {
            return;
        }
        let thinking = matches!(current.content, Content::Thinking(_));
        let mut start = Checkpoint::default();
        if append && let Some(doc) = self.model.documents.get(&id) {
            if doc.bytes == text.len() {
                return;
            }
            start = doc.start(text);
        }
        let is_file = self.document;
        let code = self.code;
        let parse = move |tail: &str| match code {
            Some(language) => Document::code(tail, language),
            None if is_file => Document::file(tail),
            None => Document::parse(tail, start),
        };
        let tail = &text[start.byte..];
        if tail.len() <= 8192 {
            let doc = parse(tail);
            if append {
                self.apply_tail(id, thinking, start, doc, cx);
            } else {
                self.model.documents.insert(id, doc);
            }
            return;
        }
        let tail = tail.to_owned();
        let parse = cx.background_spawn(async move { parse(&tail) });
        let finish = cx.spawn(async move |view, cx| {
            let doc = parse.await;
            let _ = view.update(cx, |this, cx| {
                this.parsing.remove(&id);
                this.apply_tail(id, thinking, start, doc, cx);
                cx.notify();
                // Apply each finished parse before catching up with deltas that arrived during it.
                if let Some(open) = this.conversation()
                    && let Some(data) = open.read(cx).transcript()
                    && let Some(latest) = item(&data.page, id)
                {
                    this.parse(latest, true, cx);
                }
            });
        });
        self.parsing.insert(id, finish);
    }

    fn apply_tail(
        &mut self,
        id: ItemId,
        thinking: bool,
        start: Checkpoint,
        tail: Document,
        cx: &Context<Self>,
    ) {
        self.look_at([id.into()]);
        let doc = self.model.documents.entry(id).or_default();
        let old = doc.rows.len();
        doc.replace(start, tail);
        let Some(data) = self
            .open
            .as_ref()
            .and_then(|(open, _)| open.read(cx).transcript())
        else {
            return;
        };
        let Some(current) = item(&data.page, id) else {
            return;
        };
        if old > 0
            && thinking
            && let Content::Thinking(s) = &current.content
        {
            let header = Key::Thinking(id);
            if let Some(row) = self.rows.iter_mut().rev().find(|r| r.key == header)
                && let Kind::Fold { detail, .. } = &mut row.kind
            {
                *detail = thinking_detail(s);
            }
            if !self.model.open.contains(&header) {
                return;
            }
        }
        if old > 0
            && let Some(last) = self
                .rows
                .iter()
                .rposition(|r| r.key == Key::Answer(id, old - 1))
            && let Some(first) = (last + 1).checked_sub(old)
        {
            let next = markdown_rows(id, thinking, start.row, &doc.rows[start.row..]).collect();
            self.replace(first + start.row..last + 1, next);
        } else {
            self.model
                .protect(&data.page, &self.rows, self.list.is_following_tail());
            self.build(current.turn, cx);
        }
    }

    pub(super) fn build(&mut self, from: Option<bc_proto::TurnId>, cx: &Context<Self>) {
        let Some(open) = self.conversation().map(|open| open.read(cx)) else {
            return;
        };
        let Some(data) = open.transcript() else {
            return;
        };
        let page = &data.page;
        let (start, turn, first) = from.map_or((0, 0, 0), |id| {
            (
                self.rows.partition_point(|r| r.before(id.0)),
                page.turns.partition_point(|t| t.id < id),
                page.items.partition_point(|i| i.id.0 < id.0),
            )
        });
        let turns = turn..page.turns.len();
        let items = first..page.items.len();
        self.model.sessions.clone_from(&data.live.sessions);
        let rows = self.model.page(page, turns, items, now());
        let mut rows = self.with_subagents(rows, cx);
        self.model.pending(data, false, &mut rows);
        if start == 0
            && let Some(why) = open.missing()
        {
            rows.insert(0, missing(why));
        }
        self.replace(start..self.rows.len(), rows);
    }

    pub(super) fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.build(None, cx);
        cx.notify();
    }

    pub(super) fn replace(&mut self, range: Range<usize>, next: Vec<Row>) {
        let old = &self.rows[range.clone()];
        let pre = old.iter().zip(&next).take_while(|(a, b)| a == b).count();
        let post = old[pre..]
            .iter()
            .rev()
            .zip(next[pre..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if pre == old.len() && pre == next.len() {
            return;
        }
        let old = &old[pre..old.len() - post];
        let new = &next[pre..next.len() - post];
        if let Some(key) = self.cursor
            && old.iter().any(|r| r.key == key)
            && !new.iter().any(|r| r.key == key)
        {
            self.cursor = None;
        }
        let mut places = vec![];
        if self.find.is_some() {
            places.extend(old.iter().chain(new).filter_map(|row| Place::of(row.key)));
            places.dedup();
        }
        let first = self.rows.first().map(|row| row.key);
        let offset = range.start + pre;
        let mut before = 0;
        let mut after = 0;
        let mut changed: Vec<Range<usize>> = Vec::new();
        if !old.is_empty() && !new.is_empty() {
            let positions: HashMap<_, _> =
                old.iter().enumerate().map(|(i, r)| (r.key, i)).collect();
            for (i, row) in new.iter().enumerate() {
                if let Some(&j) = positions.get(&row.key)
                    && j >= before
                {
                    if before != j || after != i {
                        self.list
                            .splice(offset + after..offset + after + (j - before), i - after);
                    }
                    if old[j] != *row {
                        let ix = offset + i;
                        if let Some(last) = changed.last_mut()
                            && last.end == ix
                        {
                            last.end += 1;
                        } else {
                            changed.push(ix..ix + 1);
                        }
                    }
                    before = j + 1;
                    after = i + 1;
                }
            }
        }
        if before != old.len() || after != new.len() {
            self.list.splice(
                offset + after..offset + after + (old.len() - before),
                new.len() - after,
            );
        }
        for range in changed {
            self.list.remeasure_items(range);
        }
        let opening = self.document && self.rows.is_empty();
        let len = new.len();
        self.rail.note_replace(offset, old, new);
        self.rows.splice(
            offset..offset + old.len(),
            next.into_iter().skip(pre).take(len),
        );
        // The list takes what comes into an empty one for something above its end.
        if opening {
            self.file_start();
        }
        if self.find.is_some() {
            self.look_at(places);
            // Nothing makes room for the bar in it any more.
            if let Some(ix) = first.and_then(|key| self.index(key)).filter(|ix| *ix > 0) {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
    }

    pub(super) fn fetch(&mut self, id: ItemId, retry: bool, cx: &mut Context<Self>) {
        let Some(open) = self.conversation() else {
            return;
        };
        let Some(data) = open.read(cx).transcript() else {
            return;
        };
        let Some(call) = item(&data.page, id) else {
            return;
        };
        let prints = call.prints().map(|(i, _)| i);
        let parts: Vec<_> = (0..)
            .zip(&call.parts)
            .filter(|(i, part)| Some(*i) != prints && part.picture.is_none())
            .filter_map(|(i, part)| {
                let key = (id, i);
                self.model
                    .bodies
                    .get(&key)
                    .is_none_or(|(_, result)| retry && matches!(result, Some(Err(_))))
                    .then(|| (key, part.clone()))
            })
            .collect();
        for (id, part) in parts {
            self.request_part(id, part, cx);
        }
    }

    pub(super) fn request_part(&mut self, id: PartId, part: Part, cx: &mut Context<Self>) {
        let language = self
            .conversation()
            .and_then(|open| open.read(cx).transcript())
            .and_then(|data| item(&data.page, id.0))
            .and_then(|item| match &item.content {
                Content::Tool(tool) => Some(Language::file(&tool.label)),
                _ => None,
            })
            .unwrap_or_default();
        let call = Call::Body {
            item: id.0,
            part: id.1,
        };
        let reply = self.store.update(cx, |store, _| store.call(call));
        let (stored, text) = (self.model.bodies.entry(id)).or_insert_with(|| (part.clone(), None));
        stored.clone_from(&part);
        // An old text stays until the new one is here, so that nothing on the screen moves.
        if matches!(text, Some(Err(_))) {
            *text = None;
        }
        let opened = self.opened.filter(|o| o.line == Key::Call(id.0));
        cx.spawn(async move |view, cx| {
            let mut result = match reply.await {
                Ok(Reply::Body(text)) => {
                    let (format, before) = (part.format, part.before);
                    let tail = is_tail(&part);
                    let body = cx.background_spawn(async move {
                        match tail {
                            true => Body::tail(text, before),
                            false => Body::read(format, text, language),
                        }
                    });
                    Ok(body.await)
                }
                Err(CallFailed::Refused(error)) => Err(error.message),
                _ => Err("This output is not available.".into()),
            };
            let _ = view.update(cx, |this, cx| {
                if let Some((stored, slot)) = this.model.bodies.get_mut(&id)
                    && *stored == part
                {
                    if let (Ok(new), Some(Ok(old))) = (&mut result, &*slot) {
                        new.go_on_from(old);
                    }
                    *slot = Some(result);
                    if this.model.open.contains(&Key::Call(id.0)) {
                        if opened.is_some() {
                            // The line that the person clicked stays where it is.
                            this.list.scroll_to(this.list.logical_scroll_top());
                            this.opened = opened;
                        }
                        let was_last = this.is_marked_last();
                        this.rebuild(cx);
                        if was_last {
                            this.cursor = this.last_line();
                        }
                    }
                }
            });
        })
        .detach();
    }
}
