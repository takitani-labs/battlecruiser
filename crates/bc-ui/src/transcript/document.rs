use super::markdown::{self, Block, Rich};
use crate::code::{Language, Reader, Span};
use gpui::SharedString;
use pulldown_cmark::Alignment;
use std::ops::Range;
use std::sync::Arc;
use unicode_width::UnicodeWidthChar;

pub fn columns(line: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut column = 0;
    line.char_indices().map(move |(byte, c)| {
        column += if c == '\t' {
            4 - column % 4
        } else {
            c.width().unwrap_or(0)
        };
        (byte + c.len_utf8(), column)
    })
}

#[derive(Debug, PartialEq)]
pub enum Shape {
    Prose(u8),
    Code {
        source: Option<SharedString>,
        tokens: Box<[Span]>,
        columns: usize,
    },
    Table {
        columns: Arc<[(usize, Alignment)]>,
        cells: Vec<Range<usize>>,
    },
    Rule,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Marker {
    Number(u64),
    Dot,
    Task(bool),
}

#[derive(Debug, PartialEq)]
pub struct Segment {
    pub text: Rich,
    pub shape: Shape,
    pub indent: usize,
    pub quotes: usize,
    pub marker: Option<Marker>,
    pub gap: bool,
    pub block: usize,
    pub last: bool,
    pub continuation: bool,
}

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Checkpoint {
    pub byte: usize,
    pub row: usize,
}

#[derive(Default, Debug)]
pub struct Document {
    pub rows: Vec<Arc<Segment>>,
    pub resume: Checkpoint,
    pub bytes: usize,
}

fn has_reference(text: &str, from: usize) -> bool {
    let start = text.floor_char_boundary(from.saturating_sub(1));
    let Some(at) = text[start..].find("]:") else {
        return false;
    };
    let line = text[..start + at].rfind(['\r', '\n']).map_or(0, |i| i + 1);
    text[line..].split(['\r', '\n']).any(|mut line| {
        loop {
            line = line.trim_start_matches([' ', '\t', '>']);
            if line.starts_with('[') {
                return line.contains("]:");
            }
            let Some((mark, rest)) = line.split_once([' ', '\t']) else {
                return false;
            };
            if !matches!(mark, "-" | "+" | "*")
                && !mark
                    .strip_suffix(['.', ')'])
                    .is_some_and(|n| n.parse::<u32>().is_ok())
            {
                return false;
            }
            line = rest;
        }
    })
}

impl Document {
    pub fn parse(tail: &str, start: Checkpoint) -> Self {
        Self::new(tail, start, markdown::parse(tail))
    }

    /// Nothing is ever added to it.
    pub fn file(text: &str) -> Self {
        Self::new(text, Checkpoint::default(), markdown::parse_file(text))
    }

    pub fn code(text: &str, language: Language) -> Self {
        let source = text
            .strip_prefix('\u{feff}')
            .unwrap_or(text)
            .replace('\r', "");
        Self::new(
            text,
            Checkpoint::default(),
            vec![(0, Block::Code(source.into(), language))],
        )
    }

    fn new(tail: &str, start: Checkpoint, blocks: Vec<(usize, Block)>) -> Self {
        let mut rows = Vec::new();
        let mut resume = start;
        // The last line may still become a setext heading, a table, or part of the preceding list.
        let keep = blocks.len().saturating_sub(2);
        for (i, (offset, block)) in blocks.into_iter().enumerate() {
            if i == keep && !has_reference(tail, 0) {
                resume = Checkpoint {
                    byte: start.byte + offset,
                    row: start.row + rows.len(),
                };
            }
            Layout::default().push(block, start.row, &mut rows);
        }
        Self {
            rows,
            resume,
            bytes: start.byte + tail.len(),
        }
    }

    pub fn start(&self, source: &str) -> Checkpoint {
        // A new reference definition can turn earlier plain text into a link.
        if !source.is_char_boundary(self.resume.byte) || has_reference(source, self.bytes) {
            Checkpoint::default()
        } else {
            self.resume
        }
    }

    pub fn replace(&mut self, start: Checkpoint, tail: Self) {
        self.rows.truncate(start.row);
        self.rows.extend(tail.rows);
        self.resume = tail.resume;
        self.bytes = tail.bytes;
    }
}

#[derive(Default, Clone)]
struct Layout {
    indent: usize,
    quotes: usize,
    marker: Option<Marker>,
    tight: bool,
}

impl Layout {
    fn push(&mut self, block: Block, base: usize, out: &mut Vec<Arc<Segment>>) {
        let first = base + out.len();
        match block {
            Block::Quote(children) => {
                self.quotes += 1;
                for child in children {
                    self.push(child, base, out);
                }
                self.quotes -= 1;
            }
            Block::List(start, children) => {
                self.indent += 1;
                for (i, child) in children.into_iter().enumerate() {
                    self.tight = (i > 0 || self.indent > 1)
                        && !out.last().is_some_and(|row| {
                            matches!(row.shape, Shape::Code { .. } | Shape::Table { .. })
                        });
                    self.marker = Some(
                        start.map_or(Marker::Dot, |n| Marker::Number(n.saturating_add(i as u64))),
                    );
                    self.push(child, base, out);
                }
                self.indent -= 1;
            }
            Block::Item(checked, children) => {
                if let Some(value) = checked {
                    self.marker = Some(Marker::Task(value));
                }
                for child in children {
                    self.push(child, base, out);
                }
                if self.marker.is_some() {
                    self.push(Block::Paragraph(Rich::default()), base, out);
                }
            }
            Block::Paragraph(_) | Block::Heading(..) => {
                let (level, text) = match block {
                    Block::Heading(n, text) => (n, text),
                    Block::Paragraph(text) => (0, text),
                    _ => return,
                };
                for (range, continuation) in chunks(&text.text, 12) {
                    let last = range.end == text.text.len();
                    let mut line = self.line(text.slice(range), Shape::Prose(level), first, last);
                    line.continuation = continuation;
                    line.gap &= first == base + out.len();
                    out.push(Arc::new(line));
                }
            }
            Block::Code(source, language) => {
                let mut reader = Reader::new(language);
                let columns = source
                    .lines()
                    .flat_map(columns)
                    .map(|(_, col)| col)
                    .max()
                    .unwrap_or(0);
                let code = source.strip_suffix('\n').unwrap_or(&source);
                for (i, line) in code.split('\n').enumerate() {
                    let shape = Shape::Code {
                        tokens: reader.line(line),
                        source: (i == 0).then(|| source.clone()),
                        columns,
                    };
                    let mut row = self.line(Rich::plain(line), shape, first, false);
                    row.gap &= i == 0;
                    out.push(Arc::new(row));
                }
                if let Some(row) = out.last_mut().and_then(Arc::get_mut) {
                    row.last = true;
                }
            }
            Block::Table(align, rows) => {
                let mut columns: Vec<_> = align.into_iter().map(|a| (72, a)).collect();
                for row in &rows {
                    for (cell, (width, _)) in row.iter().zip(&mut columns) {
                        let estimate: usize = cell
                            .text
                            .chars()
                            .map(|c| match c {
                                'W' | 'M' | '@' => 15,
                                _ if c.is_ascii() => 10,
                                _ => 16,
                            })
                            .sum();
                        *width = (*width).max(estimate + 24);
                    }
                }
                let columns: Arc<[_]> = columns.into();
                let count = rows.len();
                for (i, row) in rows.into_iter().enumerate() {
                    let mut text = String::new();
                    let mut spans = Vec::new();
                    let mut cells = vec![];
                    for cell in row {
                        if !cells.is_empty() {
                            text.push('\t');
                        }
                        let start = text.len();
                        text.push_str(&cell.text);
                        cells.push(start..text.len());
                        spans.extend(
                            cell.spans
                                .into_iter()
                                .map(|(r, s)| (start + r.start..start + r.end, s)),
                        );
                    }
                    let shape = Shape::Table {
                        columns: columns.clone(),
                        cells,
                    };
                    let mut segment = self.line(
                        Rich {
                            text: text.into(),
                            spans,
                        },
                        shape,
                        first,
                        i + 1 == count,
                    );
                    segment.gap &= i == 0;
                    out.push(Arc::new(segment));
                }
            }
            Block::Rule => out.push(Arc::new(self.line(
                Rich::default(),
                Shape::Rule,
                first,
                true,
            ))),
        }
    }

    fn line(&mut self, text: Rich, shape: Shape, block: usize, last: bool) -> Segment {
        Segment {
            text,
            shape,
            block,
            last,
            continuation: false,
            indent: self.indent,
            quotes: self.quotes,
            marker: self.marker.take(),
            gap: block > 0 && !std::mem::take(&mut self.tight),
        }
    }
}

// Ranges omit the newline between rows. Long physical lines break only at UTF-8 boundaries, and `true` marks their rest.
pub fn chunks(text: &str, lines: usize) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start > text.len() {
            return None;
        }
        let mut end = text.floor_char_boundary((start + 1536).min(text.len()));
        if let Some((i, _)) = text[start..end].match_indices('\n').nth(lines - 1) {
            end = start + i;
        } else if end < text.len()
            && let Some(i) = text[start..end].rfind(char::is_whitespace)
            && i > 768
        {
            end = start + i;
            if text.as_bytes().get(end) != Some(&b'\n') {
                end = text.ceil_char_boundary(end + 1);
            }
        }
        let chunk = (start..end, start > 0 && !text[..start].ends_with('\n'));
        start = end + usize::from(end == text.len() || text.as_bytes().get(end) == Some(&b'\n'));
        Some(chunk)
    })
}
