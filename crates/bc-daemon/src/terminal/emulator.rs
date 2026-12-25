use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, CursorShape, Processor};
use bc_proto::terminal::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

const SCROLLBACK: usize = 5_000;
/// The emulator forgets lines without telling. It has room for more than are kept, so that we do that instead.
const ROOM: usize = SCROLLBACK + 1_000;
/// Every byte can be a line. No more of them than there is room for go in at once.
const CHUNK: usize = 900;
const MAX_SIDE: u16 = 1_000;
/// More marks on one character than any language has.
const MAX_MARKS: usize = 16;
const MAX_TITLE: usize = 1024 * 1024;

/// What a program wrote, as rows.
pub struct Emulator {
    term: Term<Answers>,
    parser: Processor,
    answers: Answers,
    /// The beginning of a character. The parser loses others when it gets one in two pieces.
    partial: Vec<u8>,
    /// The number of the first row of the screen.
    top: u64,
    /// `None` when the lines are no longer the same ones.
    mark: Option<Mark>,
    /// Bytes since the last one that ends a title.
    untitled: usize,
}

/// The lines above the screen when we last looked: how many there were, and a link on the newest one that no other line
/// has. It is gone when the line is.
struct Mark {
    above: usize,
    link: Option<Hyperlink>,
}

/// What the emulator itself says to the program, for example where the cursor is.
#[derive(Clone, Default)]
struct Answers(Rc<RefCell<Vec<u8>>>);

impl EventListener for Answers {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            self.0.borrow_mut().extend(text.into_bytes());
        }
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
    pub fn new(size: Size) -> Self {
        let config = Config {
            scrolling_history: ROOM,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let answers = Answers::default();
        Self {
            term: Term::new(config, &Area(fit(size)), answers.clone()),
            parser: Processor::new(),
            answers,
            partial: vec![],
            top: 0,
            mark: Some(Mark {
                above: 0,
                link: None,
            }),
            untitled: 0,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        // The parser keeps all of a title, also when a stray byte began it and it never ends.
        let ends = b"\x07\x18\x1a\x1b".iter().any(|end| bytes.contains(end));
        self.untitled = if ends { 0 } else { self.untitled + bytes.len() };
        if self.untitled > MAX_TITLE {
            self.parser.advance(&mut self.term, b"\x18");
            self.untitled = 0;
        }
        let bytes = [&self.partial, bytes].concat();
        let mut rest = &bytes[..];
        while let (chunk @ [_, ..], after) = rest.split_at(whole(&rest[..rest.len().min(CHUNK)])) {
            self.parser.advance(&mut self.term, chunk);
            self.settle();
            rest = after;
        }
        self.partial = rest.to_vec();
    }

    /// A program can ask for its output to be shown all at once. This is when it has had its time.
    pub fn held_until(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    pub fn release(&mut self) {
        self.parser.stop_sync(&mut self.term);
        self.settle();
    }

    pub fn resize(&mut self, size: Size) {
        self.term.resize(Area(size));
        self.mark = None;
        self.settle();
    }

    pub fn answers(&self) -> Vec<u8> {
        self.answers.0.take()
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// Numbers the lines. They get new numbers when it is not certain which they were.
    fn settle(&mut self) {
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
        let moved = above.checked_sub(mark.above).filter(|_| above < ROOM)?;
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
            top: self.top,
            oldest: self.top - above.min(SCROLLBACK) as u64,
            cursor: shape.map(|shape| Cursor {
                row: at.line.0 as u16,
                column: at.column.0 as u16,
                shape,
            }),
            alternate,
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
        let lines = from..to.clamp(from, top);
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
            let c = match cell.c {
                '\t' => ' ',
                _ if wide && !whole => ' ',
                c => c,
            };
            let marks = cell.zerowidth().unwrap_or_default();
            let style = self.style(cell);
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

    fn style(&self, cell: &Cell) -> Style {
        let has = |flag| cell.flags.intersects(flag);
        Style {
            fore: self.color(cell.fg),
            back: self.color(cell.bg),
            bold: has(Flags::BOLD),
            dim: has(Flags::DIM),
            italic: has(Flags::ITALIC),
            inverse: has(Flags::INVERSE),
            hidden: has(Flags::HIDDEN),
            strike: has(Flags::STRIKEOUT),
            underline: has(Flags::ALL_UNDERLINES).then(|| Underline {
                wavy: has(Flags::UNDERCURL),
                color: cell.underline_color().and_then(|color| self.color(color)),
            }),
        }
    }

    fn color(&self, color: ansi::Color) -> Option<Color> {
        let (index, usual) = match color {
            ansi::Color::Spec(rgb) => return Some(Color::Rgb(rgb.r, rgb.g, rgb.b)),
            ansi::Color::Indexed(index) => (index.into(), Some(Color::Palette(index))),
            ansi::Color::Named(name) => {
                let index = name as usize;
                (index, (index < 16).then_some(Color::Palette(index as u8)))
            }
        };
        // A program can change what a colour looks like.
        let changed = self.term.colors()[index];
        changed.map_or(usual, |rgb| Some(Color::Rgb(rgb.r, rgb.g, rgb.b)))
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
        let kept = last.text.trim_end_matches(' ').len();
        last.columns -= (last.text.len() - kept) as u16;
        last.text.truncate(kept);
        if kept == 0 {
            runs.pop();
        }
    }
}

#[cfg(test)]
mod tests;
