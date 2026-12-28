use super::Draw;
use crate::code::{Language, Reader, Span};
use crate::theme::{MONO_FONT, Palette};
use crate::transcript::body::{Content, Line};
use crate::transcript::document::Shape;
use crate::transcript::links::Link;
use crate::transcript::markdown::Style;
use crate::transcript::rows::{Kind, Row};
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, Hsla, ParentElement as _, SharedString,
    StrikethroughStyle, Styled as _, StyledText, UnderlineStyle, div, prelude::FluentBuilder as _,
    px,
};
use std::ops::Range;

/// What is in a command, as far as one line of it can be in sight.
pub(super) fn shell(text: &str) -> Box<[Span]> {
    Reader::new(Language::Shell).line(&text[..text.floor_char_boundary(256)])
}

pub(crate) fn command(text: SharedString, p: &Palette) -> StyledText {
    let tokens = shell(&text);
    let inks = Text {
        tokens: &tokens,
        ..Text::default()
    };
    inks.styled(text, p)
}

#[derive(Default)]
pub(crate) struct Text<'a> {
    prose: &'a [(Range<usize>, Style)],
    heading: bool,
    plain_files: bool,
    tokens: &'a [Span],
    mark: Option<(Range<usize>, Hsla)>,
    found: &'a [Range<usize>],
    here: Range<usize>,
}

impl<'a> Text<'a> {
    pub fn line(line: &'a Line, p: &Palette) -> Self {
        let word = if line.sign == Some('+') {
            p.add_word
        } else {
            p.del_word
        };
        Self {
            tokens: &line.tokens,
            mark: line.change.clone().map(|r| (r, word)),
            ..Self::default()
        }
    }

    fn row(row: &'a Row, p: &Palette) -> Self {
        let mut text = Self::default();
        if let Some(rich) = row.rich() {
            text.prose = &rich.spans;
            match row.segment().map(|s| &s.shape) {
                Some(Shape::Code { tokens, .. }) => text.tokens = tokens,
                Some(Shape::Prose(level)) => text.heading = *level > 0,
                _ => {}
            }
        } else if let Kind::Part { content, .. } = &row.kind
            && let Content::Text(line) = content.as_ref()
        {
            return Self::line(line, p);
        } else if let Kind::Failure {
            command: Some(_), ..
        } = &row.kind
            && let Some(i) = row.text().find("Continue.")
        {
            text.mark = Some((i..i + "Continue.".len(), p.fill));
        }
        text
    }

    /// The style on the ground of what is marked at this place, and where another ground begins.
    fn on_ground(
        &self,
        at: usize,
        end: usize,
        selected: &Range<usize>,
        style: HighlightStyle,
        p: &Palette,
    ) -> (HighlightStyle, usize) {
        let (mark, word) = self.mark.clone().unwrap_or((0..0, p.fill));
        let n = self.found.partition_point(|found| found.end <= at);
        let found = self.found.get(n).cloned().unwrap_or_default();
        let (mut style, mut next) = (style, end);
        // The last one lies above the others.
        for (range, ground) in [
            (&mark, word),
            (&found, p.found),
            (&self.here, p.found_here),
            (selected, p.selection),
        ] {
            if range.contains(&at) {
                style.background_color = Some(ground);
                next = next.min(range.end);
            } else if range.start > at {
                next = next.min(range.start);
            }
        }
        // It is too light for the other inks.
        if style.background_color == Some(p.found_here) {
            style.color = Some(p.text);
        }
        (style, next)
    }

    pub fn paint(
        &self,
        part: &Range<usize>,
        selected: &Range<usize>,
        p: &Palette,
        mut emit: impl FnMut(Range<usize>, HighlightStyle, bool),
    ) {
        let base = HighlightStyle {
            color: self.heading.then_some(p.title),
            ..Default::default()
        };
        let mut draw = |r: Range<usize>, style: HighlightStyle, mono| {
            let mut at = r.start;
            while at < r.end {
                let (style, next) = self.on_ground(at, r.end, selected, style, p);
                emit(at - part.start..next - part.start, style, mono);
                at = next;
            }
        };
        let mut at = part.start;
        let mut ink = |r: Range<usize>, style: HighlightStyle, mono| {
            let start = r.start.max(part.start);
            let end = r.end.min(part.end);
            draw(at..start, base, false);
            draw(start..end, style, mono);
            at = end;
        };
        let first = self.prose.partition_point(|(r, _)| r.end <= part.start);
        for (r, s) in self.prose[first..]
            .iter()
            .take_while(|(r, _)| r.start < part.end)
        {
            let link = match &s.link {
                Some(Link::File(_)) => !self.plain_files,
                Some(_) => true,
                None => false,
            };
            let color = if link {
                Some(p.link)
            } else if s.code {
                Some(p.name)
            } else if s.bold && !self.heading {
                Some(p.strong)
            } else {
                base.color
            };
            ink(
                r.clone(),
                HighlightStyle {
                    color,
                    font_weight: s.bold.then_some(FontWeight::SEMIBOLD),
                    font_style: s.italic.then_some(FontStyle::Italic),
                    underline: link.then_some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(p.link),
                        wavy: false,
                    }),
                    strikethrough: s.strike.then_some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
                s.code,
            );
        }
        let first = self.tokens.partition_point(|s| s.range().end <= part.start);
        for span in self.tokens[first..]
            .iter()
            .take_while(|s| s.range().start < part.end)
        {
            ink(
                span.range(),
                HighlightStyle::color(p.ink(span.token)),
                false,
            );
        }
        draw(at..part.end, base, false);
    }

    fn styled(&self, text: SharedString, p: &Palette) -> StyledText {
        let mut spans = vec![];
        self.paint(&(0..text.len()), &(0..0), p, |range, style, _| {
            if style != HighlightStyle::default() {
                spans.push((range, style));
            }
        });
        StyledText::new(text).with_highlights(spans)
    }
}

impl Draw<'_, '_> {
    /// A piece of a line that nobody can select, which begins at this place of what `words` says of the row.
    pub(super) fn marked(&self, text: SharedString, start: usize, tokens: &[Span]) -> StyledText {
        let own = |r: &Range<usize>| r.start.saturating_sub(start)..r.end.saturating_sub(start);
        let found: Vec<_> = self.marks.all.iter().map(own).collect();
        let runs = Text {
            tokens,
            found: &found,
            here: own(&self.marks.here),
            ..Text::default()
        };
        runs.styled(text, self.p)
    }

    pub(super) fn plain(&self) -> Div {
        self.range(0..self.row.text().len())
    }

    pub(super) fn range(&self, part: Range<usize>) -> Div {
        let text = self.row.text();
        let selected = self.view.selection.selected(self.ix, text.len());
        let mut spans = vec![];
        let mut code = vec![];
        let runs = Text {
            found: &self.marks.all,
            here: self.marks.here.clone(),
            plain_files: !self.view.store.read(self.cx).has(bc_proto::Feature::File),
            ..Text::row(self.row, self.p)
        };
        runs.paint(&part, &selected, self.p, |range, style, mono| {
            if mono {
                code.push((range.clone(), MONO_FONT.into()));
            }
            if style != HighlightStyle::default() {
                spans.push((range, style));
            }
        });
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
            .map(|d| {
                if self
                    .view
                    .link
                    .as_ref()
                    .is_some_and(|hit| hit.key == self.row.key && part.contains(&hit.start))
                {
                    d.cursor_pointer()
                } else {
                    d.cursor_text()
                }
            })
            .child(text)
            .child(
                self.view
                    .frame
                    .register(self.row.key, self.ix, part.start, layout),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::body::Body;
    use crate::transcript::document::Document;
    use crate::transcript::rows::Key;
    use gpui_component::theme::ThemeMode;

    #[test]
    fn a_line_is_cut_where_its_ground_changes() {
        let p = Palette::new(ThemeMode::Dark);
        let cut = |part: Range<usize>, word, selected| {
            let text = Text {
                mark: Some((word, p.fill)),
                ..Text::default()
            };
            let mut pieces = vec![];
            text.paint(&part, &selected, &p, |r, _, _| pieces.push(r.len()));
            pieces
        };
        assert_eq!(cut(0..9, 0..0, 0..0), [9]);
        assert_eq!(cut(0..9, 2..4, 3..7), [2, 1, 1, 3, 2]);
        // Only a part of a long line is drawn.
        assert_eq!(cut(5..8, 2..6, 0..100), [1, 2]);
        assert_eq!(cut(5..8, 0..2, 9..12), [3]);
        assert!(cut(0..0, 0..0, 0..3).is_empty());
    }

    #[test]
    fn found_words_keep_their_inks_besides_where_the_person_is() {
        let p = Palette::new(ThemeMode::Dark);
        let line = "ls --all ls";
        let tokens = shell(line);
        let text = Text {
            tokens: &tokens,
            found: &[0..2, 5..8, 9..11],
            here: 5..8,
            ..Text::default()
        };
        let mut seen = vec![];
        text.paint(&(0..line.len()), &(7..10), &p, |r, style, _| {
            seen.push((&line[r], style.color, style.background_color));
        });
        assert_eq!(
            seen,
            [
                ("ls", Some(p.link), Some(p.found)),
                (" ", None, None),
                ("--", Some(p.option), None),
                ("al", Some(p.text), Some(p.found_here)),
                ("l", Some(p.option), Some(p.selection)),
                (" ", None, Some(p.selection)),
                ("l", None, Some(p.selection)),
                ("s", None, Some(p.found)),
            ]
        );
    }

    #[test]
    fn without_file_links_the_name_keeps_the_style_of_its_words() {
        let p = Palette::new(ThemeMode::Dark);
        let paint = |style| {
            let text = Text {
                prose: &[(0..4, style)],
                plain_files: true,
                ..Text::default()
            };
            let mut seen = Vec::new();
            text.paint(&(0..4), &(0..0), &p, |r, style, mono| {
                seen.push((r, style, mono))
            });
            seen
        };
        for (bold, code) in [(false, false), (true, false), (false, true)] {
            let mut style = Style {
                bold,
                code,
                ..Style::default()
            };
            let plain = paint(style.clone());
            style.link = Some(Link::File("a.md".into()));
            assert_eq!(paint(style), plain);
        }
    }

    #[test]
    fn links_code_strong_words_and_headings_keep_their_order() {
        let p = Palette::new(ThemeMode::Dark);
        let doc = Document::file("# head **bold `name` [`go`](https://example.org)**\n\n**bold**");
        for (n, segment) in doc.rows.iter().enumerate() {
            let row = Row {
                key: Key::Answer(bc_proto::ItemId(1), n),
                kind: Kind::Markdown {
                    segment: segment.clone(),
                    thinking: true,
                    last: true,
                },
            };
            let text = row.text();
            let mut seen = Vec::new();
            Text::row(&row, &p).paint(&(0..text.len()), &(0..0), &p, |r, style, mono| {
                let word = text[r].trim();
                if word.is_empty() {
                    return;
                }
                assert_eq!(mono, matches!(word, "go" | "name"));
                assert_eq!(style.background_color, None);
                if word == "go" {
                    let line = style.underline.unwrap();
                    assert_eq!((line.thickness, line.color), (px(1.), Some(p.link)));
                }
                if word != "head" {
                    assert_eq!(style.font_weight, Some(FontWeight::SEMIBOLD));
                }
                seen.push((word, style.color.unwrap()));
            });
            if n == 0 {
                assert_eq!(
                    seen,
                    [
                        ("head", p.title),
                        ("bold", p.title),
                        ("name", p.name),
                        ("go", p.link)
                    ]
                );
            } else {
                assert_eq!(seen, [("bold", p.strong)]);
            }
        }
    }

    #[test]
    fn a_changed_word_and_a_selection_only_change_the_ground() {
        let p = Palette::new(ThemeMode::Light);
        let body = Body::read(
            bc_proto::Format::Diff,
            "@@\n-let x = 123;\n+let x = 456;\n".into(),
            Language::Rust,
        );
        for (row, ground) in [(1, p.del_word), (2, p.add_word)] {
            let Content::Text(line) = body.rows[row].as_ref() else {
                panic!()
            };
            let mut actual = vec![];
            Text::line(line, &p).paint(&(8..13), &(10..11), &p, |r, style, _| {
                actual.push((r, style.color, style.background_color));
            });
            assert_eq!(
                actual,
                [
                    (0..1, None, None),
                    (1..2, Some(p.strong), Some(ground)),
                    (2..3, Some(p.strong), Some(p.selection)),
                    (3..4, Some(p.strong), Some(ground)),
                    (4..5, None, None)
                ]
            );
        }
    }
}
