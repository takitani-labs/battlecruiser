use super::{Ask, Card, Pane, view::Block};
use crate::theme::{CONTROL, GUTTER, LINE, Themed as _};
use crate::transcript::chunks;
use crate::widgets::Type as _;
use gpui::{
    Context, Div, IntoElement, ListAlignment, ListState, ParentElement as _, SharedString,
    Styled as _, div, list, prelude::FluentBuilder as _, px,
};
use std::ops::Range;

/// More lines than this are drawn only where they can be seen, and so is what takes as much room.
const MOST: usize = 100;

/// What is asked in many lines, like the names of all the files that change. The reason comes after the last one.
pub(super) struct Long {
    text: SharedString,
    lines: Vec<Range<usize>>,
    pub list: ListState,
}

impl Long {
    pub fn new(ask: &Ask) -> Option<Self> {
        let Ask::Approval {
            subject, reason, ..
        } = ask
        else {
            return None;
        };
        let lines: Vec<_> = chunks(subject, 1).map(|(line, _)| line).collect();
        let rows = lines.len() + usize::from(!reason.is_empty());
        (lines.len() > MOST || subject.len() > MOST * 100).then(|| Self {
            text: subject.clone().into(),
            lines,
            list: ListState::new(rows, ListAlignment::Top, px(200.)),
        })
    }

    pub fn draw(&self, cx: &Context<Pane>) -> Div {
        let row = cx.processor(|pane: &mut Pane, row, _, cx| {
            let card = pane.current().and_then(|s| s.card.as_ref());
            let row = card.and_then(|card| card.row(row, cx));
            row.unwrap_or_else(div).into_any_element()
        });
        // The card is never as high as this, and it takes what it has.
        div()
            .h(px(LINE * MOST as f32))
            .child(list(self.list.clone(), row).size_full())
    }
}

impl Card {
    fn row(&self, row: usize, cx: &Context<Pane>) -> Option<Div> {
        let long = self.long.as_ref()?;
        let Some(line) = long.lines.get(row) else {
            return Some(self.reason(cx)?.pr(px(GUTTER)));
        };
        let line = self
            .piece(Block::Body, &long.text, line.clone(), cx)
            .mono()
            .min_h(px(LINE))
            .bg(cx.palette().display)
            .px(px(12.))
            .when(row == 0, |d| d.pt(px(4.)).rounded_t(px(CONTROL)))
            .when(row + 1 == long.lines.len(), |d| {
                d.pb(px(4.)).rounded_b(px(CONTROL))
            });
        Some(div().pr(px(GUTTER)).child(line))
    }
}
