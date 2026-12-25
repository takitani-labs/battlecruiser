//! What a row looks like: each character in its column and its colours. That stays as it is until the row changes, so a
//! frame only has to put it on the screen.

use super::boxes;
use super::inks::{bytes, exact, inks, readable};
use super::select::{Cell, cells_of, runs};
use crate::theme::{MONO, MONO_FONT, Palette};
use bc_proto::terminal::Row;
use gpui::{
    Font, FontId, FontStyle, FontWeight, GlyphId, Hsla, Pixels, Rgba, TextRun, Window, font, px,
};
use rustc_hash::{FxBuildHasher, FxHashMap};
use std::hash::BuildHasher as _;
use std::ops::Range;
use std::rc::Rc;

/// More characters than a screen full of Chinese has.
const MOST: usize = 10_000;

/// Columns of one colour.
pub type Ground = (Range<u16>, Rgba);

#[derive(Default)]
pub struct Laid {
    /// From the left. Not those that look like the panel.
    pub grounds: Vec<Ground>,
    pub marks: Vec<Mark>,
    pub strokes: Vec<Stroke>,
}

/// A glyph, or a character that we draw.
pub struct Mark {
    pub column: u16,
    pub width: u16,
    pub ink: Hsla,
    /// Before it was made readable on its ground. A selection is another one.
    pub plain: Rgba,
    pub what: What,
}

pub enum What {
    /// `at` is from the left of the row.
    Glyph {
        font: FontId,
        id: GlyphId,
        at: Pixels,
        is_emoji: bool,
    },
    /// One, or as many as there is width for.
    Drawn(char),
}

/// Under the text, or through it.
pub struct Stroke {
    pub columns: Range<u16>,
    pub ink: Hsla,
    pub wavy: bool,
    pub through: bool,
}

impl Mark {
    pub fn columns(&self) -> Range<u16> {
        self.column..self.column.saturating_add(self.width)
    }

    /// Whether that character there would only make this one wider.
    fn goes_on(&self, column: u16, ink: Hsla, c: char) -> bool {
        let is_same = matches!(self.what, What::Drawn(own) if own == c) && self.ink == ink;
        is_same && self.columns().end == column && boxes::is_level(c)
    }
}

pub struct Glyph {
    pub font: FontId,
    pub id: GlyphId,
    pub at: Pixels,
    pub is_emoji: bool,
}

pub struct Shaped {
    pub glyphs: Vec<Glyph>,
    pub width: Pixels,
}

/// Width of a cell, columns, and the ground of the panel, which stands for all colours.
type Look = (Pixels, u16, Hsla);

/// What the last frame showed, by the hash of each row, and every character that was drawn, as the font has it.
#[derive(Default)]
pub struct Rows {
    look: Option<Look>,
    laid: FxHashMap<u64, (Row, Rc<Laid>)>,
    chars: Chars,
}

type Chars = FxHashMap<(char, bool, bool), Shaped>;

impl Rows {
    /// Those of the next frame. Only what was not there in the last one has to be laid out.
    pub fn next<'a>(
        &mut self,
        rows: impl Iterator<Item = Option<&'a Row>>,
        (width, columns): (Pixels, u16),
        p: &Palette,
        window: &Window,
    ) -> Vec<Rc<Laid>> {
        let look = Some((width, columns, p.display));
        let mut last = std::mem::take(&mut self.laid);
        if self.look != look {
            last.clear();
            self.look = look;
        }
        if self.chars.len() > MOST {
            self.chars.clear();
        }
        let blank = Rc::default();
        let mut laid = |row: Option<&Row>| {
            let Some(row) = row.filter(|row| !row.runs.is_empty()) else {
                return Rc::clone(&blank);
            };
            let hash = FxBuildHasher.hash_one(row);
            let is_same = |known: &&(Row, Rc<Laid>)| known.0 == *row;
            if let Some((_, laid)) = self.laid.get(&hash).filter(is_same) {
                return Rc::clone(laid);
            }
            let known = last.remove(&hash).filter(|known| is_same(&known));
            let known = known.unwrap_or_else(|| {
                let laid = lay(row, width, columns, p, &mut self.chars, window);
                (row.clone(), laid.into())
            });
            let laid = Rc::clone(&known.1);
            self.laid.insert(hash, known);
            laid
        };
        rows.map(&mut laid).collect()
    }
}

#[cfg(test)]
thread_local!(pub static LAID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

fn lay(
    row: &Row,
    width: Pixels,
    columns: u16,
    p: &Palette,
    chars: &mut Chars,
    window: &Window,
) -> Laid {
    #[cfg(test)]
    LAID.set(LAID.get() + 1);
    let own = exact(bytes(p.display));
    let mut laid = Laid::default();
    for (from, run) in runs(row) {
        if from >= columns {
            break;
        }
        let to = from.saturating_add(run.columns).min(columns);
        let inks = inks(&run.style, p);
        let ground = inks.ground.unwrap_or(own);
        match laid.grounds.last_mut() {
            _ if ground == own => {}
            Some((all, color)) if all.end == from && *color == ground => all.end = to,
            _ => laid.grounds.push((from..to, ground)),
        }
        if run.style.hidden {
            continue;
        }
        let ink = Hsla::from(readable(inks.ink, ground));
        for cell in cells_of(from, run).take_while(|cell| cell.end() <= columns) {
            if cell.text == " " {
                continue;
            }
            let mark = |ink, what| Mark {
                column: cell.column,
                width: cell.width,
                ink,
                plain: inks.ink,
                what,
            };
            let picture = cell.text.chars().next().filter(|c| boxes::is_picture(*c));
            let ink = picture.map_or(ink, |_| inks.ink.into());
            if let Some(c) = picture.filter(|c| boxes::is_drawn(*c)) {
                match laid.marks.last_mut() {
                    Some(last) if last.goes_on(cell.column, ink, c) => last.width += cell.width,
                    _ => laid.marks.push(mark(ink, What::Drawn(c))),
                }
                continue;
            }
            let marked;
            let shaped = match only(&cell) {
                Some(c) => chars
                    .entry((c, run.style.bold, run.style.italic))
                    .or_insert_with(|| shape(cell.text, run.style.bold, run.style.italic, window)),
                None => {
                    marked = shape(cell.text, run.style.bold, run.style.italic, window);
                    &marked
                }
            };
            // One of another font can be wider or narrower than its cells.
            let left = width * f32::from(cell.column)
                + (width * f32::from(cell.width) - shaped.width) / 2.;
            laid.marks.extend(shaped.glyphs.iter().map(|glyph| {
                let what = What::Glyph {
                    font: glyph.font,
                    id: glyph.id,
                    at: left + glyph.at,
                    is_emoji: glyph.is_emoji,
                };
                mark(ink, what)
            }));
        }
        let stroke = |ink, wavy, through| Stroke {
            columns: from..to,
            ink,
            wavy,
            through,
        };
        laid.strokes.extend(run.style.underline.map(|under| {
            let ink = inks.line.map_or(ink, |line| readable(line, ground).into());
            stroke(ink, under.wavy, false)
        }));
        laid.strokes
            .extend(run.style.strike.then(|| stroke(ink, false, true)));
    }
    laid
}

/// The character of a cell without marks.
fn only(cell: &Cell) -> Option<char> {
    let mut chars = cell.text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

pub fn mono(bold: bool, italic: bool) -> Font {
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

pub fn shape(text: &str, bold: bool, italic: bool, window: &Window) -> Shaped {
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

/// Columns and rows of one colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub columns: Range<u16>,
    pub rows: Range<u16>,
    pub color: Rgba,
}

/// The grounds of all rows, each as high as it goes.
pub fn areas<'a>(rows: impl Iterator<Item = &'a [Ground]>) -> Vec<Area> {
    let mut all = vec![];
    let mut open: Vec<Area> = vec![];
    for (row, grounds) in (0u16..).zip(rows) {
        let mut above = std::mem::take(&mut open).into_iter().peekable();
        for (columns, color) in grounds {
            while let Some(ends) = above.next_if(|area| area.columns.start < columns.start) {
                all.push(ends);
            }
            let same = above.next_if(|area| area.columns == *columns && area.color == *color);
            let mut area = same.unwrap_or_else(|| Area {
                columns: columns.clone(),
                rows: row..row,
                color: *color,
            });
            area.rows.end = row + 1;
            open.push(area);
        }
        all.extend(above);
    }
    all.extend(open);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::terminal::{Color, Run, Style};
    use gpui::{TestAppContext, rgb};
    use gpui_component::theme::ThemeMode;

    #[gpui::test]
    fn neighbours_of_one_ground_are_one_piece(cx: &mut TestAppContext) {
        let p = Palette::new(ThemeMode::Dark);
        let run = |text: &str, back: Option<Color>, bold: bool| Run {
            columns: text.len() as u16,
            text: text.into(),
            wide: false,
            style: Style {
                back,
                bold,
                ..Style::default()
            },
        };
        let [r, g, b] = bytes(p.display);
        let red = Some(Color::Rgb(200, 0, 0));
        let row = Row {
            runs: vec![
                run("ab", None, false),
                run("cd", red, false),
                run("e f", red, true),
                run("g", Some(Color::Rgb(r, g, b)), false),
                run("hi", red, false),
            ],
            continues: false,
        };
        let cx = cx.add_empty_window();
        let laid = cx.update(|window, _| {
            // The last column is not in sight.
            lay(&row, px(8.), 9, &p, &mut Chars::default(), window)
        });
        assert_eq!(laid.grounds, [(2..7, rgb(0xc80000)), (8..9, rgb(0xc80000))]);
    }

    #[test]
    fn a_ground_goes_on_through_the_rows() {
        let (red, blue) = (rgb(0xc80000), rgb(0x0000c8));
        let area = |columns, rows, color| Area {
            columns,
            rows,
            color,
        };
        let rows = [
            vec![(0..9, red)],
            vec![(0..2, red), (2..9, blue)],
            vec![(0..2, red), (2..9, blue)],
            vec![],
            vec![(2..9, blue)],
        ];
        let mut joined = areas(rows.iter().map(Vec::as_slice));
        joined.sort_by_key(|area| (area.rows.start, area.columns.start));
        let expected = [
            area(0..9, 0..1, red),
            area(0..2, 1..3, red),
            area(2..9, 1..3, blue),
            area(2..9, 4..5, blue),
        ];
        assert_eq!(joined, expected);
    }

    #[test]
    fn every_cell_has_its_ground_once() {
        const WIDE: u16 = 12;
        let colors = [None, Some(rgb(0xc80000)), Some(rgb(0x0000c8))];
        let mut seed = 1u32;
        let mut any = |most: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) % most
        };
        for _ in 0..500 {
            let mut rows: Vec<Vec<Ground>> = vec![];
            for _ in 0..8 {
                if let Some(last) = rows.last().filter(|_| any(2) == 0) {
                    rows.push(last.clone());
                    continue;
                }
                let (mut row, mut from) = (vec![], 0);
                while from < WIDE {
                    let to = (from + 1 + any(5) as u16).min(WIDE);
                    row.extend(colors[any(3) as usize].map(|color| (from..to, color)));
                    from = to;
                }
                rows.push(row);
            }
            let mut cells = [[None; WIDE as usize]; 8];
            for area in areas(rows.iter().map(Vec::as_slice)) {
                for row in area.rows {
                    for column in area.columns.clone() {
                        let cell = &mut cells[usize::from(row)][usize::from(column)];
                        assert!(cell.replace(area.color).is_none(), "{rows:?}");
                    }
                }
            }
            for (row, cells) in rows.iter().zip(cells) {
                for (column, cell) in (0u16..).zip(cells) {
                    let own = row.iter().find(|(columns, _)| columns.contains(&column));
                    assert_eq!(cell, own.map(|(_, color)| *color), "{rows:?}");
                }
            }
        }
    }
}
