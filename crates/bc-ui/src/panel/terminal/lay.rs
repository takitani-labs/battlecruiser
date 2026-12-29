//! What a row looks like: each character in its column and its colours. That stays as it is until the row changes, so a
//! frame only has to put it on the screen.

use super::boxes;
use super::inks::{bytes, exact, inks, readable};
use super::select::{Cell, cells_of, runs};
use crate::theme::{Palette, code_font, code_size, fonts_version};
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
    Glyph(Glyph),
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

#[derive(Clone, Copy)]
pub struct Glyph {
    pub font: FontId,
    pub id: GlyphId,
    /// From the left of the text, or of the row.
    pub at: Pixels,
    pub is_emoji: bool,
}

pub struct Shaped {
    pub glyphs: Vec<Glyph>,
    pub width: Pixels,
}

/// Two themes can have the same background but different text and ANSI colours.
type Look = (Pixels, u16, usize, Hsla, Hsla, [Hsla; 16], [Hsla; 16]);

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
        let look = Some((
            width,
            columns,
            fonts_version(),
            p.display,
            p.text,
            p.inks,
            p.grounds,
        ));
        let mut last = std::mem::take(&mut self.laid);
        if self.look != look {
            last.clear();
            self.chars.clear();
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
            if matches!(cell.text, " " | "\t") {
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
                let at = left + glyph.at;
                mark(ink, What::Glyph(Glyph { at, ..*glyph }))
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
        ..font(code_font())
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
        .layout_line(text, px(code_size()), &[run], None);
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

    #[gpui::test]
    fn a_new_foreground_recolours_an_unchanged_row(cx: &mut TestAppContext) {
        let mut p = Palette::new(ThemeMode::Dark);
        let row = Row {
            runs: vec![Run {
                text: "a".into(),
                columns: 1,
                wide: false,
                style: Style::default(),
            }],
            continues: false,
        };
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let mut rows = Rows::default();
            let mut ink = |p: &Palette| {
                rows.next([Some(&row)].into_iter(), (px(8.), 80), p, window)[0].marks[0].ink
            };
            let before = ink(&p);
            p.text = rgb(0x00ffff).into();
            assert_ne!(ink(&p), before);
        });
    }

    #[gpui::test]
    fn a_tab_is_not_drawn(cx: &mut TestAppContext) {
        let p = Palette::new(ThemeMode::Dark);
        let run = Run {
            text: "a\t      b".into(),
            columns: 9,
            wide: false,
            style: Style::default(),
        };
        let row = Row {
            runs: vec![run],
            continues: false,
        };
        let cx = cx.add_empty_window();
        let laid = cx.update(|window, _| lay(&row, px(8.), 80, &p, &mut Chars::default(), window));
        let columns: Vec<_> = laid.marks.iter().map(|mark| mark.column).collect();
        assert_eq!(columns, [0, 8]);
    }
}
