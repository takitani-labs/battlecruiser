//! Draws the lines in sight, cell by cell: only so does every character stand in its column, whatever font it is from.
//! No line is shaped, and each character only once.

use super::Terminal;
use super::boxes;
use super::inks::{inks, readable};
use super::select::{Cell, cells, cells_of, columns, runs};
use crate::theme::{LINE, MONO, MONO_FONT, Palette, Themed as _};
use bc_proto::terminal::{Cursor, Row, Shape, Size};
use gpui::{
    App, BorderStyle, Bounds, ElementInputHandler, Entity, Font, FontId, FontStyle, FontWeight,
    Global, GlyphId, Hsla, IntoElement, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba,
    StrikethroughStyle, Styled as _, TextRun, UnderlineStyle, Window, canvas, fill, font, outline,
    point, px, size,
};
use std::collections::HashMap;
use std::ops::Range;

/// More characters than a screen full of Chinese has.
const MOST: usize = 10_000;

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
        let width = text.advance(mono, px(MONO), '0');
        let width = width.map_or(MONO * 0.6, |size| size.width.into());
        let scale = window.scale_factor();
        let width = px((width * scale).round().max(1.) / scale);
        let fits = |all: Pixels, one: Pixels| (all / one).clamp(1., 1000.) as u16;
        let size = Size {
            columns: fits(bounds.size.width, width),
            rows: fits(bounds.size.height, px(LINE)),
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
            px(LINE) * f32::from(row),
        );
        Bounds::new(self.origin + corner, size(width, px(LINE)))
    }

    pub fn cursor(&self, column: u16, row: u16) -> Bounds<Pixels> {
        self.place(column..column.saturating_add(1), row)
    }
}

struct Glyph {
    font: FontId,
    id: GlyphId,
    at: Pixels,
    is_emoji: bool,
}

struct Shaped {
    glyphs: Vec<Glyph>,
    width: Pixels,
}

/// Every character that was drawn, as the font has it.
#[derive(Default)]
struct Glyphs(HashMap<(char, bool, bool), Shaped>);
impl Global for Glyphs {}

fn mono(bold: bool, italic: bool) -> Font {
    Font {
        weight: if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..font(MONO_FONT)
    }
}

fn shape(text: &str, bold: bool, italic: bool, window: &Window) -> Shaped {
    let run = TextRun {
        len: text.len(),
        font: mono(bold, italic),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .layout_line(text, px(MONO), &[run], None);
    let glyphs = line.runs.iter().flat_map(|run| {
        run.glyphs.iter().map(|glyph| Glyph {
            font: run.font_id,
            id: glyph.id,
            at: glyph.position.x,
            is_emoji: glyph.is_emoji,
        })
    });
    Shaped {
        glyphs: glyphs.collect(),
        width: line.width,
    }
}

/// Of the first row, from the top of the grid.
fn baseline(window: &Window) -> Pixels {
    let text = window.text_system();
    let mono = text.resolve_font(&mono(false, false));
    let (up, down) = (text.ascent(mono, px(MONO)), text.descent(mono, px(MONO)));
    ((px(LINE) - up - down.abs()) / 2. + up).round()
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
    let mut glyphs = std::mem::take(cx.default_global::<Glyphs>());
    if glyphs.0.len() > MOST {
        glyphs.0.clear();
    }
    let this = view.read(cx);
    let mut painter = Painter {
        at,
        p: cx.palette(),
        baseline: baseline(window),
        glyphs: &mut glyphs,
    };
    // In a layer nothing has to find out what it lies on.
    window.paint_layer(bounds, |window| painter.all(this, window));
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
    cx.set_global(glyphs);
    view.update(cx, |view, _| view.painted());
}

struct Painter<'a> {
    at: Cells,
    p: &'a Palette,
    baseline: Pixels,
    glyphs: &'a mut Glyphs,
}

impl Painter<'_> {
    fn all(&mut self, view: &Terminal, window: &mut Window) {
        let cursor = view.cursor();
        let selected = view.selection.as_ref().map(|selection| &selection.range);
        for (place, line) in (0..self.at.size.rows).zip(view.place.get().lines()) {
            let blank = Row::default();
            let row = view.row(line).unwrap_or(&blank);
            let cursor = cursor
                .filter(|(at, _)| *at == line)
                .map(|(_, cursor)| cursor);
            let block = cursor.filter(|c| c.shape == Shape::Block && view.is_active(window));
            let selected = selected.and_then(|range| columns(range, line));
            self.row(row, place, selected, block.map(|c| c.column), window);
            if let Some(cursor) = cursor {
                self.cursor(cursor, row, place, view.is_active(window), window);
                self.marked(&view.marked, cursor.column, place, window);
            }
        }
    }

    /// Leaves out the character that the cursor covers.
    fn row(
        &mut self,
        row: &Row,
        place: u16,
        selected: Option<Range<u16>>,
        covered: Option<u16>,
        window: &mut Window,
    ) {
        let own = Rgba::from(self.p.display);
        let selection = Rgba::from(self.p.selection);
        let mut end = 0;
        for (from, run) in runs(row) {
            if from >= self.at.size.columns {
                break;
            }
            let to = from.saturating_add(run.columns);
            end = to;
            let inks = inks(&run.style, self.p);
            if let Some(ground) = inks.ground {
                window.paint_quad(fill(self.at.place(from..to, place), ground));
            }
            let selected = selected
                .as_ref()
                .map(|all| all.start.max(from)..all.end.min(to))
                .filter(|part| !part.is_empty());
            if let Some(selected) = &selected {
                window.paint_quad(fill(self.at.place(selected.clone(), place), selection));
            }
            if run.style.hidden {
                continue;
            }
            let ground = inks.ground.unwrap_or(own);
            let ink = Hsla::from(readable(inks.ink, ground));
            let over = selected.map(|part| (part, Hsla::from(readable(inks.ink, selection))));
            for cell in cells_of(from, run) {
                if cell.end() > self.at.size.columns {
                    break;
                }
                if cell.text == " " || covered.is_some_and(|at| cell.covers(at)) {
                    continue;
                }
                let ink = match &over {
                    Some((part, over)) if part.contains(&cell.column) => *over,
                    _ if cell.text.starts_with(boxes::is_drawn) => inks.ink.into(),
                    _ => ink,
                };
                self.cell(&cell, place, ink, window);
            }
            let line = self.at.place(from..to, place);
            let at = |down: f32| line.origin + point(px(0.), self.baseline + px(down));
            if let Some(under) = run.style.underline {
                let style = UnderlineStyle {
                    thickness: px(1.),
                    color: Some(inks.line.map_or(ink, |line| readable(line, ground).into())),
                    wavy: under.wavy,
                };
                window.paint_underline(at(2.), line.size.width, &style);
            }
            if run.style.strike {
                let style = StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(ink),
                };
                window.paint_strikethrough(at(-4.), line.size.width, &style);
            }
        }
        if let Some(selected) = selected.filter(|all| all.end > end) {
            let rest = selected.start.max(end)..selected.end;
            window.paint_quad(fill(self.at.place(rest, place), selection));
        }
    }

    fn cell(&mut self, cell: &Cell, place: u16, ink: Hsla, window: &mut Window) {
        let bounds = self.at.place(cell.column..cell.end(), place);
        let mut chars = cell.text.chars();
        let Some(first) = chars.next() else { return };
        if boxes::is_drawn(first) && boxes::paint(first, bounds, ink, window) {
            return;
        }
        let (bold, italic) = (cell.style.bold, cell.style.italic);
        let marked;
        let shaped = if chars.next().is_some() {
            marked = shape(cell.text, bold, italic, window);
            &marked
        } else {
            let shape = || shape(cell.text, bold, italic, window);
            self.glyphs
                .0
                .entry((first, bold, italic))
                .or_insert_with(shape)
        };
        let origin = bounds.origin + point((bounds.size.width - shaped.width) / 2., self.baseline);
        glyphs(shaped, origin, ink, window);
    }

    fn cursor(&mut self, cursor: Cursor, row: &Row, place: u16, active: bool, window: &mut Window) {
        let under = cells(row).find(|cell| cell.covers(cursor.column));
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
                if let Some(cell) = under.filter(|cell| !cell.style.hidden) {
                    self.cell(&cell, place, self.p.display, window);
                }
            }
            Shape::Beam => window.paint_quad(fill(
                Bounds {
                    size: size(thick, px(LINE)),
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
        glyphs(&shaped, origin, self.p.text, window);
        let line = UnderlineStyle {
            thickness: px(1.),
            color: Some(self.p.text),
            wavy: false,
        };
        window.paint_underline(origin + point(px(0.), px(2.)), shaped.width, &line);
    }
}

fn glyphs(shaped: &Shaped, origin: Point<Pixels>, ink: Hsla, window: &mut Window) {
    for glyph in &shaped.glyphs {
        let at = origin + point(glyph.at, px(0.));
        // One that the font cannot draw stays a blank.
        let _ = match glyph.is_emoji {
            true => window.paint_emoji(at, glyph.font, glyph.id, px(MONO)),
            false => window.paint_glyph(at, glyph.font, glyph.id, px(MONO), ink),
        };
    }
}
