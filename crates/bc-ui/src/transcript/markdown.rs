use gpui::SharedString;
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<SharedString>,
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
    Code(SharedString),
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

fn address(text: &str) -> Option<SharedString> {
    let (scheme, rest) = text.split_once(':')?;
    (!rest.is_empty()
        && !text.contains(char::is_control)
        && ["http", "https", "mailto"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s)))
    .then(|| text.into())
}

fn link_addresses(rich: &mut Rich) {
    if !rich.text.contains("http") {
        return;
    }
    let text = rich.text.as_str();
    let mut links = Vec::new();
    let mut cursor = 0;
    let mut protected = rich
        .spans
        .iter()
        .filter(|(_, s)| s.code || s.link.is_some())
        .peekable();
    while let Some(pos) = text[cursor..].find("http") {
        let start = cursor + pos;
        while protected.peek().is_some_and(|(r, _)| r.end <= start) {
            protected.next();
        }
        if let Some((r, _)) = protected.peek()
            && r.contains(&start)
        {
            cursor = r.end;
            continue;
        }
        let end = protected.peek().map_or(text.len(), |(r, _)| r.start);
        let tail = &text[start..end];
        cursor = (start + 4).min(end);
        if !(tail.starts_with("https://") || tail.starts_with("http://")) {
            continue;
        }
        let mut url = tail
            .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
            .next()
            .unwrap_or("");
        cursor = start + url.len();
        let mut extra = url
            .matches(')')
            .count()
            .saturating_sub(url.matches('(').count());
        url = url.trim_end_matches(|ch| {
            if ch == ')' && extra > 0 {
                extra -= 1;
                true
            } else {
                matches!(ch, '.' | ',' | ';' | ':' | '!' | '?')
            }
        });
        if url.ends_with("://") {
            continue;
        }
        links.push((start..start + url.len(), SharedString::from(url)));
    }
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
        if let Some((r, url)) = links.peek() {
            if r.start <= at {
                if !style.code && style.link.is_none() {
                    style.link = Some(url.clone());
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
                        inline.style.link = address(&dest_url)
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
            TagEnd::CodeBlock => {
                let code = std::mem::take(&mut self.inline.text);
                self.add(Block::Code(code.into()));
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

pub fn parse(source: &str) -> Vec<(usize, Block)> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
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
            // An agent that breaks a line means it: numbers one per line, `key: value` pairs, a poem.
            Event::HardBreak | Event::SoftBreak => blocks.inline.push("\n", false),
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
