use super::*;
use alacritty_terminal::index::Column;
use alacritty_terminal::vte::ansi::{Handler as _, NamedPrivateMode, PrivateMode};
use std::fmt::Write as _;

/// A terminal for another process. That one writes the rows again, which gives everything that matters of the emulator.
#[derive(Serialize, Deserialize)]
pub struct Kept {
    size: Size,
    top: u64,
    colors: Option<Colors>,
    reading: Reading,
    aside: Vec<u8>,
    unread: Vec<u8>,
    /// The numbers of those that are on.
    modes: Vec<String>,
    keypad: bool,
    cursor: u8,
    /// With the scrollback.
    main: Page,
    /// Of a program that has the screen for itself.
    alternate: Option<Page>,
    /// The first and the last of the rows that scroll.
    region: (i32, i32),
}

#[derive(Serialize, Deserialize)]
struct Page {
    rows: Vec<Row>,
    /// Row and column of the cursor, whether the next character goes to the next row, and what it writes with.
    at: (i32, usize),
    full: bool,
    pen: Style,
}

const MODES: [(TermMode, &str); 14] = [
    (TermMode::APP_CURSOR, "?1"),
    (TermMode::LINE_WRAP, "?7"),
    (TermMode::SHOW_CURSOR, "?25"),
    (TermMode::MOUSE_REPORT_CLICK, "?1000"),
    (TermMode::MOUSE_DRAG, "?1002"),
    (TermMode::MOUSE_MOTION, "?1003"),
    (TermMode::FOCUS_IN_OUT, "?1004"),
    (TermMode::UTF8_MOUSE, "?1005"),
    (TermMode::SGR_MOUSE, "?1006"),
    (TermMode::ALTERNATE_SCROLL, "?1007"),
    (TermMode::URGENCY_HINTS, "?1042"),
    (TermMode::BRACKETED_PASTE, "?2004"),
    (TermMode::INSERT, "4"),
    (TermMode::LINE_FEED_NEW_LINE, "20"),
];

const NEW_SHELL: &[u8] =
    b"\r\n\x1b[2mThis is a new shell. Above is what the one before it showed.\x1b[m\r\n";

impl Emulator {
    pub fn leave(mut self) -> Kept {
        let mode = self.mode();
        let modes = MODES.iter().filter(|(flag, _)| mode.contains(*flag));
        let style = self.term.cursor_style();
        let shape = match style.shape {
            CursorShape::Underline => 3,
            CursorShape::Beam => 5,
            _ => 1,
        };
        let (size, colors) = (self.size(), self.answers.colors.get());
        let mut page = self.page();
        let region = self.region();
        let alternate = mode.contains(TermMode::ALT_SCREEN).then(|| {
            self.term.swap_alt();
            // Nobody counted the lines that came since the other screen is there.
            self.settle();
            std::mem::replace(&mut page, self.page())
        });
        Kept {
            size,
            top: self.top,
            colors,
            modes: modes.map(|(_, number)| (*number).into()).collect(),
            keypad: mode.contains(TermMode::APP_KEYPAD),
            cursor: shape + u8::from(!style.blinking),
            main: page,
            alternate,
            region,
            reading: self.reading,
            aside: self.aside,
            unread: self.unread,
        }
    }

    fn page(&self) -> Page {
        let grid = self.term.grid();
        let above = -(grid.history_size() as i32);
        let at = grid.cursor.point;
        Page {
            rows: (above..self.term.screen_lines() as i32)
                .map(|line| self.row(Line(line)))
                .collect(),
            at: (at.line.0, at.column.0),
            full: grid.cursor.input_needs_wrap,
            pen: style(&grid.cursor.template),
        }
    }

    /// The emulator only tells it with where the cursor can go.
    fn region(&mut self) -> (i32, i32) {
        let origin = PrivateMode::Named(NamedPrivateMode::Origin);
        self.term.set_private_mode(origin);
        let ends = [0, i32::from(MAX_SIDE)].map(|line| {
            self.term.goto(line, 0);
            self.term.grid().cursor.point.line.0
        });
        self.term.unset_private_mode(origin);
        ends.into()
    }

    pub fn take(kept: Kept) -> Self {
        let mut this = Self::new(fit(kept.size));
        this.show(&kept.main, kept.region);
        if let Some(page) = &kept.alternate {
            this.feed(b"\x1b[?1049h\x1b[r\x1b[m\x1b[H\x1b[2J");
            this.show(page, kept.region);
        }
        let mut text = String::new();
        // Turning one on can turn another one off, but never one that was on with it.
        for (_, number) in MODES {
            let _ = write!(text, "\x1b[{number}l");
        }
        for number in &kept.modes {
            let _ = write!(text, "\x1b[{number}h");
        }
        let keypad = if kept.keypad { '=' } else { '>' };
        let _ = write!(text, "\x1b{keypad}\x1b[{} q", kept.cursor);
        this.feed(text.as_bytes());
        this.top = kept.top;
        this.answers.colors.set(kept.colors);
        this.reading = kept.reading;
        this.aside = kept.aside;
        this.unread = kept.unread;
        this
    }

    /// For a new shell, under what the one before it showed. What a program had on a screen of its own is gone with it.
    pub fn under(before: Kept, size: Size) -> Self {
        let mut this = Self::new(fit(before.size));
        let mut rows = before.main.rows;
        let blank = |row: &Row| row.runs.iter().all(|run| run.text.trim().is_empty());
        rows.truncate(
            rows.iter()
                .rposition(|row| !blank(row))
                .map_or(0, |n| n + 1),
        );
        if !rows.is_empty() {
            this.write(&rows, Style::default());
            this.feed(NEW_SHELL);
        }
        this.resize(size);
        this
    }

    fn show(&mut self, page: &Page, (first, last): (i32, i32)) {
        self.write(&page.rows, page.pen);
        let (row, column) = page.at;
        // One row alone is only taken as the last one of the screen, with an end below that.
        let end = last + 1 + i32::from(first == last);
        let place = format!("\x1b[{};{end}r\x1b[{};{}H", first + 1, row + 1, column + 1);
        self.feed(place.as_bytes());
        self.term.grid_mut().cursor.input_needs_wrap = page.full;
    }

    fn write(&mut self, rows: &[Row], after: Style) {
        let mut text = String::new();
        let mut pen = Style::default();
        for (n, row) in rows.iter().enumerate() {
            if n > 0 {
                set(&mut pen, Style::default(), &mut text);
                text.push_str("\r\n");
            }
            for run in &row.runs {
                set(&mut pen, run.style, &mut text);
                text.extend(run.text.chars().map(|c| if c == '\t' { ' ' } else { c }));
            }
        }
        set(&mut pen, after, &mut text);
        self.feed(text.as_bytes());
        self.join(rows);
    }

    /// What the text did not say: where a line goes on in the next row, and which blanks are tabs.
    fn join(&mut self, rows: &[Row]) {
        let grid = self.term.grid_mut();
        let last = grid.last_column();
        let lines = grid.topmost_line().0..;
        let mut above = &Row::default();
        for (line, row) in lines.zip(rows).take(grid.total_lines()) {
            let line = Line(line);
            for column in tabs(row).filter(|column| *column <= last.0) {
                grid[line][Column(column)].c = '\t';
            }
            if row.continues && line > grid.topmost_line() {
                let end = &mut grid[line - 1i32][last];
                end.flags.insert(Flags::WRAPLINE);
                // A wide character had no room in the last column.
                let columns: usize = above.runs.iter().map(|run| usize::from(run.columns)).sum();
                end.flags
                    .set(Flags::LEADING_WIDE_CHAR_SPACER, columns == last.0);
            }
            above = row;
        }
    }
}

/// The columns with a tab, which is a blank to look at.
fn tabs(row: &Row) -> impl Iterator<Item = usize> {
    let mut before = 0;
    row.runs.iter().flat_map(move |run| {
        let first = before;
        before += usize::from(run.columns);
        let chars = run.text.chars().enumerate();
        chars
            .filter(|(_, c)| *c == '\t')
            .map(move |(n, _)| first + n)
    })
}

/// Changes what is written with.
fn set(pen: &mut Style, next: Style, to: &mut String) {
    if *pen == next {
        return;
    }
    *pen = next;
    to.push_str("\x1b[0");
    for (on, number) in [
        (next.bold, 1),
        (next.dim, 2),
        (next.italic, 3),
        (next.inverse, 7),
        (next.hidden, 8),
        (next.strike, 9),
    ] {
        if on {
            let _ = write!(to, ";{number}");
        }
    }
    let underline = next.underline.and_then(|line| {
        to.push_str(if line.wavy { ";4:3" } else { ";4" });
        line.color
    });
    for (color, number) in [(next.fore, 38), (next.back, 48), (underline, 58)] {
        let _ = match color {
            Some(Color::Palette(index)) => write!(to, ";{number};5;{index}"),
            Some(Color::Rgb(r, g, b)) => write!(to, ";{number};2;{r};{g};{b}"),
            None => Ok(()),
        };
    }
    to.push('m');
}
