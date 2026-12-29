//! Which lines are in sight. All of it is in the numbers that the daemon gives the lines.

use crate::theme::code_line;
use bc_proto::terminal::{Frame, Lines, MAX_LINES, Row, Screen};
use gpui::{Pixels, Point, Size, point, px, size};
use gpui_component::scroll::ScrollbarHandle;
use std::cell::Cell;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Place {
    /// The scrollback, and below it the screen to its last line.
    pub oldest: u64,
    pub top: u64,
    pub bottom: u64,
    /// How many lines have room.
    pub height: u64,
    /// The first line in sight for somebody who reads what was before. It stays there while more comes.
    at: Option<u64>,
}

impl Place {
    /// The first line in sight for whoever is at the end.
    fn end(&self) -> u64 {
        self.bottom.saturating_sub(self.height).max(self.top)
    }

    pub fn lines(&self) -> Range<u64> {
        let first = self.at.unwrap_or(self.end());
        first..first.saturating_add(self.height)
    }

    /// How many lines there are below what is in sight.
    pub fn below(&self) -> u64 {
        self.at.map_or(0, |at| self.end().saturating_sub(at))
    }

    pub fn is_at_end(&self) -> bool {
        self.at.is_none()
    }

    /// Whether none of these lines is there any more, or all have new numbers.
    pub fn is_past(&self, frame: &Frame) -> bool {
        frame.oldest >= self.bottom
    }

    pub fn go_to(&mut self, first: u64) {
        let first = first.max(self.oldest);
        self.at = (first < self.end()).then_some(first);
    }

    pub fn go_to_end(&mut self) {
        self.at = None;
    }

    pub fn scroll(&mut self, lines: i64) {
        self.go_to(self.lines().start.saturating_add_signed(lines));
    }

    /// After any change of the screen or of the height.
    pub fn follow(&mut self, screen: &Screen) {
        let frame = &screen.frame;
        let (others, end) = (self.is_past(frame), self.end());
        // A program that covers the lines has none before its own.
        let hidden = frame.alternate || frame.ended;
        self.oldest = if hidden { frame.top } else { frame.oldest };
        self.top = frame.top;
        // A higher window has set the size. What is blank at the bottom need not be in sight.
        let written = screen.rows.iter().rposition(|row| !row.runs.is_empty());
        let written = written.max(frame.cursor.map(|cursor| usize::from(cursor.row)));
        let used = written.map_or(0, |at| at as u64 + 1);
        let rows = u64::from(frame.size.rows);
        self.bottom = (frame.top).saturating_add(used.max(self.height).min(rows));
        if let Some(at) = self.at {
            // With new numbers for all, the same distance from the end is the best guess.
            let at = if others {
                self.end().saturating_sub(end - at)
            } else {
                at
            };
            self.go_to(at);
        }
    }
}

/// For the scroll bar.
#[derive(Clone, Default)]
pub struct Shared(Rc<Cell<Place>>);

impl Shared {
    pub fn get(&self) -> Place {
        self.0.get()
    }

    pub fn change(&self, change: impl FnOnce(&mut Place)) {
        let mut place = self.get();
        change(&mut place);
        self.0.set(place);
    }
}

impl ScrollbarHandle for Shared {
    fn offset(&self) -> Point<Pixels> {
        let place = self.get();
        let above = place.lines().start.saturating_sub(place.oldest);
        point(px(0.), px(-code_line() * above as f32))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let above = (f32::from(-offset.y) / code_line()).round().max(0.);
        self.change(|place| place.go_to(place.oldest + above as u64));
    }

    fn content_size(&self) -> Size<Pixels> {
        let place = self.get();
        let lines = place.end() - place.oldest + place.height;
        size(px(0.), px(code_line() * lines as f32))
    }
}

/// Lines of the scrollback without a gap, as many as were needed. They do not change any more.
#[derive(Default)]
pub struct Past {
    from: u64,
    rows: VecDeque<Row>,
    /// Up to this line the daemon said it. What comes after was on the screen before it moved up, and could have changed
    /// on the way.
    known: u64,
}

impl Past {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn row(&self, line: u64) -> Option<&Row> {
        self.rows
            .get(usize::try_from(line.checked_sub(self.from)?).ok()?)
    }

    /// Not one that could have changed on the way.
    pub fn known(&self, line: u64) -> Option<&Row> {
        self.row(line).filter(|_| line < self.known)
    }

    fn end(&self) -> u64 {
        self.from.saturating_add(self.rows.len() as u64)
    }

    /// The daemon does not have what was before that line any more.
    pub fn forget(&mut self, oldest: u64) {
        while self.from < oldest && self.rows.pop_front().is_some() {
            self.from += 1;
        }
    }

    /// What to ask for to show what is in sight, and some more of it in either direction.
    pub fn missing(&self, place: &Place) -> Option<Range<u64>> {
        let lines = place.lines();
        let need = lines.start..lines.end.min(place.top);
        if need.is_empty() {
            return None;
        }
        let page = place.height;
        let missing = if need.start > self.known || need.end < self.from || self.known <= self.from
        {
            let before = (MAX_LINES.saturating_sub(page)) / 2;
            let from = need.start.saturating_sub(before).max(place.oldest);
            from..from.saturating_add(MAX_LINES)
        } else if need.start < self.from.saturating_add(page) && self.from > place.oldest {
            self.from.saturating_sub(MAX_LINES).max(place.oldest)..self.from
        } else if need.end.saturating_add(page) > self.known {
            self.known..self.known.saturating_add(MAX_LINES)
        } else {
            return None;
        };
        let missing = missing.start..missing.end.min(place.top);
        (!missing.is_empty()).then_some(missing)
    }

    pub fn fill(&mut self, lines: Lines) {
        let end = lines.from.saturating_add(lines.rows.len() as u64);
        if end == self.from {
            for row in lines.rows.into_iter().rev() {
                self.rows.push_front(row);
            }
            self.from = lines.from;
            return;
        }
        if lines.from != self.known || self.known <= self.from {
            self.rows.clear();
            self.from = lines.from;
        }
        for (line, row) in (lines.from..).zip(lines.rows) {
            match self.rows.get_mut((line - self.from) as usize) {
                Some(kept) => *kept = row,
                None => self.rows.push_back(row),
            }
        }
        self.known = end;
    }

    /// Before the first lines of `screen` move up to make `top` the first one.
    pub fn keep(&mut self, screen: &Screen, top: u64) {
        let old = screen.frame.top;
        if self.end() == old && top > old {
            let gone = usize::try_from(top - old).unwrap_or(usize::MAX);
            self.rows.extend(screen.rows.iter().take(gone).cloned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::terminal::{Cursor, Run, Shape, Size};

    fn screen(oldest: u64, top: u64) -> Screen {
        let size = Size {
            columns: 80,
            rows: 24,
        };
        let frame = Frame {
            size,
            top,
            oldest,
            ..Frame::default()
        };
        Screen {
            frame,
            rows: (top..top + 24).map(row).collect(),
        }
    }

    fn row(line: u64) -> Row {
        let run = Run {
            text: line.to_string(),
            columns: 5,
            wide: false,
            style: Default::default(),
        };
        Row {
            runs: vec![run],
            continues: false,
        }
    }

    fn lines(range: Range<u64>) -> Lines {
        Lines {
            from: range.start,
            rows: range.map(row).collect(),
        }
    }

    #[test]
    fn what_somebody_reads_stays_where_it_is() {
        let mut place = Place {
            height: 24,
            ..Place::default()
        };
        place.follow(&screen(0, 1000));
        assert_eq!(place.lines(), 1000..1024);
        place.scroll(-100);
        assert_eq!((place.lines(), place.below()), (900..924, 100));
        place.follow(&screen(0, 1500));
        assert_eq!((place.lines(), place.below()), (900..924, 600));
        // Until the daemon does not have it any more.
        place.follow(&screen(1000, 6000));
        assert_eq!(place.lines(), 1000..1024);
        // A new width gives every line a new number.
        place.scroll(3000);
        assert_eq!(place.below(), 2000);
        place.follow(&screen(6024, 9024));
        assert_eq!((place.lines(), place.below()), (7024..7048, 2000));
        place.scroll(5000);
        assert_eq!((place.lines(), place.below()), (9024..9048, 0));
        // At the end it goes along.
        place.follow(&screen(6024, 9500));
        assert_eq!(place.lines(), 9500..9524);
        place.scroll(-10_000);
        assert_eq!(place.lines(), 6024..6048);
        let mut vim = screen(6024, 9500);
        vim.frame.alternate = true;
        place.follow(&vim);
        place.scroll(-1);
        assert_eq!(place.lines(), 9500..9524);
    }

    #[test]
    fn a_screen_of_another_window_shows_its_end() {
        let mut place = Place {
            height: 10,
            ..Place::default()
        };
        place.follow(&screen(0, 0));
        assert_eq!(place.lines(), 14..24);
        place.scroll(-1);
        assert_eq!((place.lines(), place.below()), (13..23, 1));
        place.scroll(-100);
        assert_eq!(place.lines(), 0..10);
        // And a smaller one what is before it only on demand.
        place.go_to_end();
        place.height = 40;
        place.follow(&screen(0, 100));
        assert_eq!(place.lines(), 100..140);
        place.scroll(-1);
        assert_eq!(place.lines(), 99..139);
    }

    #[test]
    fn blank_rows_below_a_prompt_need_not_be_in_sight() {
        let mut place = Place {
            height: 10,
            ..Place::default()
        };
        let mut higher = screen(0, 100);
        higher.rows[3..].fill(Row::default());
        place.follow(&higher);
        assert_eq!(place.lines(), 100..110);
        let cursor = |row| {
            Some(Cursor {
                row,
                column: 0,
                shape: Shape::Block,
            })
        };
        higher.frame.cursor = cursor(12);
        place.follow(&higher);
        assert_eq!(place.lines(), 103..113);
        higher.frame.cursor = cursor(65_535);
        place.follow(&higher);
        assert_eq!(place.lines(), 114..124);
        place.height = 24;
        place.follow(&higher);
        assert_eq!(place.lines(), 100..124);
    }

    #[test]
    fn the_scroll_bar_goes_from_the_oldest_line_to_the_end() {
        let bar = Shared::default();
        let mut place = Place {
            height: 24,
            ..Place::default()
        };
        place.follow(&screen(500, 5500));
        bar.change(|all| *all = place);
        let all = bar.content_size().height;
        assert_eq!(all, px(code_line() * 5024.));
        assert_eq!(bar.offset().y, px(code_line() * 24.) - all);
        bar.set_offset(point(px(0.), px(code_line() * -100.4)));
        assert_eq!(bar.get().lines(), 600..624);
        bar.set_offset(bar.offset());
        assert_eq!(bar.get().lines(), 600..624);
        bar.set_offset(point(px(0.), px(code_line() * 24.) - all));
        assert_eq!(bar.get().below(), 0);
    }

    /// Answers until nothing is missing. Returns how often.
    fn load(past: &mut Past, place: &Place) -> usize {
        let mut asked = 0;
        while let Some(missing) = past.missing(place) {
            assert!(missing.end - missing.start <= MAX_LINES);
            assert!(place.oldest <= missing.start && missing.end <= place.top);
            past.fill(lines(missing));
            asked += 1;
            assert!(asked < 5);
        }
        for line in place.lines().start..place.lines().end.min(place.top) {
            assert_eq!(past.row(line), Some(&row(line)), "{line}");
        }
        asked
    }

    #[test]
    fn it_asks_for_what_comes_into_sight() {
        let mut place = Place {
            height: 60,
            ..Place::default()
        };
        place.follow(&screen(100, 5100));
        let mut past = Past::default();
        assert_eq!(load(&mut past, &place), 0);
        let mut asked = 0;
        while place.lines().start > place.oldest {
            place.scroll(-7);
            asked += load(&mut past, &place);
        }
        // All 5,000 in as few pieces as that takes.
        assert!(asked <= 11, "{asked}");
        for (first, most) in [(2000, 0), (100, 0), (5099, 0)] {
            place.go_to(first);
            assert_eq!(load(&mut past, &place), most);
        }
        // To another place without what is between.
        past.clear();
        for first in [3000, 100, 4900, 1200, 1700, 1100] {
            place.go_to(first);
            assert!(load(&mut past, &place) <= 2, "{first}");
        }
    }

    #[test]
    fn what_moves_up_from_the_screen_is_there_at_once_and_asked_for_again() {
        let mut place = Place {
            height: 24,
            ..Place::default()
        };
        place.follow(&screen(0, 1000));
        place.scroll(-10);
        let mut past = Past::default();
        load(&mut past, &place);
        let mut before = screen(0, 1000);
        // This one changes before it is out of sight.
        before.rows[3] = row(7);
        past.keep(&before, 1005);
        place.follow(&screen(0, 1005));
        assert_eq!(past.row(1003), Some(&row(7)));
        assert_eq!(past.row(1004), Some(&row(1004)));
        assert_eq!(past.missing(&place), Some(1000..1005));
        load(&mut past, &place);
    }
}
