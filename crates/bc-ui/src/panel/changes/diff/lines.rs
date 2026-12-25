use crate::theme::{ADVANCE, GUTTER, LINE, MONO, MONO_FONT, Palette};
use crate::transcript::body::{Body, Content, Line, RETURN};
use crate::transcript::{NUMBER, SIGN, colours, visible_line};
use bc_proto::Format;
use gpui::{
    App, Bounds, ContentMask, Hsla, Pixels, ShapedLine, TextAlign, TextRun, Window, fill, font,
    point, px,
};
use std::ops::Range;

pub struct Lines {
    body: Body,
    /// Of the longest number.
    digits: usize,
    /// Each line that is gone is in its place again, and only ends in another way.
    pub only_ends: bool,
}

/// What shows of the text of a line.
pub struct Shown {
    pub text: ShapedLine,
    /// The byte where it begins, and how far that is from the edge.
    pub from: usize,
    pub x: Pixels,
    marked: bool,
}

/// A line as it is painted. One element for all of it: there are many in sight, and each frame of a scroll has new ones.
pub struct Row {
    ground: Hsla,
    numbers: ShapedLine,
    sign: ShapedLine,
    around: Pixels,
    text: Shown,
}

fn run(len: usize, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: font(MONO_FONT),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Cuts this part of a line wherever one of the ranges begins or ends.
fn pieces(part: &Range<usize>, at: [&Range<usize>; 2]) -> impl Iterator<Item = Range<usize>> {
    let [a, b] = at.map(|range| [range.start, range.end]);
    let mut cuts = [part.start, a[0], a[1], b[0], b[1], part.end];
    cuts = cuts.map(|at| at.clamp(part.start, part.end));
    cuts.sort_unstable();
    let pieces = cuts.into_iter().zip(cuts.into_iter().skip(1));
    pieces.map(|(a, b)| a..b).filter(|piece| !piece.is_empty())
}

fn shape(text: String, runs: &[TextRun], window: &Window) -> ShapedLine {
    let system = window.text_system();
    system.shape_line(text.into(), px(MONO), runs, None)
}

impl Row {
    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let at = |x| point(bounds.left() + x, bounds.top());
        let (left, height) = (TextAlign::Left, px(LINE));
        window.paint_quad(fill(bounds, self.ground));
        let sign = self.around - px((SIGN + ADVANCE) / 2.);
        for (x, text) in [(px(0.), &self.numbers), (sign, &self.sign)] {
            let _ = text.paint(at(x), height, left, None, window, cx);
        }
        // Not over the numbers when it is scrolled aside.
        let mut bounds = bounds;
        bounds.origin.x += self.around;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let Shown { text, x, .. } = &self.text;
            if self.text.marked {
                let _ = text.paint_background(at(*x), height, left, None, window, cx);
            }
            let _ = text.paint(at(*x), height, left, None, window, cx);
        });
    }
}

fn only_ends(body: &Body) -> bool {
    let side = |sign| {
        body.rows.iter().filter_map(move |row| match row.as_ref() {
            Content::Text(line) if line.sign == Some(sign) => Some(line),
            _ => None,
        })
    };
    let gone = side('-').map(|line| (line.old, line.text.get(1..), !line.returns));
    let new = side('+').map(|line| (line.new, line.text.get(1..), line.returns));
    side('+').next().is_some() && gone.eq(new)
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
        let digits = digits.max((NUMBER / ADVANCE).round() as usize);
        let only_ends = only_ends(&body);
        Self {
            body,
            digits,
            only_ends,
        }
    }

    pub fn source(&self) -> &str {
        &self.body.source
    }

    pub fn len(&self) -> usize {
        self.body.rows.len()
    }

    pub fn get(&self, row: usize) -> Option<&Line> {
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
    pub fn place(&self, row: usize, other: &Self) -> usize {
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

    /// The width of the numbers and the sign.
    fn around(&self) -> Pixels {
        px(2. * self.digits as f32 * ADVANCE + SIGN)
    }

    /// The width of the longest line.
    pub fn width(&self) -> Pixels {
        self.around() + px(self.body.columns as f32 * ADVANCE + GUTTER)
    }

    /// The text of a line that is scrolled aside.
    pub fn text(
        &self,
        row: usize,
        left: Pixels,
        selected: &Range<usize>,
        window: &Window,
        p: &Palette,
    ) -> Option<Shown> {
        let line = self.get(row)?;
        let sign = usize::from(line.sign.is_some());
        let text = line.text.get(sign..).unwrap_or_default();
        let room = (window.viewport_size().width / px(ADVANCE)) as usize;
        let (part, column) = visible_line(text, (left / px(ADVANCE)) as usize, room);
        let part = sign + part.start..sign + part.end;
        let word = line.change.clone().unwrap_or(0..0);
        let ground = |at| match line.sign {
            _ if selected.contains(&at) => Some(p.selection),
            _ if !word.contains(&at) => None,
            Some('+') => Some(p.add_word),
            _ => Some(p.del_word),
        };
        let runs = pieces(&part, [&word, selected]).map(|piece| TextRun {
            background_color: ground(piece.start),
            ..run(piece.len(), p.text)
        });
        let mut runs: Vec<_> = runs.collect();
        let mut text = line.text.get(part.clone())?.to_owned();
        if line.returns && part.end == line.text.len() {
            text.push_str(RETURN);
            runs.push(run(RETURN.len(), p.text_3));
        }
        Some(Shown {
            text: shape(text, &runs, window),
            from: part.start,
            x: self.around() + px(column as f32 * ADVANCE) - left,
            marked: runs.iter().any(|run| run.background_color.is_some()),
        })
    }

    pub fn row(
        &self,
        row: usize,
        left: Pixels,
        selected: &Range<usize>,
        window: &Window,
        p: &Palette,
    ) -> Option<Row> {
        let line = self.get(row)?;
        let (ground, ink, number) = colours(line.sign, p);
        let digits = self.digits;
        let [old, new] = [line.old, line.new].map(|n| n.map(|n| n.to_string()).unwrap_or_default());
        let numbers = format!("{old:>digits$}{new:>digits$}");
        let sign = line.sign.map(String::from).unwrap_or_default();
        Some(Row {
            ground,
            numbers: shape(numbers.clone(), &[run(numbers.len(), number)], window),
            sign: shape(sign.clone(), &[run(sign.len(), ink)], window),
            around: self.around(),
            text: self.text(row, left, selected, window, p)?,
        })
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

#[test]
fn a_line_is_cut_where_its_ground_changes() {
    let cut = |part, word, selected| {
        let pieces = pieces(&part, [&word, &selected]);
        pieces.map(|piece| piece.len()).collect::<Vec<_>>()
    };
    assert_eq!(cut(0..9, 0..0, 0..0), [9]);
    assert_eq!(cut(0..9, 2..4, 3..7), [2, 1, 1, 3, 2]);
    // Only a part of a long line is drawn.
    assert_eq!(cut(5..8, 2..6, 0..100), [1, 2]);
    assert_eq!(cut(5..8, 0..2, 9..12), [3]);
    assert!(cut(0..0, 0..0, 0..3).is_empty());
}

#[test]
fn only_the_ends_of_lines_are_others() {
    let only = |lines: &str| Lines::read(format!("@@ -1,9 +1,9 @@\n{lines}")).only_ends;
    assert!(only("-a\r\n-b\r\n+a\n+b\n same\n-c\n+c\r\n"));
    for other in [
        " same\r\n",
        "+a\r\n",
        "-a\r\n+a \n",
        "-a\r\n-b\r\n+a\n",
        "-a\r\n-b\n+a\n+b\n",
        // It went to another place.
        "-a\r\n same\n+a\n",
    ] {
        assert!(!only(other), "{other:?}");
    }
}
