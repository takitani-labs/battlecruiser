use crate::theme::{GUTTER, LINE, Themed as _};
use crate::transcript::body::{Body, Content, Line};
use crate::transcript::{
    ADVANCE, Anchor, NUMBER, Painted, SIGN, code, numbered, visible_line, word,
};
use crate::widgets::{Move, Type as _};
use gpui::{
    Context, DispatchPhase, Div, HitboxBehavior, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Render, ScrollWheelEvent,
    Styled as _, Task, UniformListScrollHandle, Window, canvas, div, point, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

/// How many lines and columns one press of a key goes.
const STEP: f32 = 3.;
const ASIDE: f32 = 8.;

/// The lines of a diff. They are drawn like those in the conversation, but all are as high as the others, so that it does
/// not matter how many there are.
pub struct Diff {
    body: Body,
    /// The width of its line numbers.
    number: f32,
    scroll: UniformListScrollHandle,
    /// How far long lines are scrolled.
    left: Pixels,
    /// A line and a place in it. The second end is the one that moves.
    ends: Option<((usize, usize), (usize, usize))>,
    dragging: Option<(Point<Pixels>, Option<Task<()>>)>,
    painted: Rc<Painted<usize>>,
}

fn number(body: &Body) -> f32 {
    let numbers = body.rows.iter().flat_map(|row| match row.as_ref() {
        Content::Text(line) => [line.old, line.new],
        Content::Markdown(_) => [None, None],
    });
    let digits = numbers.flatten().max().map_or(1, |n| n.to_string().len());
    (digits as f32 * ADVANCE).max(NUMBER)
}

impl Diff {
    pub fn new(body: Body) -> Self {
        Self {
            number: number(&body),
            body,
            scroll: UniformListScrollHandle::new(),
            left: px(0.),
            ends: None,
            dragging: None,
            painted: Rc::default(),
        }
    }

    pub fn source(&self) -> &str {
        &self.body.source
    }

    fn line(&self, row: usize) -> Option<&Line> {
        match self.body.rows.get(row)?.as_ref() {
            Content::Text(line) => Some(line),
            Content::Markdown(_) => None,
        }
    }

    /// The same file again. What is at the top stays there: the numbers of the old side are the same as before.
    pub fn replace(&mut self, body: Body, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let top = (-offset.y / px(LINE)).max(0.) as usize;
        let old = |diff: &Self, from| {
            let mut rows = from..diff.body.rows.len();
            rows.find_map(|row| Some((row, diff.line(row)?.old?)))
        };
        let anchor = old(self, top);
        self.number = number(&body);
        self.body = body;
        self.ends = None;
        self.dragging = None;
        if top > 0
            && let Some((before, number)) = anchor
        {
            let lines = self.body.rows.len();
            let after = (0..lines).find(|row| self.line(*row).and_then(|l| l.old) >= Some(number));
            let after = after.unwrap_or(lines);
            offset.y += px((before as f32 - after as f32) * LINE);
            handle.set_offset(point(offset.x, offset.y.min(px(0.))));
        }
        cx.notify();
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
        let around = 2. * self.number + SIGN + GUTTER;
        (px(self.body.columns as f32 * ADVANCE + around) - width).max(px(0.))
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
            let line = &self.line(row)?.text;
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
            && let Some(line) = self.line(row)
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
        let line = self.line(row)?;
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
            self.number,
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
                    if by != px(0.) {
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
            self.body.rows.len(),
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
        let line = self.line(row).unwrap();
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
