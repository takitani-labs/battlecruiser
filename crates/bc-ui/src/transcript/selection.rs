use super::links::Link;
use super::rows::{Key, Kind, Row};
use super::{Transcript, TranscriptEvent};
use crate::keys::CopyText;
use crate::widgets::open_menu;
use gpui::{
    Bounds, ClipboardItem, Context, DispatchPhase, HitboxBehavior, HitboxId, IntoElement,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Styled as _, Task, TextLayout, Window, canvas, px,
};
use gpui_component::native_menu::NativeMenu;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Frame {
    blocks: RefCell<Vec<(Key, Bounds<Pixels>)>>,
    hits: RefCell<Vec<Hit>>,
    /// Where nothing lies over the conversation.
    clear: Cell<Option<HitboxId>>,
}

struct Hit {
    key: Key,
    base: usize,
    layout: TextLayout,
}

#[derive(Debug, PartialEq, Clone, Copy)]
struct Anchor(Key, usize);

impl Frame {
    pub fn block(self: &Rc<Self>, key: Key) -> impl IntoElement + use<> {
        let frame = self.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let bounds = bounds.intersect(&window.content_mask().bounds);
                frame.blocks.borrow_mut().push((key, bounds));
            },
        )
        .absolute()
        .inset_0()
    }

    pub fn register(
        self: &Rc<Self>,
        key: Key,
        base: usize,
        layout: TextLayout,
    ) -> impl IntoElement + use<> {
        let frame = self.clone();
        // Only painted text has a layout. The list also requests rows just to measure them.
        canvas(
            |_, _, _| {},
            move |_, _, _, _| frame.hits.borrow_mut().push(Hit { key, base, layout }),
        )
        .absolute()
        .inset_0()
    }

    /// How far down this place of a row was drawn, and the height of its line.
    pub fn line(&self, key: Key, at: usize) -> Option<(Pixels, Pixels)> {
        let hits = self.hits.borrow();
        let has =
            |hit: &&Hit| hit.key == key && (hit.base..=hit.base + hit.layout.len()).contains(&at);
        let hit = hits.iter().find(has)?;
        let place = hit.layout.position_for_index(at - hit.base)?;
        Some((place.y, hit.layout.line_height()))
    }

    fn hit(&self, point: Point<Pixels>, drag: bool) -> Option<Anchor> {
        let hits = self.hits.borrow();
        let hit = hits.iter().min_by_key(|hit| {
            let b = hit.layout.bounds();
            let dx = (b.left() - point.x).max(point.x - b.right()).max(px(0.));
            let dy = (b.top() - point.y).max(point.y - b.bottom()).max(px(0.));
            (dy, dx)
        })?;
        if !drag && !hit.layout.bounds().contains(&point) {
            return None;
        }
        let index = hit.layout.index_for_position(point).unwrap_or_else(|at| at);
        Some(Anchor(hit.key, hit.base + index.min(hit.layout.len())))
    }
}

#[derive(Default)]
pub(super) struct Selection {
    ends: Option<(Anchor, Anchor)>,
    range: Option<Range<(usize, usize)>>,
    dragging: Option<Point<Pixels>>,
    pressed_text: bool,
    scroll: Option<Task<()>>,
}

impl Selection {
    pub fn release(&mut self) {
        self.dragging = None;
        self.scroll = None;
    }

    pub fn is_dragged(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn clear(&mut self) -> bool {
        let had = self.range.as_ref().is_some_and(|r| !r.is_empty());
        *self = Self::default();
        had
    }

    pub fn resolve(&mut self, rows: &[Row]) {
        let Some((a, b)) = self.ends else {
            return;
        };
        let index = |Anchor(key, pos)| {
            let i = self
                .range
                .as_ref()
                .and_then(|r| {
                    [r.start.0, r.end.0]
                        .into_iter()
                        .find(|i| rows.get(*i).is_some_and(|row| row.key == key))
                })
                .or_else(|| rows.iter().rposition(|r| r.key == key))?;
            Some((i, rows[i].text().floor_char_boundary(pos)))
        };
        if let (Some(a), Some(b)) = (index(a), index(b)) {
            self.range = Some(a.min(b)..a.max(b));
        } else {
            self.clear();
        }
    }

    pub fn selected(&self, i: usize, len: usize) -> Range<usize> {
        let Some(range) = &self.range else {
            return 0..0;
        };
        if i < range.start.0 || i > range.end.0 {
            return 0..0;
        }
        let from = if range.start.0 == i {
            range.start.1.min(len)
        } else {
            0
        };
        let to = if range.end.0 == i {
            range.end.1.min(len)
        } else {
            len
        };
        from..to
    }

    pub fn text(&self, rows: &[Row]) -> Option<String> {
        let range = self.range.as_ref().filter(|r| !r.is_empty())?;
        let mut result = String::new();
        let mut first = true;
        for (i, row) in rows
            .iter()
            .enumerate()
            .take(range.end.0 + 1)
            .skip(range.start.0)
        {
            if matches!(
                row.kind,
                Kind::Fold { .. }
                    | Kind::Footer { .. }
                    | Kind::Call { .. }
                    | Kind::More(_)
                    | Kind::Pictures(..)
            ) {
                continue;
            }
            if matches!(&row.kind, Kind::Message { pictures, .. } if !pictures.is_empty() && row.text().is_empty())
            {
                continue;
            }
            if !first && !row.continued() {
                result.push('\n');
            }
            first = false;
            let text = row.text();
            result.push_str(text.get(self.selected(i, text.len()))?);
        }
        Some(result)
    }
}

fn extent(row: &Row, offset: usize, line: bool) -> Range<usize> {
    if !line
        && let Some(text) = row.rich()
        && let Some((range, _)) = text
            .spans
            .iter()
            .find(|(r, s)| s.code && r.contains(&offset))
    {
        return range.clone();
    }
    word(row.text(), offset, line)
}

/// The word at this place, or the line.
pub(crate) fn word(text: &str, offset: usize, line: bool) -> Range<usize> {
    let offset = text.floor_char_boundary(offset);
    let separator = |c: char| {
        if line {
            c == '\n'
        } else {
            !c.is_alphanumeric() && c != '_'
        }
    };
    let start = text[..offset]
        .char_indices()
        .rev()
        .find(|(_, c)| separator(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = text[offset..]
        .find(separator)
        .map_or(text.len(), |i| offset + i);
    start..end
}

impl Transcript {
    pub(super) fn selected_text(&mut self) -> Option<String> {
        self.selection.resolve(&self.rows);
        self.selection.text(&self.rows)
    }

    /// The middle button pastes what was selected last.
    fn offer(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let none = self.selected_text().is_none();
        let menu = NativeMenu::new().menu_with_disabled("Copy", none, Box::new(CopyText));
        open_menu(menu, &self.focus, event.position, window, cx);
    }

    fn select_at(&self, i: usize, offset: usize, line: bool) -> (Anchor, Anchor) {
        let mut start = i;
        let mut end = i;
        let r = extent(&self.rows[i], offset, line);
        let (mut a, mut b) = (r.start, r.end);
        while a == 0 && start > 0 && self.rows[start].continued() {
            start -= 1;
            let row = &self.rows[start];
            let len = row.text().len();
            let last = row.text().floor_char_boundary(len.saturating_sub(1));
            let left = extent(row, last, line);
            a = if left.end == len { left.start } else { len };
        }
        while b == self.rows[end].text().len() && self.rows.get(end + 1).is_some_and(Row::continued)
        {
            end += 1;
            b = extent(&self.rows[end], 0, line).end;
        }
        (
            Anchor(self.rows[start].key, a),
            Anchor(self.rows[end].key, b),
        )
    }

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        window.prevent_default();
        self.seeking = None;
        self.selection.clear();
        let hit = self.frame.hit(event.position, false);
        if let Some(Anchor(key, offset)) = hit
            && let Some(i) = self.index(key)
        {
            self.cursor = Some(key);
            if event.click_count >= 2 {
                self.selection.ends = Some(self.select_at(i, offset, event.click_count >= 3));
                self.offer(cx);
            }
        }
        if event.click_count == 1
            && let Some(at) = hit.or_else(|| self.frame.hit(event.position, true))
        {
            self.selection.pressed_text = hit.is_some();
            self.selection.ends = Some((at, at));
            self.selection.dragging = Some(event.position);
        }
        cx.notify();
    }

    pub(super) fn mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection.dragging.is_some() {
            self.extend(event.position, cx);
            self.offer(cx);
            if let Some((a @ Anchor(key, pos), b)) = self.selection.ends
                && a == b
                && self.selection.pressed_text
                && self.frame.hit(event.position, false) == Some(a)
                && let Some(text) = self.index(key).and_then(|ix| self.rows[ix].rich())
                && let Some((_, style)) = text.spans.iter().find(|(r, _)| r.contains(&pos))
            {
                match style.link.clone() {
                    Some(Link::Web(url)) => cx.open_url(&url),
                    Some(Link::File(path)) => cx.emit(TranscriptEvent::File(path)),
                    Some(Link::Picture(index)) => self.open_picture(key, index, cx),
                    None => {}
                }
            }
        }
        self.selection.release();
    }

    pub(super) fn mouse_up_out(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_dragged() {
            self.offer(cx);
        }
        self.selection.release();
    }

    fn extend(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some((_, end)) = &mut self.selection.ends
            && let Some(at) = self.frame.hit(point, true)
            && *end != at
        {
            *end = at;
            cx.notify();
        }
    }

    pub(super) fn drag_listener(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (view, frame) = (cx.weak_entity(), self.frame.clone());
        let gone = view.clone();
        canvas(
            move |bounds, window, _| {
                let clear = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                frame.clear.set(Some(clear.id));
            },
            move |_, _, window, _| {
                window.on_mouse_event(move |_: &MouseExitEvent, _, window, cx| {
                    let _ = gone.update(cx, |this, cx| {
                        this.away = true;
                        this.hover(window.mouse_position(), window, cx);
                        this.peek(window, cx);
                    });
                });
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = view.update(cx, |this, cx| {
                            this.away = false;
                            this.hover(e.position, window, cx);
                            this.peek(window, cx);
                            if e.pressed_button == Some(MouseButton::Left) {
                                this.drag(e.position, cx);
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn hover(&mut self, point: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        // While somebody types, GPUI says that the pointer is on nothing.
        let clear = self.frame.clear.get();
        let covered = clear.is_some_and(|clear| !clear.is_hovered(window));
        let key = if self.away || (covered && !window.last_input_was_keyboard()) {
            None
        } else {
            let blocks = self.frame.blocks.borrow();
            blocks
                .iter()
                .find_map(|(key, b)| b.contains(&point).then_some(*key))
        };
        if self.hovered != key {
            self.hovered = key;
            cx.notify();
        }
    }

    fn drag(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if self.selection.dragging.is_none() {
            return;
        }
        self.extend(point, cx);
        self.selection.dragging = Some(point);
        let bounds = self.list.viewport_bounds();
        if point.y >= bounds.top() && point.y <= bounds.bottom() {
            self.selection.scroll = None;
        } else if self.selection.scroll.is_none() {
            self.selection.scroll = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    if view
                        .update(cx, |this, cx| {
                            let Some(point) = this.selection.dragging else {
                                return false;
                            };
                            let bounds = this.list.viewport_bounds();
                            let by = point.y - point.y.clamp(bounds.top(), bounds.bottom());
                            if by == px(0.) {
                                return false;
                            }
                            this.extend(point, cx);
                            this.list.scroll_by(by.clamp(px(-72.), px(72.)));
                            cx.notify();
                            true
                        })
                        .ok()
                        != Some(true)
                    {
                        break;
                    }
                }
            }));
        }
    }
}

#[cfg(test)]
impl Frame {
    pub fn position(&self, key: Key, offset: usize) -> Point<Pixels> {
        let hits = self.hits.borrow();
        let hit = hits
            .iter()
            .find(|h| h.key == key && (h.base..=h.base + h.layout.len()).contains(&offset))
            .unwrap();
        let at = hit.layout.position_for_index(offset - hit.base).unwrap();
        at + gpui::point(px(1.), px(5.))
    }
}

#[cfg(test)]
impl Transcript {
    pub fn place_in_message(&self, item: bc_proto::ItemId, offset: usize) -> Point<Pixels> {
        self.frame.position(Key::Message(item, 0), offset)
    }

    /// Where a character of the first part of an answer is.
    pub fn place(&self, item: bc_proto::ItemId, offset: usize) -> Point<Pixels> {
        self.frame.position(Key::Answer(item, 0), offset)
    }
}
