use super::{AGENT, Draw};
use crate::theme::{
    CONTROL, Palette, SMALL, code_advance, code_line, column, letter, scaled, tall, text_font,
};
use crate::transcript::body::{Content, Line, RETURN};
use crate::transcript::document::{Marker, Segment, Shape, columns};
use crate::transcript::rows::{Key, Kind, Row};
use crate::widgets::Type as _;
use bc_proto::Format;
use gpui::{
    DispatchPhase, Div, HitboxBehavior, Hsla, InteractiveElement as _, ParentElement as _, Pixels,
    ScrollWheelEvent, StatefulInteractiveElement as _, Styled as _, canvas, div,
    prelude::FluentBuilder as _, px,
};
use pulldown_cmark::Alignment;

/// The digits of the numbers of lines that always have room, and the width of the sign of a line.
pub(crate) const DIGITS: usize = 5;
pub(crate) const SIGN: f32 = 26.;

/// The width of the number of a line.
pub(crate) fn number() -> f32 {
    DIGITS as f32 * code_advance()
}

/// How wide each letter of code in an answer is.
fn wide() -> f32 {
    letter(13.)
}

impl Draw<'_, '_> {
    pub(super) fn markdown(&self, segment: &Segment, thinking: bool, last: bool) -> Div {
        let p = self.p;
        let (key, index) = match self.row.key {
            Key::Answer(id, n) => (Key::Answer(id, segment.block), n),
            Key::Body(id, n) => (Key::Body(id, segment.block), n),
            _ => return div(),
        };
        let first = index == segment.block;
        // What an agent was asked and wrote is quieter than the conversation.
        let part = matches!(self.row.key, Key::Body(..));
        let height = tall(if part { 20. } else { 24. });

        let content = match &segment.shape {
            Shape::Rule => div().my(px(6.)).h(px(1.)).bg(p.line),
            Shape::Prose(level) => {
                let size = match level {
                    1 => 20.,
                    2 => 18.,
                    _ => 16.,
                };
                self.plain()
                    .min_h(px(height))
                    .when(*level > 0, |d| d.bold().read(size, size * 1.5))
            }
            Shape::Code { columns, .. } if self.view.code.is_some() => {
                let n = index + 1;
                let digits = self.view.rows.len().ilog10() + 1;
                let marked = self
                    .view
                    .lines
                    .is_some_and(|(first, last)| (first..=last).contains(&(n as u32)));
                let number = div()
                    .debug_selector(move || format!("line {n}"))
                    .flex_none()
                    .w(px(digits as f32 * wide()))
                    .text_right()
                    .text_color(p.text_3)
                    .child(n.to_string());
                let line = div()
                    .flex()
                    .px(px(12.))
                    .gap(px(12.))
                    .code()
                    .read13()
                    .whitespace_nowrap()
                    .bg(p.well)
                    .when(marked, |d| {
                        d.bg(p.found).debug_selector(move || format!("named {n}"))
                    })
                    .child(number)
                    .child(div().flex_1().min_w_0().child(self.mono_line(
                        key,
                        *columns,
                        0,
                        wide(),
                        tall(20.),
                    )));
                return self.copy_on_hover(line.relative(), key, first);
            }
            Shape::Code { columns, .. } => div()
                .bg(p.well)
                .px(px(12.))
                .code()
                .read13()
                .when(first, |d| d.pt(px(12.)).rounded_t(px(CONTROL)))
                .when(segment.last, |d| d.pb(px(12.)).rounded_b(px(CONTROL)))
                .child(self.mono_line(key, *columns, 0, wide(), tall(20.))),
            Shape::Table { columns, cells } => {
                let offset = self.view.horizontal.get(&key).copied().unwrap_or_default();
                // Wide columns share what there is and wrap. The table scrolls when that leaves them too narrow.
                let (mut origin, mut left, mut natural) = (px(0.), px(0.), px(0.));
                let mut line = div()
                    .flex()
                    .flex_none()
                    .when(first, |d| d.bold().bg(p.well).rounded_t(px(CONTROL)));
                for ((width, align), r) in columns.iter().zip(cells) {
                    let right = left + least(*width);
                    if right <= offset {
                        (origin, left) = (right, right);
                        continue;
                    }
                    if left > offset + self.width {
                        break;
                    }
                    line = line.child(
                        div()
                            .flex()
                            .flex_basis(px(scaled(*width as f32)))
                            .flex_shrink_1()
                            .min_w(least(*width))
                            .px(px(10.))
                            .py(px(4.))
                            .when(*align == Alignment::Right, |d| d.justify_end())
                            .when(*align == Alignment::Center, |d| d.justify_center())
                            .child(self.range(r.clone())),
                    );
                    natural += px(scaled(*width as f32));
                    left = right;
                }
                self.sideways(
                    key,
                    columns.iter().map(|(width, _)| least(*width)).sum(),
                    line.w(natural)
                        .max_w_full()
                        .min_w(left - origin)
                        .border_b_1()
                        .border_color(p.line),
                    origin,
                )
            }
        };
        let mut body = div().w_full().flex().min_w_0();
        let indent = (segment.indent.min(5) * 24 + segment.quotes.min(5) * 12) as f32;
        if let Some(marker) = &segment.marker {
            let label = match marker {
                Marker::Dot => div().size(px(5.)).rounded_full().bg(p.point),
                Marker::Number(n) => div().flex_none().child(format!("{n}.")),
                Marker::Task(checked) => div()
                    .size(px(16.))
                    .rounded(px(SMALL))
                    .border_1()
                    .border_color(p.edge)
                    .when(*checked, |d| {
                        d.border_color(p.point).child(crate::widgets::icon(
                            "icons/check.svg",
                            14.,
                            p.point,
                        ))
                    }),
            };
            body = body.child(
                div()
                    .w(px(indent))
                    .h(px(height))
                    .pr(px(6.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .items_center()
                    .text_color(p.point)
                    .child(label),
            );
        } else {
            body = body.pl(px(indent));
        }
        let mut inner = div().flex_1().min_w_0().relative().child(content);
        if matches!(segment.shape, Shape::Code { .. }) {
            inner = self.copy_on_hover(inner, key, first);
        } else if let Key::Body(id, _) = self.row.key {
            inner = self.copy_on_hover(
                inner,
                Key::Body(id, 0),
                matches!(self.row.kind, Kind::Part { first: true, .. }),
            );
        }
        let mut body = body.child(inner);
        if segment.quotes > 0 {
            let x = segment.indent.min(5) as f32 * 24.;
            body = body.relative().child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(x))
                    .w(px(2.))
                    .bg(p.edge),
            );
        }
        let prose = matches!(segment.shape, Shape::Prose(_) | Shape::Rule);
        let text = div()
            .px(px(8.))
            .prose()
            .when(thinking || segment.quotes > 0, |d| d.text_color(p.text_2))
            .pt(px(if index == 0 {
                if part || thinking { 8. } else { 16. }
            } else if segment.gap {
                12.
            } else {
                0.
            }))
            .when(last, |d| d.pb(px(if thinking { 4. } else { 8. })))
            .child(
                div()
                    .when(prose, |d| d.max_w(px(column(self.cx) - 40.)))
                    .child(body),
            );
        if !part {
            return text;
        }
        // The line begins under the middle of the agent's icon.
        let text = text.read13().text_color(p.text_2);
        let text = text.pl(px(AGENT - 17.)).border_l_1().border_color(p.edge);
        div().pl(px(24.)).when(last, |d| d.pb(px(12.))).child(text)
    }

    pub(super) fn part(
        &self,
        line: &Line,
        first: bool,
        last: bool,
        columns: usize,
        numbers: bool,
    ) -> Div {
        let p = self.p;
        let Key::Body(id, _) = self.row.key else {
            return div();
        };
        let key = Key::Body(id, 0);
        let pad = px(if line.kind == Format::Diff { 4. } else { 6. });
        let mut well = div()
            .w_full()
            .code()
            .bg(p.well)
            .relative()
            .text_color(p.text)
            .when(first, |d| d.pt(pad).rounded_t(px(CONTROL)))
            .when(last, |d| d.pb(pad).rounded_b(px(CONTROL)));
        well = match line.kind {
            Format::Command => well
                .px(px(12.))
                .flex()
                .min_w_0()
                .when(first, |d| {
                    d.child(div().flex_none().text_color(p.title).child("$ "))
                })
                .child(self.plain().flex_1().min_h(px(code_line()))),
            Format::Diff | Format::Source { .. } => {
                let (bg, ink, num) = colours(line.sign, p);
                let shown = |n: Option<u64>| {
                    div()
                        .w(px(number()))
                        .flex_none()
                        .text_right()
                        .text_color(num)
                        .children(n.map(|n| n.to_string()))
                };
                let diff = line.kind == Format::Diff;
                let row = div()
                    .w_full()
                    .flex()
                    .h(px(code_line()))
                    .bg(bg)
                    .whitespace_nowrap()
                    .when(diff && numbers, |d| d.child(shown(line.old)))
                    .when(numbers, |d| d.child(shown(line.new)))
                    .child(
                        div()
                            .w(px(if diff { SIGN } else { 12. }))
                            .flex_none()
                            // GPUI paints no ground under centred text.
                            .flex()
                            .justify_center()
                            .text_color(ink)
                            .children(line.sign.map(|c| self.marked(c.to_string().into(), 0, &[]))),
                    )
                    .child(div().flex_1().min_w_0().child(self.mono_line(
                        key,
                        columns,
                        usize::from(line.sign.is_some()),
                        code_advance(),
                        code_line(),
                    )));
                well.child(row)
            }
            _ => {
                well.px(px(12.))
                    .child(self.mono_line(key, columns, 0, code_advance(), code_line()))
            }
        };
        well = self.copy_on_hover(well, key, first);
        div()
            .px(px(8.))
            .when(first, |d| d.pt(px(2.)))
            .when(last, |d| d.pb(px(6.)))
            .child(well)
    }

    fn copy_on_hover(&self, block: Div, group: Key, first: bool) -> Div {
        let block = block.child(self.view.frame.block(group));
        if !first || self.view.hovered != Some(group) {
            return block;
        }
        let button = div()
            .id("copy-text")
            .rounded(px(SMALL))
            .py(px(4.))
            .absolute()
            .top(px(2.))
            .right(px(4.))
            .px(px(6.))
            .font_family(text_font())
            .t12()
            .text_color(self.p.text_2)
            .bg(self.p.raised)
            .hover(|s| s.text_color(self.p.text))
            .child("Copy")
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(
                self.cx
                    .listener(move |this, _, _, cx| this.copy_key(group, cx)),
            );
        block.child(button)
    }

    fn mono_line(&self, key: Key, columns: usize, base: usize, advance: f32, height: f32) -> Div {
        let offset = self.view.horizontal.get(&key).copied().unwrap_or_default();
        let left = (offset / px(advance)) as usize;
        let text = self.row.text().get(base..).unwrap_or_default();
        let room = (self.width / px(advance)).ceil() as usize;
        let (range, origin) = visible_line(text, left, room);
        let whole = range.end == text.len();
        let mut line = self
            .range(base + range.start..base + range.end)
            .flex_none()
            .whitespace_nowrap();
        if let Kind::Part { content, .. } = &self.row.kind
            && matches!(content.as_ref(), Content::Text(line) if line.returns)
            && whole
        {
            let end = div().debug_selector(|| "return".into());
            let end = end.text_color(self.p.text_3).child(RETURN);
            line = div().flex_none().flex().child(line).child(end);
        }
        self.sideways(
            key,
            px(columns as f32 * advance),
            line,
            px(origin as f32 * advance),
        )
        .h(px(height))
    }

    fn sideways(&self, key: Key, width: Pixels, child: Div, origin: Pixels) -> Div {
        let offset = self.view.horizontal.get(&key).copied().unwrap_or_default();
        let view = self.cx.weak_entity();
        div()
            .relative()
            .flex()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .child(child.ml(origin - offset))
            .child(
                canvas(
                    |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                    move |bounds, hit, window, cx| {
                        let max = (width - bounds.size.width).max(px(0.));
                        if offset > max {
                            cx.defer(move |cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.horizontal.insert(key, max);
                                    cx.notify();
                                });
                            });
                            return;
                        }
                        if max == px(0.) {
                            return;
                        }
                        // The list handles the bubble phase before its children.
                        window.on_mouse_event(move |e: &ScrollWheelEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture || !hit.should_handle_scroll(window)
                            {
                                return;
                            }
                            let delta = e.delta.pixel_delta(px(20.));
                            let dx = if e.modifiers.shift && delta.x == px(0.) {
                                delta.y
                            } else {
                                delta.x
                            };
                            if dx != px(0.) {
                                let _ = view.update(cx, |this, cx| {
                                    let x = this.horizontal.entry(key).or_default();
                                    *x = (*x - dx).clamp(px(0.), max);
                                    cx.stop_propagation();
                                    cx.notify();
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

/// The block that can move sideways around this place of a row, and how far in it that is.
pub(crate) fn aside(row: &Row, at: usize) -> Option<(Key, Pixels)> {
    let after = |advance: f32| {
        let before = row.text().get(..at).unwrap_or_default();
        let column = columns(before).last().map_or(0, |(_, column)| column);
        px(column as f32 * advance)
    };
    if let Some(segment) = row.segment() {
        let block = match row.key {
            Key::Answer(id, _) => Key::Answer(id, segment.block),
            Key::Body(id, _) => Key::Body(id, segment.block),
            _ => return None,
        };
        return match &segment.shape {
            Shape::Code { .. } => Some((block, after(wide()))),
            Shape::Table { columns, cells } => {
                let before = cells.iter().take_while(|cell| cell.end < at).count();
                let widths = columns.iter().take(before).map(|(width, _)| least(*width));
                Some((block, widths.sum()))
            }
            Shape::Prose(_) | Shape::Rule => None,
        };
    }
    match (&row.kind, row.key) {
        (Kind::Part { content, .. }, Key::Body(id, _)) => match content.as_ref() {
            Content::Text(line) if line.kind != Format::Command => {
                Some((Key::Body(id, 0), after(code_advance())))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The least width of a column in a table.
fn least(natural: usize) -> Pixels {
    px(scaled(natural.min(160) as f32))
}

/// The ground, the sign and the numbers of a line in a diff.
pub(crate) fn colours(sign: Option<char>, p: &Palette) -> (Hsla, Hsla, Hsla) {
    match sign {
        Some('+') => (p.add_ground, p.add, p.text_2),
        Some('-') => (p.del_ground, p.del, p.text_2),
        _ => (p.well, p.text_3, p.text_3),
    }
}

/// The bytes to draw of a line that is scrolled to the column `left` and has room for this many, and the column where
/// they begin.
pub(crate) fn visible_line(
    text: &str,
    left: usize,
    room: usize,
) -> (std::ops::Range<usize>, usize) {
    let (mut start, mut origin) = (0, 0);
    for (byte, column) in columns(text) {
        if column > left.saturating_add(room) {
            return (start..byte, origin);
        }
        // GPUI computes tab stops from the beginning of the string it shapes.
        if column <= left && column.is_multiple_of(4) && byte < text.len() {
            (start, origin) = (byte, column);
        }
    }
    (start..text.len(), origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolled_lines_start_at_a_tab_stop() {
        let line = "a\t界界\tend";
        for (left, byte, column) in [(3, 0, 0), (7, 2, 4), (10, 8, 8), (12, 9, 12)] {
            assert_eq!(visible_line(line, left, 128), (byte..line.len(), column));
        }
        let line = format!("a{}end", "界".repeat(300));
        assert_eq!(visible_line(&line, 590, 128), (0..line.len(), 0));
    }
}
