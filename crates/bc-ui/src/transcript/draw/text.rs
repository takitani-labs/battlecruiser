use super::Draw;
use crate::theme::MONO_FONT;
use crate::transcript::body::Content;
use crate::transcript::rows::Kind;
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, Hsla, ParentElement as _, SharedString,
    StrikethroughStyle, Styled as _, StyledText, UnderlineStyle, div, px,
};
use std::ops::Range;

impl Draw<'_, '_> {
    /// The ground of what is marked at this place in the text of the row, and where another one begins.
    fn ground(&self, at: usize, end: usize, selected: &Range<usize>) -> (Option<Hsla>, usize) {
        let marks = &self.marks;
        let n = marks.all.partition_point(|mark| mark.end <= at);
        let found = marks.all.get(n).cloned().unwrap_or_default();
        let mut ground = None;
        let mut next = end;
        // The last one lies above the others.
        for (range, colour) in [
            (&found, self.p.found),
            (&marks.here, self.p.found_here),
            (selected, self.p.selection),
        ] {
            if range.contains(&at) {
                ground = Some(colour);
                next = next.min(range.end);
            } else if range.start > at {
                next = next.min(range.start);
            }
        }
        (ground, next)
    }

    /// A piece of a line that nobody can select, which begins at this place of what `words` says of the row.
    pub(super) fn marked(&self, text: SharedString, start: usize) -> StyledText {
        let mut spans = vec![];
        let end = start + text.len();
        let mut at = start;
        while at < end {
            let (ground, next) = self.ground(at, end, &(0..0));
            if ground.is_some() {
                let style = HighlightStyle {
                    background_color: ground,
                    ..HighlightStyle::default()
                };
                spans.push((at - start..next - start, style));
            }
            at = next;
        }
        StyledText::new(text).with_highlights(spans)
    }

    pub(super) fn plain(&self) -> Div {
        self.range(0..self.row.text().len())
    }

    pub(super) fn range(&self, part: Range<usize>) -> Div {
        let text = self.row.text();
        let selected = self.view.selection.selected(self.ix, text.len());
        let mut spans = vec![];
        let mut code = vec![];
        let mut paint = |r: Range<usize>, style: HighlightStyle| {
            let start = r.start.max(part.start);
            let end = r.end.min(part.end);
            if end <= start {
                return;
            }
            let mut at = start;
            while at < end {
                let (ground, next) = self.ground(at, end, &selected);
                let style = HighlightStyle {
                    background_color: ground.or(style.background_color),
                    ..style
                };
                if style != HighlightStyle::default() {
                    spans.push((at - part.start..next - part.start, style));
                }
                at = next;
            }
        };
        let mut at = 0;
        if let Some(rich) = self.row.rich() {
            for (range, s) in &rich.spans {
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
            let color = if line.sign == Some('+') {
                self.p.add_word
            } else {
                self.p.del_word
            };
            paint(
                r.clone(),
                HighlightStyle {
                    color: Some(self.p.text),
                    background_color: Some(color),
                    ..Default::default()
                },
            );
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
