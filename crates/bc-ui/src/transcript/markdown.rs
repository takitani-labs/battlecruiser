use super::links::{self, Link};
use crate::code::Language;
use gpui::SharedString;
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<Link>,
    /// The destination itself, even if a row shows only part of it.
    pub literal: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rich {
    pub text: SharedString,
    pub spans: Vec<(Range<usize>, Style)>,
}

impl Rich {
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn slice(&self, range: Range<usize>) -> Self {
        let mut out = Self::plain(self.text.get(range.clone()).unwrap_or_default());
        let first = self.spans.partition_point(|(r, _)| r.end <= range.start);
        for (r, style) in self
            .spans
            .iter()
            .skip(first)
            .take_while(|(r, _)| r.start < range.end)
        {
            out.spans.push((
                r.start.saturating_sub(range.start)..r.end.min(range.end) - range.start,
                style.clone(),
            ));
        }
        out
    }
}

#[derive(Debug, PartialEq)]
pub enum Block {
    Paragraph(Rich),
    Heading(u8, Rich),
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Block>),
    Item(Option<bool>, Vec<Block>),
    Code(SharedString, Language),
    Table(Vec<Alignment>, Vec<Vec<Rich>>),
    Rule,
}

#[derive(Default)]
struct Inline {
    text: String,
    spans: Vec<(Range<usize>, Style)>,
    style: Style,
    parents: Vec<Style>,
}

impl Inline {
    fn push(&mut self, text: &str, code: bool) {
        let start = self.text.len();
        self.text.push_str(text);
        if !text.is_empty() && (code || self.style != Style::default()) {
            let mut style = self.style.clone();
            style.code |= code;
            self.spans.push((start..self.text.len(), style));
        }
    }

    fn take(&mut self) -> Rich {
        let mut rich = Rich {
            text: std::mem::take(&mut self.text).into(),
            spans: std::mem::take(&mut self.spans),
        };
        link_addresses(&mut rich);
        rich
    }
}

fn link_addresses(rich: &mut Rich) {
    let text = rich.text.as_str();
    let mut links = Vec::new();
    let mut paths = Vec::new();
    let mut scan = |part: Range<usize>, code| {
        links::web(text, part.clone(), &mut links);
        links::paths(text, part, code, &mut paths);
    };
    let mut from = 0;
    for (range, style) in &rich.spans {
        if style.code || style.link.is_some() {
            scan(from..range.start, false);
            if style.link.is_none() {
                scan(range.clone(), true);
            }
            from = range.end;
        }
    }
    scan(from..text.len(), false);
    links::add_files(text, &mut links, paths);
    if links.is_empty() {
        return;
    }
    let mut at = 0;
    let mut links = links.into_iter().peekable();
    let mut spans = std::mem::take(&mut rich.spans).into_iter().peekable();
    while at < text.len() {
        let mut end = text.len();
        let mut style = Style::default();
        if let Some((r, s)) = spans.peek() {
            if r.start <= at {
                style = s.clone();
                end = r.end;
            } else {
                end = r.start;
            }
        }
        if let Some((r, link)) = links.peek() {
            if r.start <= at {
                if style.link.is_none() {
                    style.link = Some(link.clone());
                    style.literal = true;
                }
                end = end.min(r.end);
            } else {
                end = end.min(r.start);
            }
        }
        if style != Style::default() {
            rich.spans.push((at..end, style));
        }
        if links.peek().is_some_and(|(r, _)| r.end == end) {
            links.next();
        }
        if spans.peek().is_some_and(|(r, _)| r.end == end) {
            spans.next();
        }
        at = end;
    }
}

#[derive(Default)]
struct Blocks {
    roots: Vec<(usize, Block)>,
    stack: Vec<Block>,
    offset: usize,
    inline: Inline,
    language: Language,
}

impl Blocks {
    fn add(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(Block::Quote(children) | Block::Item(_, children) | Block::List(_, children)) => {
                children.push(block)
            }
            _ => self.roots.push((self.offset, block)),
        }
    }

    fn flush(&mut self) {
        if !self.inline.text.is_empty() {
            let text = self.inline.take();
            self.add(Block::Paragraph(text));
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        let inline = &mut self.inline;
        match tag {
            Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Link { .. }
            | Tag::Image { .. } => {
                inline.parents.push(inline.style.clone());
                match tag {
                    Tag::Emphasis => inline.style.italic = true,
                    Tag::Strong => inline.style.bold = true,
                    Tag::Strikethrough => inline.style.strike = true,
                    Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                        inline.style.link = Link::to(&dest_url)
                    }
                    _ => {}
                }
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(Block::Table(_, rows)) = self.stack.last_mut() {
                    rows.push(vec![]);
                }
            }
            _ => {
                self.flush();
                match tag {
                    Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(tag)) => {
                        self.language = Language::of(&tag)
                    }
                    Tag::List(n) => self.stack.push(Block::List(n, vec![])),
                    Tag::Item => self.stack.push(Block::Item(None, vec![])),
                    Tag::BlockQuote(_) => self.stack.push(Block::Quote(vec![])),
                    Tag::Table(alignments) => self.stack.push(Block::Table(alignments, vec![])),
                    _ => {}
                }
            }
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image => self.inline.style = self.inline.parents.pop().unwrap_or_default(),
            TagEnd::TableCell => {
                let cell = self.inline.take();
                if let Some(Block::Table(_, rows)) = self.stack.last_mut()
                    && let Some(row) = rows.last_mut()
                {
                    row.push(cell);
                }
            }
            TagEnd::Heading(level) => {
                let text = self.inline.take();
                self.add(Block::Heading(level as u8, text));
            }
            TagEnd::CodeBlock | TagEnd::MetadataBlock(_) => {
                let code = std::mem::take(&mut self.inline.text);
                let language = std::mem::take(&mut self.language);
                self.add(Block::Code(code.into(), language));
            }
            TagEnd::BlockQuote(_) | TagEnd::Item | TagEnd::List(_) | TagEnd::Table => {
                self.flush();
                if let Some(block) = self.stack.pop() {
                    self.add(block);
                }
            }
            _ => self.flush(),
        }
    }
}

/// What an agent says. When it breaks a line it means it: numbers one per line, `key: value` pairs, a poem.
pub fn parse(source: &str) -> Vec<(usize, Block)> {
    blocks(source, "\n", Options::empty())
}

/// A file. Its lines often end only because there was no more room, and it can begin with settings.
pub fn parse_file(source: &str) -> Vec<(usize, Block)> {
    blocks(source, " ", Options::ENABLE_YAML_STYLE_METADATA_BLOCKS)
}

fn blocks(source: &str, line_end: &str, more: Options) -> Vec<(usize, Block)> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | more;
    let mut blocks = Blocks::default();
    let mut depth = 0usize;
    for (event, span) in Parser::new_ext(source, options).into_offset_iter() {
        if depth == 0 {
            blocks.offset = source
                .get(..span.start)
                .and_then(|s| s.rfind(['\r', '\n']))
                .map_or(0, |i| i + 1);
        }
        match event {
            Event::Start(tag) => {
                depth += 1;
                // Keep the whole subtree as literal text past the nesting limit, including its markers.
                if depth > 32 {
                    if depth == 33 {
                        blocks.inline.push(source.get(span).unwrap_or(""), false);
                    }
                } else {
                    blocks.start(tag);
                }
            }
            Event::End(tag) => {
                if depth <= 32 {
                    blocks.end(tag);
                }
                depth = depth.saturating_sub(1);
            }
            _ if depth > 32 => {}
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                blocks.inline.push(&text, false)
            }
            Event::Code(code) => blocks.inline.push(&code, true),
            Event::HardBreak => blocks.inline.push("\n", false),
            Event::SoftBreak => blocks.inline.push(line_end, false),
            Event::TaskListMarker(checked) => {
                for block in blocks.stack.iter_mut().rev() {
                    if let Block::Item(task, _) = block {
                        *task = Some(checked);
                        break;
                    }
                }
            }
            Event::Rule => {
                blocks.flush();
                blocks.add(Block::Rule);
            }
            _ => {}
        }
    }
    blocks.flush();
    blocks.roots
}

#[cfg(test)]
mod tests;
