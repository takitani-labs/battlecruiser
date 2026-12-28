mod folds;

use super::body::{self, Body};
use super::document::{Document, Segment, chunks};
use super::failure::{SignIn, explain};
use super::links;
use super::markdown::{Rich, Style};
use crate::format::{count, counted, tokens, took};
use bc_proto::*;
use gpui::SharedString;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

pub type PartId = (ItemId, u32);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Key {
    Message(ItemId, usize),
    Pending(RequestId, usize),
    Answer(ItemId, usize),
    Thinking(ItemId),
    Call(ItemId),
    Group(ItemId),
    Work(TurnId),
    Agent(TurnId),
    Footer(TurnId),
    Failure(TurnId, usize),
    Notice(ItemId, usize),
    Body(PartId, usize),
    More(PartId, bool),
    Hint(PartId),
    Pictures(PartId),
}

impl Key {
    pub fn item(self) -> Option<ItemId> {
        match self {
            Self::Message(id, _)
            | Self::Answer(id, _)
            | Self::Notice(id, _)
            | Self::Thinking(id)
            | Self::Call(id)
            | Self::Body((id, _), _)
            | Self::More((id, _), _)
            | Self::Pictures((id, _))
            | Self::Hint((id, _)) => Some(id),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Row {
    pub key: Key,
    pub kind: Kind,
}

#[derive(Debug, PartialEq)]
pub enum Kind {
    Message {
        pictures: Box<[Picture]>,
        text: Rich,
        pending: Option<PendingState>,
        last: bool,
        lines: usize,
        continued: bool,
    },
    Markdown {
        segment: Arc<Segment>,
        thinking: bool,
        last: bool,
    },
    Fold {
        label: SharedString,
        detail: SharedString,
        failed: usize,
    },
    Call {
        tool: Box<Tool>,
        /// When it is a subagent.
        inside: Option<Box<Subagent>>,
        looks: Box<[Look]>,
        status: Status,
        at: Millis,
        ended: Option<Millis>,
    },
    Part {
        content: Arc<body::Content>,
        first: bool,
        last: bool,
        columns: usize,
        numbers: bool,
    },
    More(usize),
    /// Of the result of a call. The first of them is this one of all that the result has.
    Pictures(Box<[Picture]>, usize),
    Hint(SharedString),
    Footer {
        at: Millis,
        account: Option<AccountId>,
        answer: Option<ItemId>,
    },
    Divider {
        text: SharedString,
        switched: bool,
        at: Millis,
    },
    Said {
        text: SharedString,
        warning: bool,
        continued: bool,
    },
    Failure {
        text: SharedString,
        title: usize,
        mono: usize,
        limit: bool,
        refresh: Option<Millis>,
        last: bool,
        choose: bool,
        command: Option<SharedString>,
        /// A button signs in to this account, and whether the browser has the page already.
        sign_in: Option<(AccountId, bool)>,
        continued: bool,
    },
}

impl Row {
    /// The call that it shows or that it is about.
    pub fn call(&self) -> Option<ItemId> {
        match self.key {
            Key::Call(id) | Key::Body((id, _), _) | Key::More((id, _), _) | Key::Hint((id, _)) => {
                Some(id)
            }
            _ => None,
        }
    }

    pub fn before(&self, id: i64) -> bool {
        match self.key {
            Key::Group(i) => i.0 < id,
            Key::Work(t) | Key::Agent(t) | Key::Footer(t) | Key::Failure(t, _) => t.0 < id,
            key => key.item().is_some_and(|i| i.0 < id),
        }
    }

    pub fn segment(&self) -> Option<&Segment> {
        match &self.kind {
            Kind::Markdown { segment, .. } => Some(segment),
            Kind::Part { content, .. } => match content.as_ref() {
                body::Content::Markdown(segment) => Some(segment),
                _ => None,
            },
            _ => None,
        }
    }

    /// Its text, when parts of that look different or lead somewhere.
    pub fn rich(&self) -> Option<&Rich> {
        match &self.kind {
            Kind::Message { text, .. } => Some(text),
            _ => self.segment().map(|segment| &segment.text),
        }
    }

    pub fn text(&self) -> &str {
        match &self.kind {
            Kind::Message { text, .. } => &text.text,
            Kind::Failure { text, .. }
            | Kind::Said { text, .. }
            | Kind::Divider { text, .. }
            | Kind::Hint(text) => text,
            Kind::Markdown { segment, .. } => &segment.text.text,
            Kind::Part { content, .. } => match content.as_ref() {
                body::Content::Markdown(segment) => &segment.text.text,
                body::Content::Text(line) => &line.text,
            },
            _ => "",
        }
    }

    pub fn continued(&self) -> bool {
        match &self.kind {
            Kind::Message { continued, .. }
            | Kind::Said { continued, .. }
            | Kind::Failure { continued, .. } => *continued,
            Kind::Part { content, .. } if matches!(content.as_ref(),body::Content::Text(line) if line.continued) => {
                true
            }
            _ => self.segment().is_some_and(|s| s.continuation),
        }
    }

    pub fn actionable(&self) -> bool {
        match &self.kind {
            Kind::Failure { choose, .. } => *choose,
            Kind::Footer { answer, .. } => answer.is_some(),
            Kind::Hint(_) | Kind::Said { .. } | Kind::Divider { .. } => false,
            _ => true,
        }
    }
}

#[derive(Default)]
pub struct Model {
    pub open: HashSet<Key>,
    /// It is one call and nothing else, whose line stands above all of this.
    pub alone: bool,
    pub documents: HashMap<ItemId, Document>,
    pub bodies: HashMap<PartId, (Part, Option<Result<Body, String>>)>,
    /// What each account is called, and its agent.
    pub names: HashMap<AccountId, (String, String)>,
    pub sign_ins: HashMap<AccountId, SignIn>,
    /// The accounts that had a conversation here last.
    pub sessions: Vec<AccountId>,
    pub multiple: bool,
}

impl Model {
    pub fn name(&self, id: AccountId) -> &str {
        self.names
            .get(&id)
            .map_or("Unknown account", |(name, _)| name)
    }

    pub fn agent(&self, id: AccountId) -> &str {
        self.names.get(&id).map_or("The agent", |(_, agent)| agent)
    }

    /// The agent of a turn and the name of its account. A turn from before the thread names none.
    fn who(&self, account: Option<AccountId>) -> [&str; 2] {
        account.map_or(["The agent"; 2], |id| [self.agent(id), self.name(id)])
    }

    pub fn accounts(&mut self, page: &Page) {
        let mut accounts = page.turns.iter().filter_map(|turn| turn.account);
        let first = accounts.next();
        self.multiple = accounts.any(|account| Some(account) != first)
            || page
                .items
                .iter()
                .any(|i| matches!(i.content, Content::Notice(Notice::Switched { .. })));
    }

    pub fn page(
        &self,
        page: &Page,
        turns: Range<usize>,
        items: Range<usize>,
        now: Millis,
    ) -> Vec<Row> {
        let mut rows = vec![];
        let mut items = &page.items[items];
        for n in turns {
            let turn = &page.turns[n];
            let before = items.partition_point(|i| i.id.0 < turn.id.0);
            for item in &items[..before] {
                self.item(item, &mut rows);
            }
            items = &items[before..];
            let end = items.iter().take_while(|i| i.turn == Some(turn.id)).count();
            self.turn(page, n, &items[..end], now, &mut rows);
            items = &items[end..];
        }
        for item in items {
            self.item(item, &mut rows);
        }
        rows
    }

    /// `whole`: however long they are.
    pub fn pending(&self, transcript: &Transcript, whole: bool, rows: &mut Vec<Row>) {
        for p in &transcript.live.pending {
            let key = |i| Key::Pending(p.request, i);
            let whole = whole || self.open.contains(&key(0));
            self.message(key, &p.prompt, Some(p.state), whole, rows);
        }
    }

    /// All that it shows when nothing around it is folded. A call that is closed has only its line.
    pub fn unfolded(&self, item: &Item) -> Vec<Row> {
        let mut rows = vec![];
        let id = item.id;
        match &item.content {
            Content::User(prompt) => {
                self.message(|i| Key::Message(id, i), prompt, None, true, &mut rows);
            }
            Content::Text(_) | Content::Thinking(_) => {
                let thinking = matches!(item.content, Content::Thinking(_));
                let document = self.documents.get(&id);
                let segments = document.map_or(&[][..], |document| &document.rows);
                rows.extend(markdown_rows(id, thinking, 0, segments));
            }
            Content::Tool(_) | Content::Notice(_) => self.item(item, &mut rows),
        }
        rows
    }

    fn item(&self, item: &Item, rows: &mut Vec<Row>) {
        let id = item.id;
        match &item.content {
            Content::User(prompt) => {
                let key = |i| Key::Message(id, i);
                self.message(key, prompt, None, self.open.contains(&key(0)), rows);
            }
            Content::Text(_) | Content::Thinking(_) => {
                let thinking = matches!(item.content, Content::Thinking(_));
                if let Content::Thinking(text) = &item.content {
                    if text.trim().is_empty() {
                        return;
                    }
                    let key = Key::Thinking(id);
                    let detail = thinking_detail(text);
                    rows.push(Row {
                        key,
                        kind: Kind::Fold {
                            label: "Thinking".into(),
                            detail,
                            failed: 0,
                        },
                    });
                    if !self.open.contains(&key) {
                        return;
                    }
                }
                if let Some(doc) = self.documents.get(&id) {
                    rows.extend(markdown_rows(id, thinking, 0, &doc.rows));
                }
            }
            Content::Tool(tool) => {
                let key = Key::Call(id);
                if !self.alone {
                    rows.push(Row {
                        key,
                        kind: Kind::Call {
                            tool: Box::new(tool.clone()),
                            inside: None,
                            looks: looks(item).cloned().collect(),
                            status: item.status,
                            at: item.at,
                            ended: item.ended,
                        },
                    });
                }
                if self.open.contains(&key) {
                    self.parts(item, rows);
                }
            }
            Content::Notice(notice) => {
                let text = match notice {
                    Notice::Said { warning, text } => {
                        for (i, (r, continued)) in chunks(text, 12).enumerate() {
                            rows.push(Row {
                                key: Key::Notice(id, i),
                                kind: Kind::Said {
                                    text: text[r].into(),
                                    warning: *warning,
                                    continued,
                                },
                            });
                        }
                        return;
                    }
                    Notice::Compacted { before, after } => {
                        let mut text = "Conversation compacted".to_string();
                        match (before, after) {
                            (Some(a), Some(b)) => {
                                text.push_str(&format!(", {} to {} tokens", tokens(*a), tokens(*b)))
                            }
                            (Some(a), None) => {
                                text.push_str(&format!(", from {} tokens", tokens(*a)))
                            }
                            (None, Some(b)) => {
                                text.push_str(&format!(", to {} tokens", tokens(*b)))
                            }
                            _ => {}
                        }
                        text
                    }
                    Notice::Switched { from, to } => {
                        format!("Switched from {} to {}", self.name(*from), self.name(*to))
                    }
                };
                rows.push(Row {
                    key: Key::Notice(id, 0),
                    kind: Kind::Divider {
                        text: text.into(),
                        switched: matches!(notice, Notice::Switched { .. }),
                        at: item.at,
                    },
                });
            }
        }
    }

    fn message(
        &self,
        key: impl Fn(usize) -> Key,
        prompt: &Prompt,
        pending: Option<PendingState>,
        whole: bool,
        rows: &mut Vec<Row>,
    ) {
        let text = prompt.text.as_str();
        let mut pictures = prompt.pictures.clone().into_boxed_slice();
        let lines = text.lines().count();
        let visible = if lines > 8 && !whole {
            text.match_indices('\n')
                .nth(7)
                .map_or(text, |(i, _)| &text[..i])
        } else {
            text.strip_suffix('\n').unwrap_or(text)
        };
        let written = written(visible, prompt.pictures.len());
        for (i, (r, continued)) in chunks(visible, 8).enumerate() {
            let last = r.end == visible.len();
            rows.push(Row {
                key: key(i),
                kind: Kind::Message {
                    pictures: std::mem::take(&mut pictures),
                    text: written.slice(r),
                    pending,
                    last,
                    lines,
                    continued,
                },
            });
        }
    }

    fn parts(&self, item: &Item, rows: &mut Vec<Row>) {
        let mut rest = item.parts.as_slice();
        let mut before = 0;
        while let Some((part, tail)) = rest.split_first() {
            let index = (item.parts.len() - rest.len()) as u32;
            let id = (item.id, index);
            rest = tail;
            let Some(look) = &part.picture else {
                self.part(item, index, rows);
                continue;
            };
            let first = before;
            before += 1;
            let mut pictures = match &look.kept {
                Ok(picture) => vec![*picture],
                Err(why) => {
                    rows.push(Row {
                        key: Key::Hint(id),
                        kind: Kind::Hint(why.clone().into()),
                    });
                    continue;
                }
            };
            // Those that follow each other stand side by side.
            while let Some((next, tail)) = rest.split_first()
                && let Some(Look {
                    kept: Ok(picture), ..
                }) = &next.picture
            {
                pictures.push(*picture);
                before += 1;
                rest = tail;
            }
            rows.push(Row {
                key: Key::Pictures(id),
                kind: Kind::Pictures(pictures.into(), first),
            });
        }
    }

    /// What shows of one part of a call that is open.
    pub fn part(&self, item: &Item, index: u32, rows: &mut Vec<Row>) {
        let Some(part) = item.parts.get(index as usize) else {
            return;
        };
        let id = (item.id, index);
        let hint = |text: String| Row {
            key: Key::Hint(id),
            kind: Kind::Hint(text.into()),
        };
        let mut below = body::below(part);
        if let Some((_, Some(result))) = self.bodies.get(&id) {
            match result {
                Ok(body) => {
                    rows.extend(body::above(part, body.before).map(hint));
                    if part.format == Format::Output && body.lines == 0 {
                        below = Some(match item.status {
                            Status::Running if body.gone => {
                                "There is no output to read now.".into()
                            }
                            Status::Running => "It has printed nothing so far.".into(),
                            _ => "It printed nothing.".into(),
                        });
                    }
                    let long = body.lines > body.shown && !self.alone;
                    let all = self.alone || self.open.contains(&Key::More(id, false));
                    let tail = part.format == Format::Output;
                    if long && (all || tail) {
                        rows.push(Row {
                            key: Key::More(id, false),
                            kind: Kind::More(body.lines),
                        });
                    }
                    let (start, lines) = body.visible(part.format, all);
                    for (i, content) in lines.iter().enumerate() {
                        rows.push(Row {
                            key: Key::Body(id, body.first + start + i),
                            kind: Kind::Part {
                                content: content.clone(),
                                first: i == 0,
                                last: i + 1 == lines.len(),
                                columns: body.columns,
                                numbers: body.numbers,
                            },
                        });
                    }
                    if long && (all || !tail) {
                        rows.push(Row {
                            key: Key::More(id, true),
                            kind: Kind::More(body.lines),
                        });
                    }
                }
                Err(error) => {
                    below = Some(match below {
                        Some(text) => format!("{error} {text}"),
                        None => error.clone(),
                    });
                }
            }
        }
        rows.extend(below.map(hint));
    }
}

/// What a person wrote is no Markdown.
fn written(text: &str, pictures: usize) -> Rich {
    let link = |(range, link)| {
        let style = Style {
            link: Some(link),
            literal: true,
            ..Style::default()
        };
        (range, style)
    };
    Rich {
        spans: links::all(text, pictures).into_iter().map(link).collect(),
        ..Rich::plain(text)
    }
}

/// The pictures that came with the result of a call.
pub fn looks(item: &Item) -> impl Iterator<Item = &Look> {
    item.parts.iter().filter_map(|part| part.picture.as_ref())
}

/// Stands before every other row.
pub fn missing(why: &str) -> Row {
    Row {
        key: Key::Notice(ItemId(0), 0),
        kind: Kind::Said {
            text: format!("What came before can't be shown. {why}").into(),
            warning: true,
            continued: false,
        },
    }
}

pub fn thinking_detail(text: &str) -> SharedString {
    text[..text.floor_char_boundary(512)]
        .lines()
        .next()
        .unwrap_or_default()
        .trim_matches('*')
        .into()
}

pub fn markdown_rows(
    id: ItemId,
    thinking: bool,
    start: usize,
    segments: &[Arc<Segment>],
) -> impl Iterator<Item = Row> {
    segments.iter().enumerate().map(move |(i, segment)| Row {
        key: Key::Answer(id, start + i),
        kind: Kind::Markdown {
            segment: segment.clone(),
            thinking,
            last: i + 1 == segments.len(),
        },
    })
}

#[cfg(test)]
mod tests;
