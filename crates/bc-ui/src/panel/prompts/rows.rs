use crate::format::{clock, counted, now};
use crate::keys::{self, UsePrompt};
use crate::rank;
use crate::theme::{CONTROL, GUTTER, Themed as _, Type as _, fonts_version};
use crate::widgets::icon;
use bc_proto::{
    Change, Content, ItemId, Millis, Pending, PendingState, Prompt, PromptEntry, Prompts,
    RequestId, Unsent,
};
use gpui::{
    AnyElement, ClipboardItem, Context, EventEmitter, InteractiveElement as _, IntoElement,
    ListAlignment, ListOffset, ListState, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, list, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{scroll::ScrollableElement as _, tooltip::Tooltip};
use std::cell::OnceCell;
use std::collections::HashMap;

pub(super) enum Event {
    NearEnd,
    Acted,
    Delete(ItemId),
}

#[derive(Clone, Copy)]
pub(super) enum Act {
    Open,
    Copy,
    Write,
    Delete,
}
pub(super) enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Pending(RequestId),
    Stored(ItemId),
}

impl Key {
    fn id(self, part: &'static str) -> gpui::ElementId {
        match self {
            Self::Pending(id) => gpui::SharedString::from(format!("{part} {id}")).into(),
            Self::Stored(id) => (part, id.0 as u64).into(),
        }
    }
}

struct Row {
    key: Key,
    at: Millis,
    pending: Option<PendingState>,
    unsent: bool,
    prompt: Prompt,
    folded: OnceCell<String>,
}

impl From<PromptEntry> for Row {
    fn from(entry: PromptEntry) -> Self {
        Self {
            key: Key::Stored(entry.id),
            at: entry.at,
            pending: None,
            unsent: entry.unsent,
            prompt: entry.prompt,
            folded: OnceCell::new(),
        }
    }
}

impl Row {
    fn matches(&self, words: &[&str]) -> bool {
        words.is_empty()
            || rank::has_words(
                words,
                self.folded.get_or_init(|| rank::fold(&self.prompt.text)),
            )
    }

    fn preview(&self) -> String {
        let text = &self.prompt.text;
        let end = text.floor_char_boundary(text.len().min(2048));
        let mut preview = if end == text.len() {
            self.prompt.words()
        } else {
            Prompt {
                text: text[..end].into(),
                pictures: self.prompt.pictures.clone(),
            }
            .words()
        };
        let cut = preview.match_indices('\n').nth(5).map(|(at, _)| at);
        if let Some(at) = cut {
            preview.truncate(at);
        }
        if end < text.len() || cut.is_some() {
            preview.push('…');
        }
        preview
    }
}

pub(super) struct Rows {
    list: ListState,
    all: Vec<Row>,
    shown: Vec<usize>,
    pub query: String,
    pub mark: usize,
    fonts: usize,
    #[cfg(test)]
    pub drawings: usize,
}

impl EventEmitter<Event> for Rows {}

impl Rows {
    pub fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(320.)),
            all: vec![],
            shown: vec![],
            query: String::new(),
            mark: 0,
            fonts: fonts_version(),
            #[cfg(test)]
            drawings: 0,
        }
    }

    pub fn count(&self) -> (usize, usize) {
        (self.shown.len(), self.all.len())
    }

    fn row(&self, index: usize) -> Option<&Row> {
        self.all.get(*self.shown.get(index)?)
    }

    pub fn reset(&mut self, pending: &[Pending], query: &str, cx: &mut Context<Self>) {
        self.all.clear();
        self.pending(pending);
        self.filter(query, cx);
    }

    fn pending(&mut self, pending: &[Pending]) {
        let n = self.all.partition_point(|r| r.pending.is_some());
        let mut old: HashMap<_, _> = self.all.drain(..n).map(|r| (r.key, r)).collect();
        self.all.splice(
            ..0,
            pending.iter().rev().map(|p| {
                let key = Key::Pending(p.request);
                if let Some(mut row) = old.remove(&key) {
                    row.pending = Some(p.state);
                    return row;
                }
                Row {
                    key,
                    at: now(),
                    pending: Some(p.state),
                    unsent: false,
                    prompt: p.prompt.clone(),
                    folded: OnceCell::new(),
                }
            }),
        );
    }

    fn position(&self, id: ItemId) -> usize {
        self.all.partition_point(|row| match row.key {
            Key::Pending(_) => true,
            Key::Stored(other) => other > id,
        })
    }

    fn insert(&mut self, entry: PromptEntry) {
        let at = self.position(entry.id);
        if self
            .all
            .get(at)
            .is_some_and(|r| r.key == Key::Stored(entry.id))
        {
            self.all[at] = entry.into();
        } else {
            self.all.insert(at, entry.into());
        }
    }

    fn remove(&mut self, ids: &[ItemId]) {
        for &id in ids {
            let at = self.position(id);
            if self.all.get(at).is_some_and(|r| r.key == Key::Stored(id)) {
                self.all.remove(at);
            }
        }
    }

    fn pending_changed(&self, pending: &[Pending]) -> bool {
        let waiting = self
            .all
            .iter()
            .take_while(|r| r.pending.is_some())
            .map(|r| (r.key, r.pending));
        !waiting.eq(pending
            .iter()
            .rev()
            .map(|p| (Key::Pending(p.request), Some(p.state))))
    }

    pub fn change(
        &mut self,
        change: &Change,
        before: Option<ItemId>,
        cx: &mut Context<Self>,
    ) -> bool {
        let pending = change
            .live
            .as_ref()
            .map(|live| &live.pending)
            .filter(|pending| self.pending_changed(pending));
        let mut messages = change
            .items
            .iter()
            .filter_map(|i| match &i.content {
                Content::User(p) if before.is_none_or(|id| i.id >= id) => Some(PromptEntry {
                    id: i.id,
                    at: i.at,
                    unsent: false,
                    prompt: p.clone(),
                }),
                _ => None,
            })
            .peekable();
        let removed = change.removed.iter().any(|&id| {
            self.all
                .get(self.position(id))
                .is_some_and(|r| r.key == Key::Stored(id))
        });
        if pending.is_none() && !removed && messages.peek().is_none() {
            return false;
        }
        self.update(cx, |this| {
            if let Some(pending) = pending {
                this.pending(pending);
            }
            for message in messages {
                this.insert(message);
            }
            this.remove(&change.removed);
        });
        true
    }

    pub fn unsent(&mut self, news: &Unsent, cx: &mut Context<Self>) -> bool {
        self.update(cx, |this| {
            this.remove(&news.removed);
            if let Some(entry) = &news.added {
                this.insert(entry.clone());
            }
        });
        true
    }

    fn update(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self)) {
        let top = self.list.logical_scroll_top();
        let anchor = self.row(top.item_ix).map(|r| r.key);
        let mark = self.row(self.mark).map(|r| r.key);
        change(self);
        self.rebuild();
        let find = |key| {
            self.shown
                .iter()
                .position(|&i| Some(self.all[i].key) == key)
        };
        let at_top = top.item_ix == 0 && top.offset_in_item == px(0.);
        let item_ix = if at_top {
            0
        } else {
            find(anchor)
                .unwrap_or(top.item_ix)
                .min(self.shown.len().saturating_sub(1))
        };
        self.list.scroll_to(ListOffset { item_ix, ..top });
        if !at_top || self.mark > 0 {
            self.mark = find(mark)
                .unwrap_or(self.mark)
                .min(self.shown.len().saturating_sub(1));
        }
        cx.notify();
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = rank::fold(query.trim());
        self.rebuild();
        self.list.scroll_to(ListOffset::default());
        self.mark = 0;
        cx.notify();
    }

    fn rebuild(&mut self) {
        let old = self.shown.len();
        let words: Vec<_> = self.query.split_whitespace().collect();
        self.shown = (0..self.all.len())
            .filter(|&i| self.all[i].matches(&words))
            .collect();
        self.list.splice(0..old, self.shown.len());
    }

    pub fn append(&mut self, page: Prompts, end: bool, cx: &mut Context<Self>) {
        if !page.pending.is_empty() {
            let dates: HashMap<_, _> = page.pending.into_iter().collect();
            for row in self.all.iter_mut().take_while(|r| r.pending.is_some()) {
                if let Key::Pending(request) = row.key
                    && let Some(at) = dates.get(&request)
                {
                    row.at = *at;
                }
            }
        }
        let old = self.shown.len();
        let words: Vec<_> = self.query.split_whitespace().collect();
        for entry in page.entries {
            if self.position(entry.id) != self.all.len() {
                continue;
            }
            let row = Row::from(entry);
            if row.matches(&words) {
                self.shown.push(self.all.len());
            }
            self.all.push(row);
        }
        self.list.splice(old..old, self.shown.len() - old);
        if old == 0 {
            self.list.scroll_to(ListOffset::default());
        }
        if end {
            self.go(Move::Last, cx);
        }
        cx.notify();
    }

    pub fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        let Some(last) = self.shown.len().checked_sub(1) else {
            return;
        };
        let viewport = self.list.viewport_bounds();
        let top = self.list.logical_scroll_top().item_ix;
        let page = (top..=last)
            .take_while(|&i| {
                self.list
                    .bounds_for_item(i)
                    .is_some_and(|b| b.bottom() <= viewport.bottom())
            })
            .count()
            .max(1);
        self.mark = match to {
            Move::Up => self.mark.saturating_sub(1),
            Move::Down => (self.mark + 1).min(last),
            Move::First => 0,
            Move::Last => last,
            Move::PageUp => self.mark.saturating_sub(page),
            Move::PageDown => (self.mark + page).min(last),
        };
        if let Some(bounds) = self.list.bounds_for_item(self.mark)
            && bounds.top() >= viewport.top()
        {
            if bounds.bottom() > viewport.bottom() {
                self.list.scroll_by(bounds.bottom() - viewport.bottom());
            }
        } else {
            self.list.scroll_to(ListOffset {
                item_ix: self.mark,
                ..Default::default()
            });
        }
        cx.notify();
    }

    pub fn act(&mut self, at: usize, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(Event::Acted);
        let Some(row) = self.row(at) else { return };
        let action = match act {
            Act::Copy => {
                return cx.write_to_clipboard(ClipboardItem::new_string(row.prompt.text.clone()));
            }
            Act::Delete => {
                if row.unsent
                    && let Key::Stored(id) = row.key
                    && !keys::held(cx)
                {
                    cx.emit(Event::Delete(id));
                }
                return;
            }
            Act::Open if !row.unsent => match row.key {
                Key::Stored(id) => UsePrompt::Reveal(id),
                Key::Pending(id) => UsePrompt::Pending(id),
            },
            _ => UsePrompt::Write(row.prompt.clone()),
        };
        self.mark = at;
        window.dispatch_action(Box::new(action), cx);
        cx.notify();
    }

    fn clicked(&mut self, key: Key, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.shown.iter().position(|&i| self.all[i].key == key) {
            self.act(at, act, window, cx);
        }
    }

    fn draw(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.row(ix) else {
            return div().into_any_element();
        };
        if ix + 10 >= self.shown.len() {
            cx.emit(Event::NearEnd);
        }
        let p = cx.palette();
        let label = match row.pending {
            Some(PendingState::Waiting) => Some("Waiting to be read"),
            Some(PendingState::Unsure) => Some("May not have been sent"),
            Some(PendingState::NotSent) => Some("Not sent"),
            None => row.unsent.then_some("Not sent"),
        };
        let marked = ix == self.mark;
        let key = row.key;
        let button = |act, path, tip: &'static str| {
            div()
                .id(key.id(tip))
                .debug_selector(move || format!("{tip} {ix}"))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(p.fill_hover))
                .child(icon(path, 15., p.text_2))
                .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.clicked(key, act, w, cx);
                }))
        };
        let buttons = div()
            .flex()
            .flex_none()
            .gap(px(2.))
            .when(!marked, |d| {
                d.invisible().group_hover("prompt", |s| s.visible())
            })
            .child(button(Act::Copy, "icons/copy.svg", "Copy prompt"))
            .child(button(Act::Write, "bc/compose.svg", "Write again"))
            .when(row.unsent, |d| {
                d.child(button(Act::Delete, "bc/cross.svg", "Delete unsent prompt"))
            });
        let pictures = row.prompt.pictures.len();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .t12()
            .text_color(p.text_2)
            .child(div().figures().child(clock(row.at, now())))
            .when_some(label, |d, text| {
                d.child(div().medium().text_color(p.strong).child(text))
            })
            .when(pictures > 0, |d| {
                d.child(div().cut().child(counted(pictures as u64, "picture")))
            })
            .child(div().flex_1())
            .child(buttons);
        let text = row.preview();
        div()
            .pl(px(10.))
            .pr(px(GUTTER))
            .py(px(2.))
            .child(
                div()
                    .id(key.id("prompt"))
                    .group("prompt")
                    .cursor_pointer()
                    .debug_selector(move || format!("prompt {ix}"))
                    .rounded(px(CONTROL))
                    .px(px(10.))
                    .py(px(6.))
                    .when(marked, |d| d.bg(p.selected))
                    .when(!marked, |d| d.hover(|s| s.bg(p.fill)))
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.clicked(key, Act::Open, w, cx)),
                    )
                    .child(header)
                    .when(!text.is_empty(), |d| {
                        d.child(
                            div()
                                .t13()
                                .text_color(p.text)
                                .line_clamp(6)
                                .text_ellipsis()
                                .overflow_hidden()
                                .debug_selector(|| text.clone())
                                .child(text),
                        )
                    }),
            )
            .into_any_element()
    }
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.drawings += 1;
        }
        if std::mem::replace(&mut self.fonts, fonts_version()) != fonts_version() {
            self.list.remeasure();
        }
        let list = list(
            self.list.clone(),
            cx.processor(|this, ix, _, cx| this.draw(ix, cx)),
        )
        .size_full();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(list)
            .vertical_scrollbar(&self.list)
    }
}
