use super::Draw;
use crate::theme::{MONO_FONT, Palette};
use crate::transcript::body::{Content, Line};
use crate::transcript::rows::Kind;
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, ParentElement as _, StrikethroughStyle,
    Styled as _, StyledText, UnderlineStyle, div, px,
};
use std::ops::Range;

/// `range` of a text in this style, as far as it is in the `part` that is drawn, with what is `selected` on a ground of its
/// own. Counted from the start of the part.
fn highlights(
    part: &Range<usize>,
    selected: &Range<usize>,
    range: Range<usize>,
    style: HighlightStyle,
    p: &Palette,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> + use<> {
    let start = range.start.max(part.start);
    let end = range.end.min(part.end).max(start);
    let a = selected.start.clamp(start, end);
    let b = selected.end.clamp(a, end);
    let ground = HighlightStyle {
        background_color: Some(p.selection),
        ..style
    };
    let from = part.start;
    [(start..a, style), (a..b, ground), (b..end, style)]
        .into_iter()
        .filter(|(range, style)| !range.is_empty() && *style != HighlightStyle::default())
        .map(move |(range, style)| (range.start - from..range.end - from, style))
}

/// The words of a line that are different in the other one.
fn changed(line: &Line, p: &Palette) -> HighlightStyle {
    HighlightStyle {
        color: Some(p.text),
        background_color: Some(match line.sign {
            Some('+') => p.add_word,
            _ => p.del_word,
        }),
        ..Default::default()
    }
}

/// `part` of a line that is no row of a conversation.
pub(crate) fn code(
    line: &Line,
    part: Range<usize>,
    selected: Range<usize>,
    p: &Palette,
) -> StyledText {
    let plain = HighlightStyle::default;
    let word = line.change.clone().unwrap_or(0..0);
    let spans = [
        (0..word.start, plain()),
        (word.clone(), changed(line, p)),
        (word.end..line.text.len(), plain()),
    ]
    .into_iter()
    .flat_map(|(range, style)| highlights(&part, &selected, range, style, p));
    let text = line.text.get(part.clone()).unwrap_or_default();
    StyledText::new(text.to_owned()).with_highlights(spans.collect::<Vec<_>>())
}

impl Draw<'_, '_> {
    pub(super) fn plain(&self) -> Div {
        self.range(0..self.row.text().len())
    }

    pub(super) fn range(&self, part: Range<usize>) -> Div {
        let text = self.row.text();
        let selected = self.view.selection.selected(self.ix, text.len());
        let mut spans = vec![];
        let mut code = vec![];
        let mut paint = |r: Range<usize>, style: HighlightStyle| {
            spans.extend(highlights(&part, &selected, r, style, self.p));
        };
        let mut at = 0;
        if let Some(segment) = self.row.segment() {
            for (range, s) in &segment.text.spans {
                paint(at..range.start, HighlightStyle::default());
                let start = range.start.max(part.start);
                let end = range.end.min(part.end);
                if s.code && start < end {
                    code.push((start - part.start..end - part.start, MONO_FONT.into()));
                }
                paint(
                    range.clone(),
                    HighlightStyle {
                        font_weight: s.bold.then_some(FontWeight::SEMIBOLD),
                        font_style: s.italic.then_some(FontStyle::Italic),
                        underline: s.link.is_some().then_some(UnderlineStyle {
                            thickness: px(1.),
                            color: None,
                            wavy: false,
                        }),
                        strikethrough: s.strike.then_some(StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        }),
                        background_color: s.code.then_some(self.p.code),
                        ..Default::default()
                    },
                );
                at = range.end;
            }
        } else if let Kind::Part { content, .. } = &self.row.kind
            && let Content::Text(line) = content.as_ref()
            && let Some(r) = &line.change
        {
            paint(0..r.start, HighlightStyle::default());
            paint(r.clone(), changed(line, self.p));
            at = r.end;
        } else if let Kind::Failure {
            command: Some(_), ..
        } = &self.row.kind
            && let Some(i) = text.find("Continue.")
        {
            paint(0..i, HighlightStyle::default());
            at = i + "Continue.".len();
            paint(
                i..at,
                HighlightStyle {
                    background_color: Some(self.p.fill),
                    ..Default::default()
                },
            );
        }
        paint(at..text.len(), HighlightStyle::default());
        let Some(s) = text.get(part.clone()) else {
            return div();
        };
        let text = StyledText::new(s)
            .with_highlights(spans)
            .with_font_family_overrides(code);
        let layout = text.layout().clone();
        div()
            .relative()
            .min_w_0()
            .cursor_text()
            .child(text)
            .child(self.view.frame.register(self.row.key, part.start, layout))
    }
}
