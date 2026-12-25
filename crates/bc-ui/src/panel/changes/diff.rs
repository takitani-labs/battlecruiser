use crate::theme::{GUTTER, LINE, Themed as _};
use crate::transcript::body::{Body, Content, Line};
use crate::transcript::{
    ADVANCE, Anchor, NUMBER, Painted, SIGN, code, numbered, visible_line, word,
};
use crate::widgets::{Move, Type as _};
use bc_proto::Format;
use gpui::{
    AppContext as _, Context, DispatchPhase, Div, HitboxBehavior, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point,
    Render, ScrollWheelEvent, Styled as _, Task, UniformListScrollHandle, Window, canvas, div,
    point, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

/// How many lines and columns one press of a key goes.
const STEP: f32 = 3.;
const ASIDE: f32 = 8.;

pub struct Lines {
    body: Body,
    /// The width of the line numbers.
    number: f32,
}

/// The lines of a diff. They are drawn like those in the conversation, but all are as high as the others, so that it does
/// not matter how many there are.
pub struct Diff {
    lines: Lines,
    scroll: UniformListScrollHandle,
    /// How far long lines are scrolled.
    left: Pixels,
    /// A line and a place in it. The second end is the one that moves.
    ends: Option<((usize, usize), (usize, usize))>,
    dragging: Option<(Point<Pixels>, Option<Task<()>>)>,
    painted: Rc<Painted<usize>>,
}

impl Lines {
    /// Not where the window is drawn: there can be very many.
    pub fn read(text: String) -> Self {
        let body = Body::new(Format::Diff, text);
        let numbers = body.rows.iter().flat_map(|row| match row.as_ref() {
            Content::Text(line) => [line.old, line.new],
            Content::Markdown(_) => [None, None],
        });
        let digits = numbers.flatten().max().map_or(1, |n| n.to_string().len());
        let number = (digits as f32 * ADVANCE).max(NUMBER);
        Self { body, number }
    }

    pub fn source(&self) -> &str {
        &self.body.source
    }

    fn len(&self) -> usize {
        self.body.rows.len()
    }

    fn get(&self, row: usize) -> Option<&Line> {
        match self.body.rows.get(row)?.as_ref() {
            Content::Text(line) => Some(line),
            Content::Markdown(_) => None,
        }
    }

    /// The rows from this one on that have a number on the old side, which is the same whenever the file is read.
    fn old(&self, from: usize) -> impl Iterator<Item = (usize, u64)> {
        (from..self.len()).filter_map(|row| Some((row, self.get(row)?.old?)))
    }

    /// Where the line of this row is in other lines of the same file.
    fn place(&self, row: usize, other: &Self) -> usize {
        let same = |a: usize, b: usize| {
            let (a, b) = (self.get(a), other.get(b));
            // What the head of a hunk counts is below it.
            let head = |line: Option<&Line>| line.is_some_and(|l| l.old.or(l.new).is_none());
            (head(a) && head(b)) || a.map(|l| &l.text) == b.map(|l| &l.text)
        };
        let (len, others) = (self.len(), other.len());
        if row < others && (0..=row).all(|row| same(row, row)) {
            return row;
        }
        let below = len.saturating_sub(row);
        if below <= others && (1..=below).all(|n| same(len - n, others - n)) {
            return others - below;
        }
        let Some((before, number)) = self.old(row).next() else {
            return row.min(others);
        };
        let after = other.old(0).find(|(_, old)| *old >= number);
        let after = after.map_or(others, |(row, _)| row);
        after.saturating_sub(before - row)
    }
}

impl Diff {
    pub fn new(lines: Lines) -> Self {
        Self {
            lines,
            scroll: UniformListScrollHandle::new(),
            left: px(0.),
            ends: None,
            dragging: None,
            painted: Rc::default(),
        }
    }

    pub fn source(&self) -> &str {
        self.lines.source()
    }

    /// The same file again. What is at the top stays there.
    pub fn replace(&mut self, lines: Lines, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let top = (-offset.y / px(LINE)).max(0.) as usize;
        if top > 0 {
            let now = self.lines.place(top, &lines);
            offset.y += px((top as f32 - now as f32) * LINE);
            handle.set_offset(point(offset.x, offset.y.min(px(0.))));
        }
        let before = std::mem::replace(&mut self.lines, lines);
        cx.background_spawn(async move { drop(before) }).detach();
        self.left = self.left.min(self.most());
        self.ends = None;
        self.dragging = None;
        cx.notify();
    }

    /// Nobody holds the pointer over it any more.
    pub fn let_go(&mut self) {
        self.dragging = None;
    }

    pub fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let page = handle.bounds().size.height - px(LINE);
        let end = handle.max_offset().y;
        let y = -handle.offset().y;
        let y = match to {
            Move::First => px(0.),
            Move::Last => end,
            Move::Up => y - px(STEP * LINE),
            Move::Down => y + px(STEP * LINE),
            Move::PageUp => y - page,
            Move::PageDown => y + page,
        };
        handle.set_offset(point(handle.offset().x, -y.clamp(px(0.), end)));
        cx.notify();
    }

    /// How far the longest line reaches beyond the edge.
    fn most(&self) -> Pixels {
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        let around = 2. * self.lines.number + SIGN + GUTTER;
        (px(self.lines.body.columns as f32 * ADVANCE + around) - width).max(px(0.))
    }

    pub fn aside(&mut self, right: bool, cx: &mut Context<Self>) {
        let by = px(ASIDE * ADVANCE);
        self.shift(if right { by } else { -by }, cx);
    }

    fn shift(&mut self, by: Pixels, cx: &mut Context<Self>) {
        let left = (self.left + by).clamp(px(0.), self.most());
        if self.left != left {
            self.left = left;
            cx.notify();
        }
    }

    fn range(&self) -> Option<Range<(usize, usize)>> {
        let (a, b) = self.ends?;
        (a != b).then(|| a.min(b)..a.max(b))
    }

    fn selected(&self, row: usize, len: usize) -> Range<usize> {
        match self.range() {
            Some(range) if (range.start.0..=range.end.0).contains(&row) => {
                let from = if row == range.start.0 {
                    range.start.1
                } else {
                    0
                };
                let to = if row == range.end.0 { range.end.1 } else { len };
                from.min(len)..to.min(len)
            }
            _ => 0..0,
        }
    }

    pub fn selection(&self) -> Option<String> {
        let range = self.range()?;
        let mut text = String::new();
        for row in range.start.0..=range.end.0 {
            if row > range.start.0 {
                text.push('\n');
            }
            let line = &self.lines.get(row)?.text;
            text.push_str(line.get(self.selected(row, line.len()))?);
        }
        Some(text)
    }

    /// Whether there was a selection.
    pub fn deselect(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.range().is_some();
        self.ends = None;
        cx.notify();
        had
    }

    fn at(&self, point: Point<Pixels>, near: bool) -> Option<(usize, usize)> {
        let Anchor(row, at) = self.painted.hit(point, near)?;
        Some((row, at))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.ends = self.at(event.position, true).map(|at| (at, at));
        self.dragging = None;
        if event.click_count == 1 {
            self.dragging = Some((event.position, None));
        } else if let Some((row, at)) = self.at(event.position, false)
            && let Some(line) = self.lines.get(row)
        {
            let word = word(&line.text, at, event.click_count > 2);
            self.ends = Some(((row, word.start), (row, word.end)));
        }
        cx.notify();
    }

    fn extend(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(at) = self.at(point, true)
            && let Some((_, end)) = &mut self.ends
            && *end != at
        {
            *end = at;
            cx.notify();
        }
    }

    fn drag(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        if self.dragging.is_none() {
            return;
        }
        self.extend(to, cx);
        let bounds = self.scroll.0.borrow().base_handle.bounds();
        let outside = to.y < bounds.top() || to.y > bounds.bottom();
        let running = self.dragging.take().and_then(|(_, scroll)| scroll);
        let scroll = outside.then(|| running.unwrap_or_else(|| self.follow(cx)));
        self.dragging = Some((to, scroll));
    }

    /// Scrolls for as long as the pointer is held above or below the lines.
    fn follow(&self, cx: &Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let step = |this: &mut Self, cx: &mut Context<Self>| {
                let Some((to, _)) = this.dragging else {
                    return;
                };
                let handle = this.scroll.0.borrow().base_handle.clone();
                let bounds = handle.bounds();
                let by = to.y - to.y.clamp(bounds.top(), bounds.bottom());
                let y = handle.offset().y - by.clamp(px(-72.), px(72.));
                let y = y.clamp(-handle.max_offset().y, px(0.));
                if y != handle.offset().y {
                    handle.set_offset(point(handle.offset().x, y));
                    cx.notify();
                }
                this.extend(to, cx);
            };
            loop {
                let frame = Duration::from_millis(16);
                cx.background_executor().timer(frame).await;
                if this.update(cx, step).is_err() {
                    break;
                }
            }
        })
    }

    fn row(&self, row: usize, room: usize, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let line = self.lines.get(row)?;
        let sign = usize::from(line.sign.is_some());
        let text = line.text.get(sign..).unwrap_or_default();
        let (part, column) = visible_line(text, (self.left / px(ADVANCE)) as usize, room);
        let from = sign + part.start;
        let selected = self.selected(row, line.text.len());
        let text = code(line, from..sign + part.end, selected, p);
        let layout = text.layout().clone();
        let text = div()
            .relative()
            .cursor_text()
            .ml(px(column as f32 * ADVANCE) - self.left)
            .child(text)
            .child(self.painted.register(row, from, layout));
        Some(numbered(
            line,
            self.lines.number,
            div().overflow_hidden().child(text),
            p,
        ))
    }

    /// Hears of the pointer before the list does, which would take a turn of the wheel to the side for one up or down.
    fn listener(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hit, window, _| {
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.dragging() {
                        let _ = moved.update(cx, |this, cx| this.drag(e.position, cx));
                    }
                });
                window.on_mouse_event(move |e: &ScrollWheelEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !hit.should_handle_scroll(window) {
                        return;
                    }
                    let delta = e.delta.pixel_delta(px(20.));
                    let by = match delta.x == px(0.) && e.modifiers.shift {
                        true => delta.y,
                        false => delta.x,
                    };
                    // Two fingers never go straight up or down.
                    if by != px(0.) && by.abs() >= delta.y.abs() {
                        cx.stop_propagation();
                        let _ = view.update(cx, |this, cx| this.shift(-by, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

impl Render for Diff {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.painted = Rc::default();
        let room = (window.viewport_size().width / px(ADVANCE)) as usize;
        let lines = uniform_list(
            "diff",
            self.lines.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range.filter_map(|row| this.row(row, room, cx)).collect()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        let p = cx.palette();
        let up = cx.listener(|this, _, _, _| this.dragging = None);
        let out = cx.listener(|this, _, _, _| this.dragging = None);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(p.well)
            .text_color(p.text)
            .mono()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, up)
            .on_mouse_up_out(MouseButton::Left, out)
            .child(lines)
            .child(self.listener(cx))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }
}

#[cfg(test)]
impl Diff {
    /// The number and the text of the line at the top, and how much of it is above.
    pub fn top(&self) -> (Option<u64>, String, Pixels) {
        let y = -self.scroll.0.borrow().base_handle.offset().y;
        let row = (y / px(LINE)) as usize;
        let line = self.lines.get(row).unwrap();
        (line.new, line.text.to_string(), y - px(row as f32 * LINE))
    }

    pub fn left(&self) -> Pixels {
        self.left
    }

    pub fn drawn(&self) -> usize {
        self.painted.len()
    }

    /// Where the pointer has to be for this place in the text.
    pub fn place(&self, row: usize, at: usize) -> Point<Pixels> {
        self.painted.position(row, at)
    }
}

#[test]
fn a_line_is_found_again_in_newer_lines() {
    let new = |lines: &str| Lines::read(format!("@@ -0,0 +1,9 @@\n{lines}"));
    let (block, more) = ("+a\n+b\n+c\n+d\n", "+e\n+f\n");
    let (long, longer) = (new(block), new(&format!("{block}{more}")));
    // More above.
    assert_eq!(long.place(3, &new(&format!("{more}{block}"))), 5);
    // More below, before a line that both sides have, and less.
    let before = |lines: &str| Lines::read(format!("@@ -1 +1,9 @@\n{lines} end\n"));
    let (short, more) = (before(block), before(&format!("{block}{more}")));
    assert_eq!(short.place(3, &more), 3);
    assert_eq!(more.place(3, &short), 3);
    // More on both sides: only the numbers of the old side say where it is.
    let old = Lines::read("@@ -1,4 +1,4 @@\n one\n two\n three\n four\n".into());
    let now = "@@ -1,4 +1,6 @@\n+zero\n one\n two\n three\n four\n+five\n";
    assert_eq!(old.place(3, &Lines::read(now.into())), 4);
    // All of it is other than before, or gone.
    assert_eq!(longer.place(6, &new("+x\n")), 2);
    assert_eq!(longer.place(6, &Lines::read(String::new())), 0);
    assert_eq!(old.place(3, &Lines::read(String::new())), 0);
}
