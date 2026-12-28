use super::document::{Checkpoint, Document, Segment, chunks, columns};
use crate::code::{Language, Reader, Span};
use crate::format;
use bc_proto::{Format, Part};
use gpui::SharedString;
use std::{ops::Range, sync::Arc};

pub const PREVIEW: usize = 40;
/// Of the end of a file. With the call above it this has room in a small window, so that its last line is in sight.
const LATEST: usize = 12;
/// Stands for a carriage return, which nobody sees.
pub const RETURN: &str = "\u{240d}";

#[derive(Debug, PartialEq)]
pub enum Content {
    Text(Line),
    Markdown(Arc<Segment>),
}

#[derive(Debug, PartialEq)]
pub struct Line {
    pub text: SharedString,
    pub tokens: Box<[Span]>,
    pub kind: Format,
    pub old: Option<u64>,
    pub new: Option<u64>,
    pub sign: Option<char>,
    pub change: Option<Range<usize>>,
    pub continued: bool,
    /// It was added or removed, and a carriage return ends it.
    pub returns: bool,
}

pub struct Body {
    pub source: String,
    pub lines: usize,
    /// How many of them show before somebody asks for all.
    pub shown: usize,
    /// How much there was before the first one.
    pub before: u64,
    /// The number of the first one. A line keeps its number when others above it go.
    pub first: usize,
    pub rows: Vec<Arc<Content>>,
    pub preview: Option<Vec<Arc<Content>>>,
    pub columns: usize,
    /// Some line has one. An agent can show a change without saying where it is.
    pub numbers: bool,
    /// Its program still runs, and there is no file that can be read.
    pub gone: bool,
}

impl Body {
    pub fn new(kind: Format, source: String) -> Self {
        Self::read(kind, source, Language::Plain)
    }

    pub fn read(kind: Format, source: String, language: Language) -> Self {
        let lines = source.lines().count();
        let mut width = 0;
        let mut numbers = false;
        let mut preview = None;
        let rows = if kind == Format::Markdown {
            let markdown = |s: &str| {
                Document::parse(s, Checkpoint::default())
                    .rows
                    .into_iter()
                    .map(|row| Arc::new(Content::Markdown(row)))
                    .collect()
            };
            if lines > PREVIEW {
                let to = source
                    .match_indices('\n')
                    .nth(PREVIEW - 1)
                    .map_or(source.len(), |(i, _)| i);
                preview = Some(markdown(&source[..to]));
            }
            markdown(&source)
        } else {
            text_rows(kind, &source, language)
                .into_iter()
                .map(|line| {
                    let text = &line.text[usize::from(line.sign.is_some())..];
                    if let Some((_, cols)) = columns(text).last() {
                        width = width.max(cols + usize::from(line.returns));
                    }
                    numbers |= line.old.is_some() || line.new.is_some();
                    Arc::new(Content::Text(line))
                })
                .collect()
        };
        Self {
            source,
            lines,
            shown: PREVIEW,
            before: 0,
            first: 0,
            rows,
            preview,
            columns: width,
            numbers,
            gone: false,
        }
    }

    /// The end of what a program printed into a file.
    pub fn tail(source: String, before: u64) -> Self {
        Self {
            shown: LATEST,
            before,
            ..Self::new(Format::Output, source)
        }
    }

    /// Counts its lines from where `old` did.
    pub fn go_on_from(&mut self, old: &Self) {
        self.first = old.first;
        if self.before != old.before {
            let start = &self.source[..self.source.floor_char_boundary(1024)];
            let gone = old.source.find(start).unwrap_or(old.source.len());
            self.first += old.source[..gone].matches('\n').count();
        }
    }

    pub fn visible(&self, kind: Format, all: bool) -> (usize, &[Arc<Content>]) {
        if all || self.lines <= self.shown {
            return (0, &self.rows);
        }
        if let Some(rows) = &self.preview {
            return (0, rows);
        }
        if kind == Format::Output {
            let at = self.rows.len().saturating_sub(self.shown);
            return (at, &self.rows[at..]);
        }
        let end = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| !matches!(r.as_ref(),Content::Text(line) if line.continued))
            .nth(PREVIEW)
            .map_or(self.rows.len(), |(i, _)| i);
        (0, &self.rows[..end])
    }
}

/// Whether it is the end of a file, as far as there is something of it.
pub fn is_tail(part: &Part) -> bool {
    let is_from_file = part.file.is_some() || part.before > 0;
    part.format == Format::Output && is_from_file && !is_cut(part)
}

fn is_cut(part: &Part) -> bool {
    part.total > part.before.saturating_add(part.bytes)
}

/// What stands above the text when it is not the start.
pub fn above(part: &Part, before: u64) -> Option<String> {
    let text = format!("Cut here: {} came before this.", format::bytes(before));
    (before > 0).then(|| with_file(text, part))
}

/// What stands below the text when it is not the end.
pub fn below(part: &Part) -> Option<String> {
    is_cut(part).then(|| {
        let (kept, all) = (format::bytes(part.bytes), format::bytes(part.total));
        with_file(format!("Cut here: {kept} of {all} are kept."), part)
    })
}

fn with_file(mut text: String, part: &Part) -> String {
    if let Some(file) = &part.file {
        text.push_str(&format!(" The whole text is in {file}."));
    }
    text
}

fn text_rows(kind: Format, source: &str, mut language: Language) -> Vec<Line> {
    let mut reader = Reader::new(match kind {
        Format::Command => Language::Shell,
        Format::Source { .. } => language,
        _ => Language::Plain,
    });
    let mut removed = Reader::default();
    let mut rows = Vec::new();
    let mut hunk = false;
    let mut old = None;
    let mut new = match kind {
        Format::Source { from } => Some(u64::from(from)),
        _ => None,
    };
    for whole in source.split_inclusive('\n') {
        let line = whole.lines().next().unwrap_or_default();
        let mut sign = None;
        let mut kind = kind;
        if kind == Format::Diff {
            if let Some(rest) =
                (line.strip_prefix("@@")).filter(|rest| rest.is_empty() || rest.starts_with(' '))
            {
                hunk = true;
                reader = Reader::new(language);
                removed = Reader::new(language);
                let mut words = rest.split_whitespace();
                let number = |s: &str| s.split(',').next()?.parse::<u64>().ok();
                old = words.next().and_then(|s| number(s.strip_prefix('-')?));
                new = words.next().and_then(|s| number(s.strip_prefix('+')?));
            } else if hunk {
                sign = line.chars().next().filter(|c| matches!(c, '+' | '-' | ' '));
            } else {
                // What stands before the first hunk is about the file and not in it.
                let name = line.strip_suffix(" (new)").unwrap_or(line);
                let named = Language::file(name);
                if named != Language::Plain {
                    language = named;
                }
                kind = Format::Plain;
            }
        }
        let mut tokens = match sign {
            Some('-') => removed.line(&line[1..]),
            Some(' ') => {
                removed.line(&line[1..]);
                reader.line(&line[1..])
            }
            Some('+') => reader.line(&line[1..]),
            None if matches!(kind, Format::Command | Format::Source { .. }) => reader.line(line),
            _ => Box::default(),
        };
        if sign.is_some() {
            for span in &mut tokens {
                span.after_sign();
            }
        }
        let mut emit = |(range, continued): (Range<usize>, bool)| {
            let tokens = if range.len() == line.len() {
                std::mem::take(&mut tokens)
            } else {
                tokens
                    .iter()
                    .filter_map(|span| span.within(&range))
                    .collect()
            };
            rows.push(Line {
                kind,
                text: line[range].into(),
                tokens,
                sign,
                change: None,
                continued,
                returns: matches!(sign, Some('+' | '-')) && whole.ends_with("\r\n"),
                old: if matches!(sign, Some('-' | ' ')) {
                    take(&mut old)
                } else {
                    None
                },
                new: if matches!(sign, Some('+' | ' ')) || matches!(kind, Format::Source { .. }) {
                    take(&mut new)
                } else {
                    None
                },
            });
        };
        if kind == Format::Command {
            chunks(line, 1).for_each(emit);
        } else {
            emit((0..line.len(), false));
        }
    }
    if kind == Format::Diff {
        mark_changes(&mut rows);
    }
    rows
}

fn take(n: &mut Option<u64>) -> Option<u64> {
    let current = *n;
    *n = current.and_then(|i| i.checked_add(1));
    current
}

fn mark_changes(mut lines: &mut [Line]) {
    while let Some(at) = lines.iter().position(|l| l.sign == Some('-')) {
        let rest = &mut lines[at..];
        let count = rest.iter().take_while(|l| l.sign == Some('-')).count();
        let (before, rest) = rest.split_at_mut(count);
        let count = rest.iter().take_while(|l| l.sign == Some('+')).count();
        let (after, rest) = rest.split_at_mut(count);
        for (a, b) in before.iter_mut().zip(after) {
            let (left, right) = (&a.text[1..], &b.text[1..]);
            let prefix: usize = left
                .chars()
                .zip(right.chars())
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x.len_utf8())
                .sum();
            let suffix: usize = left[prefix..]
                .chars()
                .rev()
                .zip(right[prefix..].chars().rev())
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x.len_utf8())
                .sum();
            for line in [a, b] {
                let changed = 1 + prefix..line.text.len() - suffix;
                line.change = (!changed.is_empty()).then_some(changed);
            }
        }
        lines = rest;
    }
}

#[cfg(test)]
mod tests;
