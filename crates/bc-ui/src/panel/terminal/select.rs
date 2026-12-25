//! What is selected. It is kept in the numbers of the lines, so it stays on its text while that moves up.

use bc_proto::terminal::{Row, Run};
use std::ops::Range;

/// What ends a word that two clicks select.
const ENDS: &str = ",│`|:\"' ()[]{}<>\t";

/// One character of a row, with all its marks.
#[derive(Clone, Copy)]
pub struct Cell<'a> {
    pub column: u16,
    pub width: u16,
    pub text: &'a str,
}

impl Cell<'_> {
    pub fn end(&self) -> u16 {
        self.column.saturating_add(self.width)
    }

    pub fn covers(&self, column: u16) -> bool {
        (self.column..self.end()).contains(&column)
    }

    fn in_word(&self) -> bool {
        !self.text.starts_with(|c| ENDS.contains(c))
    }
}

pub fn cells(row: &Row) -> impl Iterator<Item = Cell<'_>> {
    runs(row).flat_map(|(column, run)| cells_of(column, run))
}

/// With the first column of each.
pub fn runs(row: &Row) -> impl Iterator<Item = (u16, &Run)> {
    let mut next = 0u16;
    row.runs.iter().map(move |run| {
        let column = next;
        next = next.saturating_add(run.columns);
        (column, run)
    })
}

pub fn cells_of(column: u16, run: &Run) -> impl Iterator<Item = Cell<'_>> {
    let width = 1 + u16::from(run.wide);
    // A character with marks is a run of its own.
    let whole = run.columns == width;
    let mut rest = run.text.as_str();
    let mut next = column;
    std::iter::from_fn(move || {
        let first = rest.chars().next()?;
        let (text, after) = rest.split_at(if whole { rest.len() } else { first.len_utf8() });
        let cell = Cell {
            column: next,
            width,
            text,
        };
        rest = after;
        next = cell.end();
        Some(cell)
    })
}

/// Before this column of this line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub line: u64,
    pub column: u16,
}

/// Where the pointer is.
#[derive(Clone, Copy, Debug)]
pub struct Touch {
    pub line: u64,
    pub column: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    Character,
    Word,
    Line,
}

pub struct Selection {
    unit: Unit,
    /// What the click took. All of it stays selected.
    first: Range<Spot>,
    pub range: Range<Spot>,
}

impl Selection {
    pub fn new<'a>(unit: Unit, at: Touch, rows: impl Fn(u64) -> Option<&'a Row>) -> Self {
        let first = around(unit, at, &rows);
        Self {
            unit,
            range: first.clone(),
            first,
        }
    }

    pub fn extend<'a>(&mut self, to: Touch, rows: impl Fn(u64) -> Option<&'a Row>) {
        let to = around(self.unit, to, &rows);
        self.range = self.first.start.min(to.start)..self.first.end.max(to.end);
    }

    pub fn is_empty(&self) -> bool {
        self.range.is_empty()
    }

    pub fn has(&self, line: u64) -> bool {
        columns(&self.range, line).is_some()
    }
}

fn around<'a>(unit: Unit, at: Touch, rows: &impl Fn(u64) -> Option<&'a Row>) -> Range<Spot> {
    let line = at.line;
    let column = at.column.max(0.) as u16;
    let under = rows(line).and_then(|row| cells(row).find(|cell| column < cell.end()));
    let (from, to) = under.map_or((column, column.saturating_add(1)), |c| (c.column, c.end()));
    match unit {
        Unit::Character => {
            let after = at.column - f32::from(from) > f32::from(to - from) / 2.;
            let spot = Spot {
                line,
                column: if after { to } else { from },
            };
            spot..spot
        }
        Unit::Word => {
            let (from, to) = (Spot { line, column: from }, Spot { line, column: to });
            match under {
                Some(cell) if cell.in_word() => start(from, rows)..end(to, rows),
                _ => from..to,
            }
        }
        Unit::Line => {
            let goes_on = |line: &u64| rows(*line).is_some_and(|row| row.continues);
            let mut above = (0..=line).rev();
            let first = above.find(|line| !goes_on(line)).unwrap_or(line);
            let last = (line + 1..).take_while(goes_on).last().unwrap_or(line);
            Spot {
                line: first,
                column: 0,
            }..Spot {
                line: last,
                column: u16::MAX,
            }
        }
    }
}

/// Of the word before `at`, also across rows that were too short for it.
fn start<'a>(mut at: Spot, rows: &impl Fn(u64) -> Option<&'a Row>) -> Spot {
    while let Some(row) = rows(at.line) {
        let before: Vec<_> = cells(row).filter(|cell| cell.column < at.column).collect();
        let word = before.iter().rev().take_while(|cell| cell.in_word());
        if let Some(first) = word.last() {
            at.column = first.column;
        }
        let above = at
            .line
            .checked_sub(1)
            .filter(|_| at.column == 0 && row.continues);
        let Some((line, last)) = above.and_then(|line| Some((line, cells(rows(line)?).last()?)))
        else {
            break;
        };
        if !last.in_word() {
            break;
        }
        at = Spot {
            line,
            column: last.end(),
        };
    }
    at
}

fn end<'a>(mut at: Spot, rows: &impl Fn(u64) -> Option<&'a Row>) -> Spot {
    while let Some(row) = rows(at.line) {
        let from = at.column;
        let mut after = cells(row).skip_while(|cell| cell.column < from).peekable();
        while let Some(cell) = after.next_if(|cell| cell.in_word()) {
            at.column = cell.end();
        }
        let next = after.peek().is_none().then(|| rows(at.line + 1)).flatten();
        let next = next.filter(|next| next.continues);
        if !next.is_some_and(|next| cells(next).next().is_some_and(|cell| cell.in_word())) {
            break;
        }
        at = Spot {
            line: at.line + 1,
            column: 0,
        };
    }
    at
}

pub fn columns(range: &Range<Spot>, line: u64) -> Option<Range<u16>> {
    if !(range.start.line..=range.end.line).contains(&line) {
        return None;
    }
    let from = if line == range.start.line {
        range.start.column
    } else {
        0
    };
    let to = if line == range.end.line {
        range.end.column
    } else {
        u16::MAX
    };
    (from < to).then_some(from..to)
}

/// As it was written: a row that only goes on with the one above starts no line, no line ends in blanks, and a tab is one.
pub fn text<'a>(range: &Range<Spot>, rows: impl Iterator<Item = (u64, &'a Row)>) -> String {
    let mut text = String::new();
    let mut start = 0;
    let trim = |text: &mut String, start: usize| {
        let kept = text[start..].trim_end_matches([' ', '\t']).len();
        text.truncate(start + kept);
    };
    for (i, (line, row)) in rows.enumerate() {
        if i > 0 && !row.continues {
            trim(&mut text, start);
            text.push('\n');
            start = text.len();
        }
        if let Some(columns) = columns(range, line) {
            // Nobody wrote the blanks from a tab to its stop.
            let mut in_tab = false;
            for cell in cells(row).filter(|cell| columns.contains(&cell.column)) {
                in_tab &= cell.text == " " && !cell.column.is_multiple_of(8);
                if !in_tab {
                    text.push_str(cell.text);
                }
                in_tab |= cell.text == "\t";
            }
        }
    }
    trim(&mut text, start);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, wide: bool) -> Run {
        let columns = text.chars().count() as u16 * (1 + u16::from(wide));
        Run {
            text: text.into(),
            columns,
            wide,
            style: Default::default(),
        }
    }

    fn row(continues: bool, runs: Vec<Run>) -> Row {
        Row { runs, continues }
    }

    /// "see src/main.rs" and "done", in ten columns.
    fn page() -> Vec<Row> {
        let mark = Run {
            text: "e\u{301}\u{302}".into(),
            columns: 1,
            wide: false,
            style: Default::default(),
        };
        vec![
            row(false, vec![run("see src/ma", false)]),
            row(true, vec![run("in.rs ", false), run("  ", false)]),
            row(false, vec![]),
            row(
                false,
                vec![run("a", false), run("日本", true), mark, run(" b|c", false)],
            ),
            row(false, vec![run("0123456789", false)]),
            row(true, vec![run("0123456789", false)]),
            row(true, vec![run("0 2", false)]),
        ]
    }

    fn select(unit: Unit, from: (u64, f32), to: &[(u64, f32)]) -> (Range<Spot>, String) {
        let page = page();
        let rows = |line: u64| page.get(usize::try_from(line.checked_sub(100)?).ok()?);
        let touch = |(line, column)| Touch {
            line: 100 + line,
            column,
        };
        let mut selection = Selection::new(unit, touch(from), rows);
        for to in to {
            selection.extend(touch(*to), rows);
        }
        let range = selection.range;
        let lines = range.start.line..=range.end.line;
        let text = text(&range, lines.filter_map(|line| Some((line, rows(line)?))));
        (range, text)
    }

    #[test]
    fn a_drag_takes_the_characters_it_covers_more_than_half() {
        let text = |from, to| select(Unit::Character, from, &[to]).1;
        assert_eq!(text((0, 0.4), (0, 2.6)), "see");
        assert_eq!(text((0, 0.6), (0, 2.4)), "e");
        // Backwards too, and by way of another place.
        assert_eq!(text((0, 2.6), (0, 0.4)), "see");
        assert_eq!(
            select(Unit::Character, (0, 3.7), &[(4, 9.), (0, 2.), (0, 6.9)]).1,
            "src"
        );
        // A wide character goes as one, and so does one with marks.
        assert_eq!(text((3, 0.), (3, 1.9)), "a");
        assert_eq!(text((3, 0.), (3, 2.1)), "a日");
        assert_eq!(text((3, 2.9), (3, 5.9)), "本e\u{301}\u{302}");
        // Where there is nothing, nothing is taken.
        assert!(select(Unit::Character, (2, 3.), &[(2, 3.2)]).0.is_empty());
        assert_eq!(text((2, 3.), (2, 8.)), "");
        assert_eq!(text((0, 5.), (0, 5.)), "");
    }

    #[test]
    fn copied_text_is_as_it_was_written() {
        let text = |from, to| select(Unit::Character, from, &[to]).1;
        assert_eq!(text((0, 0.), (3, 1.)), "see src/main.rs\n\na");
        assert_eq!(text((0, 4.), (1, 9.)), "src/main.rs");
        assert_eq!(
            text((3, 5.), (6, 3.)),
            "e\u{301}\u{302} b|c\n012345678901234567890 2"
        );
    }

    #[test]
    fn a_copied_tab_is_a_tab() {
        let page = [
            // Written as "\tcc -o x", "a\t\tb", "a\t  b", "a\t" and "1234567\t|".
            "\t       cc -o x",
            "a\t      \t       b",
            "a\t        b",
            "a\t",
            "1234567\t|",
        ];
        let page = page.map(|text| row(false, vec![run(text, false)]));
        let copy = |from: (u64, u16), to: (u64, u16)| {
            let [start, end] = [from, to].map(|(line, column)| Spot { line, column });
            text(&(start..end), (from.0..=to.0).zip(&page))
        };
        let all = "\tcc -o x\na\t\tb\na\t  b\na\n1234567\t|";
        assert_eq!(copy((0, 0), (4, 80)), all);
        // Its blanks alone are blanks.
        assert_eq!(copy((0, 4), (0, 10)), "    cc");
    }

    #[test]
    fn two_clicks_take_a_word() {
        let word = |line, column| select(Unit::Word, (line, column), &[]).1;
        assert_eq!(word(0, 1.9), "see");
        assert_eq!(word(0, 5.), "src/main.rs");
        assert_eq!(word(1, 2.), "src/main.rs");
        assert_eq!(word(3, 3.), "a日本e\u{301}\u{302}");
        assert_eq!(word(3, 9.2), "c");
        assert_eq!(word(5, 4.), "012345678901234567890");
        assert_eq!(word(6, 2.), "2");
        // Not a word: only what is there.
        assert_eq!(word(3, 8.9), "|");
        assert_eq!(word(2, 4.), "");
        // Then whole words are added on either side, and the first one stays.
        let both = [(3, 7.4), (0, 0.)];
        assert_eq!(
            select(Unit::Word, (0, 6.), &both[..1]).1,
            "src/main.rs\n\na日本e\u{301}\u{302} b"
        );
        assert_eq!(select(Unit::Word, (0, 6.), &both).1, "see src/main.rs");
    }

    #[test]
    fn three_clicks_take_a_line_with_all_its_rows() {
        let line = |line| select(Unit::Line, (line, 3.), &[]).1;
        assert_eq!(line(0), "see src/main.rs");
        assert_eq!(line(1), "see src/main.rs");
        assert_eq!(line(2), "");
        for at in 4..=6 {
            assert_eq!(line(at), "012345678901234567890 2");
        }
        let more = select(Unit::Line, (3, 3.), &[(1, 0.)]).1;
        assert_eq!(more, "see src/main.rs\n\na日本e\u{301}\u{302} b|c");
    }

    #[test]
    fn a_word_of_thousands_of_rows_is_one() {
        let rows: Vec<Row> = (0..5000)
            .map(|i| row(i > 0, vec![run(&"x".repeat(200), false)]))
            .collect();
        let at = |line: u64| rows.get(line as usize);
        for unit in [Unit::Word, Unit::Line] {
            let all = Selection::new(
                unit,
                Touch {
                    line: 2500,
                    column: 7.,
                },
                at,
            )
            .range;
            let lines = all.start.line..=all.end.line;
            let text = text(&all, lines.filter_map(|line| Some((line, at(line)?))));
            assert_eq!(text.len(), 1_000_000);
        }
    }
}
