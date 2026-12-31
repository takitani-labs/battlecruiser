use super::document::Shape;
use super::rows::{Key, Kind, Row};
use super::{Opened, Transcript, TranscriptEvent};
use crate::theme::code_line;
use bc_proto::{Content, Format};
use gpui::{Bounds, ClipboardItem, Context, ListOffset, Pixels, Window, px};

impl Transcript {
    pub(super) fn index(&self, key: Key) -> Option<usize> {
        self.rows.iter().rposition(|row| row.key == key)
    }

    /// The rows on screen, from the top.
    pub(super) fn visible(&self) -> impl Iterator<Item = (&Row, Bounds<Pixels>)> {
        let viewport = self.list.viewport_bounds();
        let top = self.list.logical_scroll_top().item_ix;
        let rows = self.rows.iter().enumerate().skip(top);
        rows.map_while(|(i, row)| Some((row, self.list.bounds_for_item(i)?)))
            .take_while(move |(_, bounds)| bounds.top() < viewport.bottom())
            .filter(move |(_, bounds)| bounds.bottom() > viewport.top())
    }

    pub(super) fn visible_cursor(&self, last: bool) -> Option<Key> {
        let bottom = self.list.viewport_bounds().bottom();
        let mut rows = self.visible().filter(|(row, _)| row.actionable());
        let first = rows.next()?;
        // A row that the lower edge cuts counts only when there is no other.
        let mut whole = rows.take_while(|(_, bounds)| bounds.bottom() <= bottom);
        let found = if last { whole.by_ref().last() } else { None };
        Some(found.unwrap_or(first).0.key)
    }

    pub(super) fn home(&mut self, cx: &mut Context<Self>) {
        self.seeking = None;
        self.rail.cancel_seek();
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        self.cursor = self.rows.iter().find(|r| r.actionable()).map(|r| r.key);
        cx.notify();
    }

    pub(super) fn arrow(&mut self, down: bool, cx: &mut Context<Self>) {
        self.seeking = None;
        self.rail.cancel_seek();
        let current = self.cursor.and_then(|key| self.index(key));
        let Some(at) = current else {
            self.cursor = self.visible_cursor(!down);
            cx.notify();
            return;
        };
        let mut items = self.rows.iter().enumerate().filter(|(_, r)| r.actionable());
        let next = if down {
            items.find(|(i, _)| *i > at)
        } else {
            items.rev().find(|(i, _)| *i < at)
        };
        if let Some((i, row)) = next {
            let viewport = self.list.viewport_bounds();
            if let Some(bounds) = self.list.bounds_for_item(i)
                && bounds.top() >= viewport.top()
            {
                if bounds.bottom() > viewport.bottom() {
                    self.list.scroll_by(
                        (bounds.bottom() - viewport.bottom()).min(bounds.top() - viewport.top()),
                    );
                }
            } else {
                self.list.scroll_to(ListOffset {
                    item_ix: i,
                    offset_in_item: px(0.),
                });
            }
            self.cursor = Some(row.key);
        } else if down {
            self.go_to_end(cx);
        } else {
            self.home(cx);
        }
        cx.notify();
    }

    pub(super) fn enter(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.cursor.or_else(|| self.visible_cursor(true)) {
            if let Some(item_ix) = self.index(key)
                && !self.visible().any(|(row, _)| row.key == key)
            {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
            }
            self.activate(key, cx);
        }
    }

    /// One of those that this row shows.
    pub(super) fn open_picture(&self, key: Key, index: usize, cx: &mut Context<Self>) {
        // The first row of a message has the pictures of all of it.
        let holder = match key {
            Key::Pending(request, _) => Key::Pending(request, 0),
            key => key,
        };
        let row = self.index(holder).map(|ix| &self.rows[ix].kind);
        match (key, row) {
            (Key::Message(id, _), _) => cx.emit(TranscriptEvent::Picture(id, index)),
            (Key::Pictures((id, _)), Some(Kind::Pictures(_, first))) => {
                cx.emit(TranscriptEvent::Picture(id, first + index));
            }
            (_, Some(Kind::Message { pictures, .. })) => {
                cx.emit(TranscriptEvent::Pending(pictures.to_vec(), index));
            }
            _ => {}
        }
    }

    pub(super) fn activate(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(ix) = self.index(key) else {
            return;
        };
        let row = &self.rows[ix];
        self.cursor = Some(key);
        let toggle = match (&row.kind, key) {
            (
                Kind::Call {
                    inside: Some(s), ..
                },
                _,
            ) => {
                return cx.emit(TranscriptEvent::Subagent(s.id));
            }
            (Kind::Fold { .. } | Kind::Call { .. }, _) => key,
            (Kind::Message { .. }, Key::Pending(request, _)) => {
                return cx.emit(TranscriptEvent::TakeBack(request));
            }
            (Kind::Message { pictures, .. }, Key::Message(..)) if !pictures.is_empty() => {
                return self.open_picture(key, 0, cx);
            }
            (Kind::Pictures(..), _) => return self.open_picture(key, 0, cx),
            (Kind::Message { lines, .. }, Key::Message(id, _)) if *lines > 8 => Key::Message(id, 0),
            (Kind::More(_), Key::More(id, _)) => Key::More(id, false),
            (
                Kind::Failure {
                    sign_in: Some((account, _)),
                    ..
                },
                _,
            ) => return cx.emit(TranscriptEvent::SignIn(*account)),
            (
                Kind::Failure {
                    command: Some(command),
                    ..
                },
                _,
            ) => return cx.write_to_clipboard(ClipboardItem::new_string(command.to_string())),
            (Kind::Failure { choose: true, .. }, _) => {
                return cx.emit(TranscriptEvent::PickAccount);
            }
            (Kind::Footer { .. }, _) => return self.copy_key(key, cx),
            (_, _)
                if row
                    .segment()
                    .is_some_and(|s| matches!(s.shape, Shape::Code { .. }))
                    || matches!(key, Key::Body(..)) =>
            {
                return self.copy_key(key, cx);
            }
            _ => return,
        };
        self.toggle(toggle, cx);
    }

    pub(super) fn toggle(&mut self, key: Key, cx: &mut Context<Self>) {
        let opening = self.model.open.insert(key);
        if !opening {
            self.model.open.remove(&key);
        }
        if opening {
            // The line that was clicked stays where it is, also at the end of the list.
            self.list.scroll_to(self.list.logical_scroll_top());
            self.opened = self.closed(key);
            if let Key::Call(id) = key {
                self.forget_printed(id, cx);
                self.fetch(id, true, cx);
            }
        }
        let anchor = self.output_anchor(key, opening);
        self.rebuild(cx);
        if let Some((item_ix, offset)) = anchor {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: offset.max(px(0.)),
            });
            self.list.scroll_by(offset.min(px(0.)));
        }
    }

    fn closed(&self, key: Key) -> Option<Opened> {
        use Key::*;
        // A closed fold shows its failed calls, its questions and what the person wrote meanwhile.
        let shown = |row: &&Row| match (key, row.key) {
            (Message(a, _), Message(b, _)) => a == b,
            (Pending(a, _), Pending(b, _)) => a == b,
            (Group(_) | Work(_), Call(_) | Body(..) | More(..) | Hint(_) | Pictures(_)) => true,
            (Work(_), Message(..)) => true,
            _ => false,
        };
        let first = self.index(key)?;
        let below = first + 1;
        let next = below + self.rows[below..].iter().take_while(shown).count();
        let line = match key {
            Message(..) | Pending(..) => next - 1,
            _ => first,
        };
        let bounds = self.list.bounds_for_item(line);
        Some(Opened {
            line: self.rows[line].key,
            height: bounds.map_or(px(0.), |b| b.size.height),
            next: self.rows.get(next).map(|row| row.key),
        })
    }

    /// A line at the lower edge goes up as far as the first lines below it need.
    pub(super) fn reveal_opened(&mut self, cx: &mut Context<Self>) {
        let Some(opened) = self.opened.take() else {
            return;
        };
        let Some(line) = self.index(opened.line) else {
            return;
        };
        let below = self.rows[line + 1..].iter().take(8);
        let new = below.take_while(|row| Some(row.key) != opened.next).count();
        let mut seen = (line..=line + new).map_while(|row| self.list.bounds_for_item(row));
        if let Some(first) = seen.next() {
            let bottom = seen.last().unwrap_or(first).bottom();
            // One row can hold many lines.
            let bottom = bottom.min(first.top() + opened.height + px(8. * 24.));
            let view = self.list.viewport_bounds();
            let down = (bottom - view.bottom()).min(first.top() - view.top());
            if down > px(0.) {
                self.list.scroll_by(down);
                cx.notify();
            }
        }
    }

    fn output_anchor(&self, key: Key, opening: bool) -> Option<(usize, Pixels)> {
        let Key::More(id, false) = key else {
            return None;
        };
        let (part, Some(Ok(body))) = self.model.bodies.get(&id)? else {
            return None;
        };
        if part.format != Format::Output {
            return None;
        }
        let extra = body.lines.saturating_sub(body.shown);
        let first = self.index(key)? + 1;
        let tail = if opening { first } else { first + extra };
        let bounds = self.list.bounds_for_item(tail)?;
        let viewport = self.list.viewport_bounds();
        // Only the first line has the well's top padding and margin.
        let y = bounds.top() - viewport.top() + if opening { px(8.) } else { px(0.) };
        if y >= viewport.size.height {
            return None;
        }
        if !opening {
            return Some((first, px(8.) - y));
        }
        let distance = px(code_line() * extra as f32) - y;
        let skip = (distance / px(code_line())) as usize;
        let offset = if skip == 0 {
            distance + px(8.)
        } else {
            distance - px(code_line() * skip as f32)
        };
        Some((first + skip, offset))
    }

    pub(super) fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.copy_selected(cx)
            && let Some(key) = self.cursor.or_else(|| self.visible_cursor(true))
        {
            self.copy_key(key, cx);
        }
    }

    /// Whether anything is selected.
    pub fn copy_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.selected_text();
        let there = text.is_some();
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        there
    }

    pub(super) fn copy_key(&self, key: Key, cx: &mut Context<Self>) {
        if let Some(row) = self.index(key).and_then(|i| self.rows.get(i))
            && let Some(text) = self.source(row, cx).filter(|s| !s.is_empty())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn source(&self, row: &Row, cx: &Context<Self>) -> Option<String> {
        let body = |id| self.model.bodies.get(&id)?.1.as_ref()?.as_ref().ok();
        if let Some(segment) = row.segment()
            && matches!(segment.shape, Shape::Code { .. })
        {
            let first = match row.key {
                Key::Answer(id, _) => self.model.documents.get(&id)?.rows.get(segment.block)?,
                Key::Body(id, _) => match body(id)?.rows.get(segment.block)?.as_ref() {
                    super::body::Content::Markdown(first) => first,
                    _ => return None,
                },
                _ => return None,
            };
            if let Shape::Code { source, .. } = &first.shape {
                return source.as_ref().map(ToString::to_string);
            }
        }
        let data = self.conversation()?.read(cx).transcript()?;
        let id = match row.key {
            Key::Body(id, _) | Key::More(id, _) | Key::Hint(id) => {
                return Some(body(id)?.source.clone());
            }
            Key::Pending(request, _) => {
                return Some(
                    data.live
                        .pending
                        .iter()
                        .find(|p| p.request == request)?
                        .prompt
                        .text
                        .clone(),
                );
            }
            Key::Footer(_)
                if let Kind::Footer {
                    answer: Some(id), ..
                } = row.kind =>
            {
                id
            }
            Key::Message(id, _) | Key::Answer(id, _) | Key::Thinking(id) | Key::Call(id) => id,
            _ => return Some(row.text().to_owned()),
        };
        let item = data.page.items.iter().find(|i| i.id == id)?;
        match &item.content {
            Content::User(prompt) => Some(prompt.text.clone()),
            Content::Text(s) | Content::Thinking(s) => Some(s.clone()),
            Content::Tool(tool) => Some(tool.detail.clone()),
            _ => None,
        }
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.clear() {
            cx.notify();
        } else if self.close_find(window, cx) {
            // The keyboard is in the transcript and stays there.
        } else if self.document || self.inside.is_some() {
            cx.propagate();
        } else {
            cx.emit(TranscriptEvent::Leave);
        }
    }
}
