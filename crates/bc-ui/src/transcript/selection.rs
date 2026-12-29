use super::links::{Link, Wish};
use super::markdown::{Rich, Style};
use super::rows::{Key, Kind, Row};
use super::{Transcript, TranscriptEvent};
use crate::keys::{CopyLink, CopyText, OpenFile};
use crate::widgets::open_menu;
use gpui::{
    App, Bounds, Context, DispatchPhase, HitboxBehavior, HitboxId, IntoElement, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Styled as _, Task,
    TextLayout, Window, canvas, px,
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

pub(super) struct LinkHit {
    pub key: Key,
    pub start: usize,
    pub link: Link,
    pub lines: Option<Bounds<Pixels>>,
}

impl LinkHit {
    fn identity(&self) -> (Key, usize, &Link, bool) {
        (self.key, self.start, &self.link, self.lines.is_some())
    }
}

struct Hit {
    key: Key,
    row: usize,
    clip: Bounds<Pixels>,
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
        row: usize,
        base: usize,
        layout: TextLayout,
    ) -> impl IntoElement + use<> {
        let frame = self.clone();
        // Only painted text has a layout. The list also requests rows just to measure them.
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                frame.hits.borrow_mut().push(Hit {
                    key,
                    row,
                    clip: window.content_mask().bounds,
                    base,
                    layout,
                })
            },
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
    pressed_link: Option<Link>,
    scroll: Option<Task<()>>,
}

impl Selection {
    pub fn release(&mut self) {
        self.dragging = None;
        self.pressed_link = None;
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

fn touching(text: &Rich, i: usize, same: impl Fn(&Style) -> bool) -> Range<usize> {
    let mut whole = text.spans[i].0.clone();
    for (r, s) in text.spans[..i].iter().rev() {
        if r.end != whole.start || !same(s) {
            break;
        }
        whole.start = r.start;
    }
    for (r, s) in &text.spans[i + 1..] {
        if r.start != whole.end || !same(s) {
            break;
        }
        whole.end = r.end;
    }
    whole
}

fn is_code(row: &Row, end: bool) -> bool {
    row.rich().is_some_and(|text| {
        let span = match end {
            true => text.spans.last().filter(|(r, _)| r.end == text.text.len()),
            false => text.spans.first().filter(|(r, _)| r.start == 0),
        };
        span.is_some_and(|(_, s)| s.code)
    })
}

fn extent(row: &Row, offset: usize, line: bool) -> Range<usize> {
    if !line
        && let Some(text) = row.rich()
        && let Some(i) = text
            .spans
            .iter()
            .position(|(r, s)| s.code && r.contains(&offset))
    {
        return touching(text, i, |s| s.code);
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
    #[cfg(target_os = "linux")]
    fn offer(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_primary(gpui::ClipboardItem::new_string(text));
        }
    }

    /// Elsewhere it does not.
    #[cfg(not(target_os = "linux"))]
    fn offer(&mut self, _: &mut Context<Self>) {}

    pub(super) fn link_at(&self, point: Point<Pixels>, cx: &App) -> Option<LinkHit> {
        let hits = self.frame.hits.borrow();
        let hit = hits
            .iter()
            .find(|hit| hit.clip.contains(&point) && hit.layout.bounds().contains(&point))?;
        // An Err still has an index for selection, even beyond the end of a wrapped line.
        let index = hit.layout.index_for_position(point).ok()?;
        let row = self.rows.get(hit.row).filter(|row| row.key == hit.key)?;
        let text = row.rich()?;
        let at = hit.base + index;
        let i = text.spans.partition_point(|(r, _)| r.end <= at);
        let (range, style) = text.spans.get(i)?;
        let link = style.link.as_ref().filter(|_| range.contains(&at))?;
        if matches!(link, Link::File(_)) && !self.store.read(cx).has(bc_proto::Feature::File) {
            return None;
        }
        let whole = touching(text, i, |s| s.link.as_ref() == Some(link));
        let bare = style.literal
            || match link {
                Link::Web(address) => text.text.get(whole.clone()) == Some(address.as_str()),
                Link::File(named) => {
                    named.lines.is_none()
                        && text.text.get(whole.clone()) == Some(named.path.as_str())
                }
                Link::Picture(_) => true,
            };
        let lines = if bare {
            None
        } else {
            // At a soft wrap GPUI places the index at the end of the preceding line.
            let first = text.text.ceil_char_boundary(whole.start + 1);
            let top = hit
                .layout
                .position_for_index(first.checked_sub(hit.base)?)?
                .y
                .max(hit.clip.top());
            let last = hit
                .layout
                .position_for_index(whole.end.checked_sub(hit.base)?)?
                .y;
            let bottom = (last + hit.layout.line_height()).min(hit.clip.bottom());
            Some(Bounds::new(
                gpui::point(point.x, top),
                gpui::size(px(0.), bottom - top),
            ))
        };
        Some(LinkHit {
            key: hit.key,
            start: whole.start,
            link: link.clone(),
            lines,
        })
    }

    pub(super) fn copy_link_at(&self, point: Point<Pixels>, cx: &App) -> Option<CopyLink> {
        match self.link_at(point, cx)?.link {
            Link::Web(address) => Some(CopyLink(address)),
            Link::File(_) | Link::Picture(_) => None,
        }
    }

    pub(super) fn menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let none = self.selected_text().is_none();
        let mut menu = NativeMenu::new().menu_with_disabled("Copy", none, Box::new(CopyText));
        if let Some(Link::File(named)) = self.link_at(event.position, cx).map(|hit| hit.link) {
            let from = self.document.then(|| cx.entity().entity_id());
            if named.is_page() && self.store.read(cx).has(bc_proto::Feature::HtmlInBrowser) {
                menu = menu.menu(
                    "Show source",
                    Box::new(OpenFile(named.clone(), Wish::Source, from)),
                );
            }
            menu = menu
                .menu(
                    "Open folder",
                    Box::new(OpenFile(named.clone(), Wish::Folder, from)),
                )
                .menu("Copy path", Box::new(OpenFile(named, Wish::Path, from)));
        } else if let Some(action) = self.copy_link_at(event.position, cx) {
            menu = menu.menu("Copy link", Box::new(action));
        }
        open_menu(menu, &self.focus, event.position, window, cx);
    }

    fn select_at(&self, i: usize, offset: usize, line: bool) -> (Anchor, Anchor) {
        let mut start = i;
        let mut end = i;
        let r = extent(&self.rows[i], offset, line);
        let (mut a, mut b) = (r.start, r.end);
        // A piece of code ends at its own end, also where the row is cut there.
        let joins = |above: usize| {
            self.rows.get(above + 1).is_some_and(Row::continued)
                && (line
                    || is_code(&self.rows[above], true) == is_code(&self.rows[above + 1], false))
        };
        while a == 0 && start > 0 && joins(start - 1) {
            start -= 1;
            let row = &self.rows[start];
            let len = row.text().len();
            let last = row.text().floor_char_boundary(len.saturating_sub(1));
            let left = extent(row, last, line);
            a = if left.end == len { left.start } else { len };
        }
        while b == self.rows[end].text().len() && joins(end) {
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
            self.selection.pressed_link = self.link_at(event.position, cx).map(|hit| hit.link);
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
            if let Some((a, b)) = self.selection.ends
                && a == b
                && self.frame.hit(event.position, false) == Some(a)
                && let Some(hit) = self.link_at(event.position, cx)
                && self.selection.pressed_link.as_ref() == Some(&hit.link)
            {
                match hit.link {
                    Link::Web(url) => cx.open_url(&url),
                    Link::File(path) => cx.emit(TranscriptEvent::File(path)),
                    Link::Picture(index) => self.open_picture(hit.key, index, cx),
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
        let mut link = if self.away
            || covered
            || window.last_input_was_keyboard()
            || self.selection.is_dragged()
            || !window.is_window_active()
        {
            None
        } else {
            self.link_at(point, cx)
        };
        if self.link.as_ref().map(LinkHit::identity) != link.as_ref().map(LinkHit::identity) {
            cx.notify();
        } else if let Some(old) = self.link.as_ref().and_then(|hit| hit.lines)
            && let Some(new) = link.as_mut().and_then(|hit| hit.lines.as_mut())
        {
            new.origin.x = old.left();
        }
        self.link = link;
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
