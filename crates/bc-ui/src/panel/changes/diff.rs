mod lines;

use crate::theme::{Themed as _, code_advance, code_line};
use crate::transcript::word;
use crate::widgets::Move;
use gpui::{
    App, AppContext as _, Context, CursorStyle, DispatchPhase, HitboxBehavior,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, Pixels, Point, Render, ScrollWheelEvent, Styled as _, Task,
    UniformListScrollHandle, Window, canvas, div, point, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
pub use lines::Lines;
use std::ops::Range;
use std::time::Duration;

/// How many lines and columns one press of a key goes.
const STEP: f32 = 3.;
const ASIDE: f32 = 8.;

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
    #[cfg(test)]
    drawn: usize,
}

impl Diff {
    pub fn new(lines: Lines) -> Self {
        Self {
            lines,
            scroll: UniformListScrollHandle::new(),
            left: px(0.),
            ends: None,
            dragging: None,
            #[cfg(test)]
            drawn: 0,
        }
    }

    pub fn source(&self) -> &str {
        self.lines.source()
    }

    /// The same file again. What is at the top stays there.
    pub fn replace(&mut self, lines: Lines, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let top = (-offset.y / px(code_line())).max(0.) as usize;
        if top > 0 {
            let now = self.lines.place(top, &lines);
            offset.y += px((top as f32 - now as f32) * code_line());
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
        let page = handle.bounds().size.height - px(code_line());
        let end = handle.max_offset().y;
        let y = -handle.offset().y;
        let y = match to {
            Move::First => px(0.),
            Move::Last => end,
            Move::Up => y - px(STEP * code_line()),
            Move::Down => y + px(STEP * code_line()),
            Move::PageUp => y - page,
            Move::PageDown => y + page,
        };
        handle.set_offset(point(handle.offset().x, -y.clamp(px(0.), end)));
        cx.notify();
    }

    /// How far the longest line reaches beyond the edge.
    fn most(&self) -> Pixels {
        let width = self.scroll.0.borrow().base_handle.bounds().size.width;
        (self.lines.width() - width).max(px(0.))
    }

    pub fn aside(&mut self, right: bool, cx: &mut Context<Self>) {
        let by = px(ASIDE * code_advance());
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

    /// The line and the place in it under the pointer, or the one next to it.
    fn at(
        &self,
        to: Point<Pixels>,
        near: bool,
        window: &Window,
        cx: &App,
    ) -> Option<(usize, usize)> {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let bounds = handle.bounds();
        let y = to.y.clamp(bounds.top(), bounds.bottom()) - bounds.top() - handle.offset().y;
        let row = (y / px(code_line())).max(0.) as usize;
        if !near && row >= self.lines.len() {
            return None;
        }
        let row = row.min(self.lines.len().checked_sub(1)?);
        let shown = (self.lines).text(row, self.left, &(0..0), window, cx.palette())?;
        let x = to.x - bounds.left() - shown.x;
        let inside = x >= px(0.) && x < shown.text.width();
        // What stands for the end of a line is no part of its text.
        let len = self.lines.get(row)?.text.len();
        let at = (shown.from + shown.text.closest_index_for_x(x)).min(len);
        (near || inside).then_some((row, at))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.ends = self.at(event.position, true, window, cx).map(|at| (at, at));
        self.dragging = None;
        if event.click_count == 1 {
            self.dragging = Some((event.position, None));
        } else if let Some((row, at)) = self.at(event.position, false, window, cx)
            && let Some(line) = self.lines.get(row)
        {
            let word = word(&line.text, at, event.click_count > 2);
            self.ends = Some(((row, word.start), (row, word.end)));
        }
        cx.notify();
    }

    fn extend(&mut self, to: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if let Some(at) = self.at(to, true, window, cx)
            && let Some((_, end)) = &mut self.ends
            && *end != at
        {
            *end = at;
            cx.notify();
        }
    }

    fn drag(&mut self, to: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.dragging.is_none() {
            return;
        }
        self.extend(to, window, cx);
        let bounds = self.scroll.0.borrow().base_handle.bounds();
        let outside = to.y < bounds.top() || to.y > bounds.bottom();
        let running = self.dragging.take().and_then(|(_, scroll)| scroll);
        let scroll = outside.then(|| running.unwrap_or_else(|| self.follow(window, cx)));
        self.dragging = Some((to, scroll));
    }

    /// Scrolls for as long as the pointer is held above or below the lines.
    fn follow(&self, window: &Window, cx: &Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let step = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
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
                this.extend(to, window, cx);
            };
            loop {
                let frame = Duration::from_millis(16);
                cx.background_executor().timer(frame).await;
                if this.update_in(cx, step).is_err() {
                    break;
                }
            }
        })
    }

    fn row(&self, row: usize, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let selected =
            (self.lines.get(row)).map_or(0..0, |line| self.selected(row, line.text.len()));
        let line = (self.lines).row(row, self.left, &selected, window, cx.palette());
        canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                if let Some(line) = line {
                    line.paint(bounds, window, cx);
                }
            },
        )
        .w_full()
        .h(px(code_line()))
    }

    /// Hears of the pointer before the list does, which would take a turn of the wheel to the side for one up or down.
    fn listener(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hit, window, _| {
                window.set_cursor_style(CursorStyle::IBeam, &hit);
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && e.dragging() {
                        let _ = moved.update(cx, |this, cx| this.drag(e.position, window, cx));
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.left = self.left.min(self.most());
        let lines = uniform_list(
            "diff",
            self.lines.len(),
            cx.processor(|this, range: Range<usize>, window, cx| {
                #[cfg(test)]
                {
                    this.drawn = range.len();
                }
                range.map(|row| this.row(row, window, cx)).collect()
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
        let row = (y / px(code_line())) as usize;
        let line = self.lines.get(row).unwrap();
        (
            line.new,
            line.text.to_string(),
            y - px(row as f32 * code_line()),
        )
    }

    pub fn left(&self) -> Pixels {
        self.left
    }

    pub fn drawn(&self) -> usize {
        self.drawn
    }

    pub fn tokens(&self, row: usize) -> &[crate::code::Span] {
        &self.lines.get(row).unwrap().tokens
    }

    /// The text of a line as it is drawn.
    pub fn text(&self, row: usize, window: &Window, cx: &App) -> String {
        let shown = (self.lines).text(row, self.left, &(0..0), window, cx.palette());
        shown.unwrap().text.text.to_string()
    }

    /// Where the pointer has to be for this place in the text.
    pub fn place(&self, row: usize, at: usize, window: &Window, cx: &App) -> Point<Pixels> {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let shown = (self.lines).text(row, self.left, &(0..0), window, cx.palette());
        let shown = shown.unwrap();
        let x = shown.x + shown.text.x_for_index(at - shown.from) + px(1.);
        let y = handle.offset().y + px(row as f32 * code_line() + 5.);
        handle.bounds().origin + point(x, y)
    }
}
