use super::Draw;
use crate::theme::MONO_FONT;
use crate::transcript::body::Content;
use crate::transcript::rows::Kind;
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, ParentElement as _, StrikethroughStyle,
    Styled as _, StyledText, UnderlineStyle, div, px,
};
use std::ops::Range;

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
            let start = r.start.max(part.start);
            let end = r.end.min(part.end);
            if end <= start {
                return;
            }
            let a = selected.start.clamp(start, end);
            let b = selected.end.clamp(a, end);
            let normal = style != HighlightStyle::default();
            if normal && start < a {
                spans.push((start - part.start..a - part.start, style));
            }
            if a < b {
                spans.push((
                    a - part.start..b - part.start,
                    HighlightStyle {
                        background_color: Some(self.p.selection),
                        ..style
                    },
                ));
            }
            if normal && b < end {
                spans.push((b - part.start..end - part.start, style));
            }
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
