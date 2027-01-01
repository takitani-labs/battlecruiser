mod kept;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, CursorShape, NamedColor, Processor, Rgb};
use bc_proto::terminal::*;
pub use kept::Kept;
use serde::{Deserialize, Serialize};
use std::cell::{Cell as Shared, RefCell};
use std::rc::Rc;
use std::time::Instant;

const SCROLLBACK: usize = 5_000;
/// The emulator forgets lines without telling. It has room for more than are kept, so that we do that instead.
const ROOM: usize = SCROLLBACK + 1_000;
/// Every byte can be a line. In pieces like this, plain output never fills the room before we look.
const CHUNK: usize = 900;
const MAX_SIDE: u16 = 1_000;
/// More marks on one character than any language has.
const MAX_MARKS: usize = 16;
/// The asides that get an answer: which colours text and ground have.
const QUESTIONS: [&[u8]; 2] = [b"10;?", b"11;?"];
const PROGRAM_STATUS: &[u8] = b"7501;";
const STATUS_LIMIT: usize = 80;
const BELL: u8 = 0x07;
const CANCEL: u8 = 0x18;
const SUBSTITUTE: u8 = 0x1a;
const ESCAPE: u8 = 0x1b;

/// What a program wrote, as rows.
pub struct Emulator {
    term: Term<Answers>,
    parser: Processor,
    answers: Answers,
    reading: Reading,
    /// Just the prefix, except for bounded program status reports.
    aside: Vec<u8>,
    /// What is not parsed yet: the beginning of a character. The parser loses others when it gets one in two pieces.
    unread: Vec<u8>,
    /// The number of the first row of the screen.
    top: u64,
    /// `None` when the lines are no longer the same ones.
    mark: Option<Mark>,
}

/// Where in the output we are.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
enum Reading {
    Text,
    /// Right after an escape.
    Escape,
    /// In what a program tells the desktop and not the screen: a title, a link, the clipboard, other colours.
    Aside,
}

/// The lines above the screen when we last looked: how many there were, and a link on the newest one that no other line
/// has. It is gone when the line is.
struct Mark {
    above: usize,
    link: Option<Hyperlink>,
}

/// What the emulator itself says to the program, for example where the cursor is.
#[derive(Clone, Default)]
struct Answers {
    text: Rc<RefCell<Vec<u8>>>,
    /// `None` until a window says it. Nobody answers then.
    colors: Rc<Shared<Option<Colors>>>,
}

impl EventListener for Answers {
    fn send_event(&self, event: Event) {
        const TEXT: usize = NamedColor::Foreground as usize;
        const GROUND: usize = NamedColor::Background as usize;
        let rgb = |[r, g, b]: [u8; 3]| Rgb { r, g, b };
        let text = match (event, self.colors.get()) {
            (Event::PtyWrite(text), _) => text,
            (Event::ColorRequest(TEXT, answer), Some(colors)) => answer(rgb(colors.text)),
            (Event::ColorRequest(GROUND, answer), Some(colors)) => answer(rgb(colors.ground)),
            _ => return,
        };
        self.text.borrow_mut().extend(text.into_bytes());
    }
}

struct Area(Size);

impl Dimensions for Area {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.0.rows.into()
    }
    fn columns(&self) -> usize {
        self.0.columns.into()
    }
}

/// The nearest size that the emulator can have.
pub fn fit(size: Size) -> Size {
    Size {
        columns: size.columns.clamp(2, MAX_SIDE),
        rows: size.rows.clamp(1, MAX_SIDE),
    }
}

impl Emulator {
    /// `size` is one that fits, here and in `resize`.
    pub fn new(size: Size) -> Self {
        let config = Config {
            scrolling_history: ROOM,
            ..Config::default()
        };
        let answers = Answers::default();
        Self {
            term: Term::new(config, &Area(size), answers.clone()),
            parser: Processor::new(),
            answers,
            reading: Reading::Text,
            aside: vec![],
            unread: vec![],
            top: 0,
            mark: Some(Mark {
                above: 0,
                link: None,
            }),
        }
    }

    /// Returns what the program gets for it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.feed_with_status(bytes, &mut |_| {})
    }

    pub fn feed_with_status(&mut self, bytes: &[u8], status: &mut dyn FnMut(&[u8])) -> Vec<u8> {
        self.leave_out(bytes, status);
        let bytes = std::mem::take(&mut self.unread);
        let mut rest = &bytes[..];
        while let (chunk @ [_, ..], after) = rest.split_at(whole(&rest[..rest.len().min(CHUNK)])) {
            self.parser.advance(&mut self.term, chunk);
            self.settle();
            rest = after;
        }
        self.unread = rest.to_vec();
        self.answers.text.take()
    }

    /// Asides do not reach the parser. It would keep all of one, however long, and the terminal copies of it.
    fn leave_out(&mut self, mut bytes: &[u8], status: &mut dyn FnMut(&[u8])) {
        loop {
            if self.reading == Reading::Text {
                let text = bytes.iter().position(|byte| *byte == ESCAPE);
                let (text, after) = bytes.split_at(text.unwrap_or(bytes.len()));
                self.unread.extend(text);
                bytes = after;
            }
            let Some((&byte, after)) = bytes.split_first() else {
                return;
            };
            bytes = after;
            if self.reading == Reading::Aside {
                self.aside(byte, status);
            }
            let (reading, kept) = match (self.reading, byte) {
                (_, ESCAPE) => (Reading::Escape, Some(ESCAPE)),
                (_, CANCEL | SUBSTITUTE) => (Reading::Text, Some(byte)),
                // The parser has the escape already.
                (Reading::Escape, b']') => (Reading::Aside, Some(CANCEL)),
                // Does not end the escape.
                (Reading::Escape, 0..=0x1f | 0x7f..) => (Reading::Escape, Some(byte)),
                (Reading::Aside, BELL) => (Reading::Text, None),
                (Reading::Aside, _) => (Reading::Aside, None),
                (Reading::Escape | Reading::Text, _) => (Reading::Text, Some(byte)),
            };
            self.reading = reading;
            self.unread.extend(kept);
        }
    }

    /// `next` is of the aside that we are in, or ends it.
    fn aside(&mut self, next: u8, status: &mut dyn FnMut(&[u8])) {
        match next {
            BELL | ESCAPE => {
                if QUESTIONS.contains(&&self.aside[..]) {
                    self.unread.extend(b"\x1b]");
                    self.unread.extend(&self.aside);
                    self.unread.extend((next == BELL).then_some(BELL));
                } else if self.aside.len() <= STATUS_LIMIT
                    && let Some(payload) = self.aside.strip_prefix(PROGRAM_STATUS)
                {
                    status(payload);
                }
                self.aside.clear();
            }
            CANCEL | SUBSTITUTE => self.aside.clear(),
            _ if self.aside.len() < PROGRAM_STATUS.len()
                || self.aside.len() <= STATUS_LIMIT && self.aside.starts_with(PROGRAM_STATUS) =>
            {
                self.aside.push(next)
            }
            _ => {}
        }
    }

    pub fn colors(&self, colors: Colors) {
        self.answers.colors.set(Some(colors));
    }

    /// A program can ask for its output to be shown all at once. This is when it has had its time.
    pub fn held_until(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Returns what the program gets for it.
    pub fn release(&mut self) -> Vec<u8> {
        self.parser.stop_sync(&mut self.term);
        self.settle();
        self.answers.text.take()
    }

    pub fn resize(&mut self, size: Size) {
        self.term.resize(Area(size));
        self.mark = None;
        self.settle();
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// Numbers the lines. They get new numbers when it is not certain which they were.
    fn settle(&mut self) {
        self.cut_marks();
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let moved = self.moved();
        let grid = self.term.grid_mut();
        let above = grid.history_size();
        self.top += moved.unwrap_or(usize::from(MAX_SIDE) + above) as u64;
        // The line above the oldest says whether that one continues it.
        if above > SCROLLBACK + 1 {
            grid.update_history(SCROLLBACK + 1);
            grid.update_history(ROOM);
        }
        let above = grid.history_size();
        let link = (above > 0).then(|| Hyperlink::new(None::<u64>, String::new()));
        if link.is_some() {
            let last = grid.last_column();
            grid[Line(-1)][last].set_hyperlink(link.clone());
        }
        self.mark = Some(Mark { above, link });
    }

    /// How far the lines moved up since the last look.
    fn moved(&mut self) -> Option<usize> {
        let mark = self.mark.take()?;
        let grid = self.term.grid_mut();
        let above = grid.history_size();
        let moved = above.checked_sub(mark.above)?;
        if let Some(link) = mark.link {
            let last = grid.last_column();
            let cell = &mut grid[Line(-1 - moved as i32)][last];
            if cell.hyperlink() != Some(link) {
                return None;
            }
            cell.set_hyperlink(None);
        }
        Some(moved)
    }

    /// The grid would keep any number of them. They go to the last character before the cursor.
    fn cut_marks(&mut self) {
        let grid = self.term.grid_mut();
        let at = grid.cursor.point;
        // A wide character has two columns, and at the end of a row the cursor stays on the last one.
        for cell in grid[at.line][..=at.column].iter_mut().rev().take(3) {
            let marks = cell.zerowidth().unwrap_or_default();
            if marks.len() > MAX_MARKS {
                let (marks, color) = (marks[..MAX_MARKS].to_vec(), cell.underline_color());
                cell.extra = None;
                cell.set_underline_color(color);
                marks.into_iter().for_each(|mark| cell.push_zerowidth(mark));
            }
        }
    }

    pub fn size(&self) -> Size {
        Size {
            columns: self.term.columns() as u16,
            rows: self.term.screen_lines() as u16,
        }
    }

    fn frame(&self) -> Frame {
        let grid = self.term.grid();
        let mode = self.mode();
        let alternate = mode.contains(TermMode::ALT_SCREEN);
        let above = if alternate { 0 } else { grid.history_size() };
        let shape = match self.term.cursor_style().shape {
            CursorShape::Block | CursorShape::HollowBlock => Some(Shape::Block),
            CursorShape::Underline => Some(Shape::Underline),
            CursorShape::Beam => Some(Shape::Beam),
            CursorShape::Hidden => None,
        };
        let shape = shape.filter(|_| mode.contains(TermMode::SHOW_CURSOR));
        let at = grid.cursor.point;
        Frame {
            size: self.size(),
            dialog: None,
            top: self.top,
            oldest: self.top - above.min(SCROLLBACK) as u64,
            cursor: shape.map(|shape| Cursor {
                row: at.line.0 as u16,
                column: at.column.0 as u16,
                shape,
            }),
            alternate,
            mouse: mode.intersects(TermMode::MOUSE_MODE),
            ended: false,
        }
    }

    pub fn screen(&self) -> Screen {
        let rows = 0..self.term.screen_lines() as i32;
        Screen {
            frame: self.frame(),
            rows: rows.map(|line| self.row(Line(line))).collect(),
        }
    }

    pub fn lines(&self, from: u64, to: u64) -> Lines {
        let Frame { top, oldest, .. } = self.frame();
        let from = from.clamp(oldest, top);
        let lines = from..to.clamp(from, top.min(from + MAX_LINES));
        Lines {
            from,
            rows: lines
                .map(|number| self.row(Line(-((top - number) as i32))))
                .collect(),
        }
    }

    fn row(&self, line: Line) -> Row {
        let grid = self.term.grid();
        let goes_on = |line: Line| {
            grid[line][grid.last_column()]
                .flags
                .contains(Flags::WRAPLINE)
        };
        let mut runs: Vec<Run> = vec![];
        let mut joins = false;
        let mut cells = grid[line][..].iter().peekable();
        while let Some(cell) = cells.next() {
            // The wide character that had no room here is on the next row.
            if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) && cells.peek().is_none() {
                break;
            }
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let whole = wide
                && cells
                    .next_if(|next| next.flags.contains(Flags::WIDE_CHAR_SPACER))
                    .is_some();
            let c = if wide && !whole { ' ' } else { cell.c };
            let marks = cell.zerowidth().unwrap_or_default();
            let style = style(cell);
            let columns = 1 + u16::from(whole);
            match runs.last_mut() {
                Some(run)
                    if joins && marks.is_empty() && run.wide == whole && run.style == style =>
                {
                    run.text.push(c);
                    run.columns += columns;
                }
                _ => runs.push(Run {
                    text: std::iter::once(c)
                        .chain(marks.iter().copied().take(MAX_MARKS))
                        .collect(),
                    columns,
                    wide: whole,
                    style,
                }),
            }
            joins = marks.is_empty();
        }
        if !goes_on(line) {
            trim(&mut runs);
        }
        Row {
            runs,
            continues: line > grid.topmost_line() && goes_on(line - 1),
        }
    }
}

fn style(cell: &Cell) -> Style {
    let has = |flag| cell.flags.intersects(flag);
    Style {
        fore: color(cell.fg),
        back: color(cell.bg),
        bold: has(Flags::BOLD),
        dim: has(Flags::DIM),
        italic: has(Flags::ITALIC),
        inverse: has(Flags::INVERSE),
        hidden: has(Flags::HIDDEN),
        strike: has(Flags::STRIKEOUT),
        underline: has(Flags::ALL_UNDERLINES).then(|| Underline {
            wavy: has(Flags::UNDERCURL),
            color: cell.underline_color().and_then(color),
        }),
    }
}

fn color(color: ansi::Color) -> Option<Color> {
    match color {
        ansi::Color::Spec(rgb) => Some(Color::Rgb(rgb.r, rgb.g, rgb.b)),
        ansi::Color::Indexed(index) => Some(Color::Palette(index)),
        ansi::Color::Named(name) => u8::try_from(name as usize).ok().map(Color::Palette),
    }
}

/// How many of the bytes do not end within a character.
fn whole(bytes: &[u8]) -> usize {
    let last = (0..bytes.len()).rev().take(3).find(|at| bytes[*at] >= 0xc0);
    let is_partial = |at: &usize| {
        std::str::from_utf8(&bytes[*at..]).is_err_and(|error| error.error_len().is_none())
    };
    last.filter(is_partial).unwrap_or(bytes.len())
}

fn trim(runs: &mut Vec<Run>) {
    if let Some(last) = runs.last_mut()
        && last.style == Style::default()
    {
        let kept = last.text.trim_end_matches([' ', '\t']).len();
        last.columns -= (last.text.len() - kept) as u16;
        last.text.truncate(kept);
        if kept == 0 {
            runs.pop();
        }
    }
}

#[cfg(test)]
mod tests;
