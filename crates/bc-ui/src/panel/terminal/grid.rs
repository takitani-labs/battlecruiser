//! Puts the lines in sight on the screen, cell by cell: only so does every character stand in its column, whatever font
//! it is from.

use super::Terminal;
use super::boxes;
use super::inks::readable;
use super::lay::{Glyph, Ground, Laid, Mark, Rows, What, mono, shape};
use super::select::{cells, columns};
use crate::theme::{Palette, Themed as _, code_line, code_size};
use bc_proto::terminal::{Cursor, Row, Shape, Size};
use gpui::{
    App, BorderStyle, Bounds, ElementInputHandler, Entity, Global, Hsla, IntoElement,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, StrikethroughStyle, Styled as _,
    UnderlineStyle, Window, canvas, fill, outline, point, px, size,
};
use std::ops::Range;
use std::rc::Rc;

impl Global for Rows {}

/// Where the cells are.
#[derive(Clone, Copy)]
pub struct Cells {
    pub origin: Point<Pixels>,
    pub width: Pixels,
    pub size: Size,
}

impl Cells {
    /// Whole dots of the screen for each, so that a character looks the same in every column.
    fn new(bounds: Bounds<Pixels>, window: &Window) -> Self {
        let text = window.text_system();
        let mono = text.resolve_font(&mono(false, false));
        let width = text.advance(mono, px(code_size()), '0');
        let width = width.map_or(code_size() * 0.6, |size| size.width.into());
        let scale = window.scale_factor();
        let width = px((width * scale).round().max(1.) / scale);
        let fits = |all: Pixels, one: Pixels| (all / one).clamp(1., 1000.) as u16;
        let size = Size {
            columns: fits(bounds.size.width, width),
            rows: fits(bounds.size.height, px(code_line())),
        };
        Self {
            origin: bounds.origin,
            width,
            size,
        }
    }

    fn place(&self, columns: Range<u16>, row: u16) -> Bounds<Pixels> {
        let end = columns.end.min(self.size.columns);
        let width = self.width * f32::from(end.saturating_sub(columns.start));
        let corner = point(
            self.width * f32::from(columns.start),
            px(code_line()) * f32::from(row),
        );
        Bounds::new(self.origin + corner, size(width, px(code_line())))
    }

    pub fn cursor(&self, column: u16, row: u16) -> Bounds<Pixels> {
        self.place(column..column.saturating_add(1), row)
    }
}

/// Of the first row, from the top of the grid.
fn baseline(window: &Window) -> Pixels {
    let text = window.text_system();
    let mono = text.resolve_font(&mono(false, false));
    let (up, down) = (
        text.ascent(mono, px(code_size())),
        text.descent(mono, px(code_size())),
    );
    ((px(code_line()) - up - down.abs()) / 2. + up).round()
}

pub fn grid(view: Entity<Terminal>) -> impl IntoElement {
    let measured = view.clone();
    canvas(
        move |bounds, window, cx| {
            let cells = Cells::new(bounds, window);
            measured.update(cx, |view, cx| view.measured(cells, cx));
            cells
        },
        move |bounds, cells, window, cx| paint(&view, bounds, cells, window, cx),
    )
    .size_full()
}

fn paint(
    view: &Entity<Terminal>,
    bounds: Bounds<Pixels>,
    at: Cells,
    window: &mut Window,
    cx: &mut App,
) {
    let mut rows = std::mem::take(cx.default_global::<Rows>());
    let this = view.read(cx);
    let p = cx.palette();
    let lines = this.place.get().lines();
    let shown = lines.map(|line| this.row(line)).take(at.size.rows.into());
    let shown = rows.next(shown, (at.width, at.size.columns), p, window);
    let painter = Painter {
        at,
        p,
        baseline: baseline(window),
    };
    // In a layer nothing has to find out what it lies on.
    window.paint_layer(bounds, |window| painter.all(this, &shown, window));
    if this.is_live() {
        let handler = ElementInputHandler::new(bounds, view.clone());
        window.handle_input(&this.focus, handler, cx);
    }
    // Always, as the button can be up again before the next frame.
    let (to, end) = (view.clone(), view.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() && to.read(cx).selects() {
            to.update(cx, |view, cx| view.select_to(event.position, cx));
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() && end.read(cx).selects() {
            end.update(cx, |view, cx| view.stop_selecting(cx));
        }
    });
    cx.set_global(rows);
    view.update(cx, |view, _| view.painted());
}

struct Painter<'a> {
    at: Cells,
    p: &'a Palette,
    baseline: Pixels,
}

impl Painter<'_> {
    fn all(&self, view: &Terminal, rows: &[Rc<Laid>], window: &mut Window) {
        let placed = || (0..).zip(rows);
        self.grounds(placed().map(|(_, row)| &row.grounds[..]), window);
        let lines = view.place.get().lines();
        let range = view.selection.as_ref().map(|selection| &selection.range);
        let selected = |line| columns(range?, line);
        let ground = Rgba::from(self.p.selection);
        let grounds: Vec<Option<Ground>> = lines
            .clone()
            .take(rows.len())
            .map(|line| Some((selected(line)?, ground)))
            .collect();
        self.grounds(grounds.iter().map(Option::as_slice), window);

        let (cursor, active) = (view.cursor(), view.is_active(window));
        for ((place, row), line) in placed().zip(lines) {
            let cursor = cursor.filter(|(at, _)| *at == line);
            let cursor = cursor.map(|(_, cursor)| cursor);
            // It covers the character.
            let block = cursor.filter(|c| active && c.shape == Shape::Block);
            self.row(row, place, selected(line), block, window);
            if let Some(cursor) = cursor {
                self.cursor(cursor, view.row(line), row, place, active, window);
                self.marked(&view.marked, cursor.column, place, window);
            }
        }
    }

    fn grounds<'b>(&self, rows: impl Iterator<Item = &'b [Ground]>, window: &mut Window) {
        for (row, grounds) in (0..).zip(rows) {
            for (columns, color) in grounds {
                window.paint_quad(fill(self.at.place(columns.clone(), row), *color));
            }
        }
    }

    fn row(
        &self,
        row: &Laid,
        place: u16,
        selected: Option<Range<u16>>,
        covered: Option<Cursor>,
        window: &mut Window,
    ) {
        let is_selected = |column| selected.as_ref().is_some_and(|all| all.contains(&column));
        for mark in &row.marks {
            if let What::Drawn(c) = mark.what {
                boxes::paint(c, self.at.place(mark.columns(), place), mark.ink, window);
            } else if covered.is_none_or(|cursor| !mark.columns().contains(&cursor.column)) {
                let ink = match is_selected(mark.column) {
                    true => readable(mark.plain, self.p.selection.into()).into(),
                    false => mark.ink,
                };
                self.glyph(mark, place, ink, window);
            }
        }
        for stroke in &row.strokes {
            let line = self.at.place(stroke.columns.clone(), place);
            let down = if stroke.through { -4. } else { 2. };
            let at = line.origin + point(px(0.), self.baseline + px(down));
            let (thickness, color) = (px(1.), Some(stroke.ink));
            if stroke.through {
                let style = StrikethroughStyle { thickness, color };
                window.paint_strikethrough(at, line.size.width, &style);
            } else {
                let wavy = stroke.wavy;
                let style = UnderlineStyle {
                    thickness,
                    color,
                    wavy,
                };
                window.paint_underline(at, line.size.width, &style);
            }
        }
    }

    fn glyph(&self, mark: &Mark, place: u16, ink: Hsla, window: &mut Window) {
        let What::Glyph(Glyph {
            font,
            id,
            at,
            is_emoji,
        }) = mark.what
        else {
            return;
        };
        let down = px(code_line()) * f32::from(place) + self.baseline;
        let at = self.at.origin + point(at, down);
        // One that the font cannot draw stays a blank.
        let _ = match is_emoji {
            true => window.paint_emoji(at, font, id, px(code_size())),
            false => window.paint_glyph(at, font, id, px(code_size()), ink),
        };
    }

    fn cursor(
        &self,
        cursor: Cursor,
        row: Option<&Row>,
        laid: &Laid,
        place: u16,
        active: bool,
        window: &mut Window,
    ) {
        let under = row.and_then(|row| cells(row).find(|cell| cell.covers(cursor.column)));
        let (column, width) = under.map_or((cursor.column, 1), |cell| (cell.column, cell.width));
        let bounds = self.at.place(column..column.saturating_add(width), place);
        let (ink, thick) = (self.p.text, px(2.));
        if !active {
            window.paint_quad(outline(bounds, ink, BorderStyle::Solid));
            return;
        }
        match cursor.shape {
            Shape::Block => {
                window.paint_quad(fill(bounds, ink));
                let under = laid.marks.iter();
                for mark in under.filter(|mark| mark.columns().contains(&cursor.column)) {
                    match mark.what {
                        What::Drawn(c) => boxes::paint(c, bounds, self.p.display, window),
                        _ => self.glyph(mark, place, self.p.display, window),
                    }
                }
            }
            Shape::Beam => window.paint_quad(fill(
                Bounds {
                    size: size(thick, px(code_line())),
                    ..bounds
                },
                ink,
            )),
            Shape::Underline => {
                let at = point(bounds.left(), bounds.bottom() - thick);
                window.paint_quad(fill(Bounds::new(at, size(bounds.size.width, thick)), ink));
            }
        }
    }

    /// What the input method has not finished stands over the cursor.
    fn marked(&self, text: &str, column: u16, place: u16, window: &mut Window) {
        if text.is_empty() {
            return;
        }
        let shaped = shape(text, false, false, window);
        let mut bounds = self.at.cursor(column, place);
        bounds.size.width = shaped.width;
        let right = self.at.place(0..u16::MAX, place).right();
        bounds.origin.x = bounds
            .left()
            .min(right - shaped.width)
            .max(self.at.origin.x);
        window.paint_quad(fill(bounds, self.p.fill));
        let origin = bounds.origin + point(px(0.), self.baseline);
        for glyph in &shaped.glyphs {
            let at = origin + point(glyph.at, px(0.));
            let _ = window.paint_glyph(at, glyph.font, glyph.id, px(code_size()), self.p.text);
        }
        let line = UnderlineStyle {
            thickness: px(1.),
            color: Some(self.p.text),
            wavy: false,
        };
        window.paint_underline(origin + point(px(0.), px(2.)), shaped.width, &line);
    }
}
