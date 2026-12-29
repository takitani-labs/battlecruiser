use super::{Ask, Card, Pane, view::Block};
use crate::theme::{CONTROL, GUTTER, Themed as _, code_line, fonts_version};
use crate::transcript::chunks;
use crate::widgets::Type as _;
use gpui::{
    Context, Div, IntoElement, ListAlignment, ListState, ParentElement as _, SharedString,
    Styled as _, div, list, prelude::FluentBuilder as _, px,
};
use std::cell::Cell;
use std::ops::Range;

/// More lines than this are drawn only where they can be seen, and so is what takes as much room.
const MOST: usize = 100;

/// Up to this many are measured before the first one is drawn. Only then the thumb of the scrollbar is in the right place.
const MEASURED: usize = 1000;

/// What is asked in many lines, like the names of all the files that change. The reason comes before the first one.
pub(super) struct Long {
    text: SharedString,
    lines: Vec<Range<usize>>,
    pub list: ListState,
    pub thumb: bool,
    fonts: Cell<usize>,
}

impl Long {
    pub fn new(ask: &Ask) -> Option<Self> {
        let Ask::Approval { subject, .. } = ask else {
            return None;
        };
        let lines: Vec<_> = chunks(subject, 1).map(|(line, _)| line).collect();
        let more_than = |most| lines.len() > most || subject.len() > most * 100;
        if !more_than(MOST) {
            return None;
        }
        let thumb = !more_than(MEASURED);
        let list = ListState::new(1 + lines.len(), ListAlignment::Top, px(200.));
        Some(Self {
            text: subject.clone().into(),
            lines,
            list: if thumb { list.measure_all() } else { list },
            thumb,
            fonts: Cell::new(fonts_version()),
        })
    }

    pub fn draw(&self, cx: &Context<Pane>) -> Div {
        if self.fonts.replace(fonts_version()) != fonts_version() {
            self.list.remeasure();
        }
        let row = cx.processor(|pane: &mut Pane, row, _, cx| {
            let card = pane.current().and_then(|s| s.card.as_ref());
            let row = card.and_then(|card| card.row(row, cx));
            row.unwrap_or_else(div).into_any_element()
        });
        // The card is never as high as this, and it takes what it has.
        div()
            .h(px(code_line() * MOST as f32))
            .child(list(self.list.clone(), row).size_full())
    }
}

impl Card {
    fn row(&self, row: usize, cx: &Context<Pane>) -> Option<Div> {
        let long = self.long.as_ref()?;
        let Some(row) = row.checked_sub(1) else {
            return Some(self.reason(cx)?.pr(px(GUTTER)));
        };
        let line = long.lines.get(row)?;
        let line = self
            .piece(Block::Body, &long.text, line.clone(), cx)
            .code()
            .min_h(px(code_line()))
            .bg(cx.palette().display)
            .px(px(12.))
            .when(row == 0, |d| d.pt(px(4.)).rounded_t(px(CONTROL)))
            .when(row + 1 == long.lines.len(), |d| {
                d.pb(px(4.)).rounded_b(px(CONTROL))
            });
        Some(div().pr(px(GUTTER)).child(line))
    }
}
