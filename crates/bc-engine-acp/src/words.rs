use crate::{list, nonempty};
use bc_engine::{Cx, Event, Key, NewPart};
use bc_proto::{Content, Format, Notice, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A row that ended is written again for each piece that still comes, so a longer text goes on in another at the next
/// line.
const LATE: usize = 4000;

/// What the agent writes. It comes in pieces, and nothing says which is the last.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Words {
    open: Option<Open>,
    plan: Option<(Key, String)>,
}

#[derive(Serialize, Deserialize)]
struct Open {
    kind: Kind,
    message: String,
    key: Option<Key>,
    text: String,
    /// How it ended with its turn.
    ended: Option<Status>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum Kind {
    Text,
    Thinking,
}

impl Kind {
    fn content(self, text: String) -> Content {
        match self {
            Self::Text => Content::Text(text),
            Self::Thinking => Content::Thinking(text),
        }
    }
}

impl Words {
    pub fn chunk(&mut self, kind: Kind, message: &str, text: &str, last: &mut u64, cx: &mut Cx) {
        if text.is_empty() {
            return;
        }
        let more = |open: &Open| {
            open.kind == kind
                && open.message == message
                && !(open.ended.is_some() && message.is_empty())
        };
        if !self.open.as_ref().is_some_and(more) {
            self.close(Status::Done, cx);
        }
        let open = self.open.get_or_insert_with(|| Open {
            kind,
            message: message.into(),
            key: None,
            text: String::new(),
            ended: None,
        });
        let late = open.ended.is_some() && open.text.len() > LATE;
        let cut = late.then(|| next_line(&open.text, text)).flatten();
        let (text, rest) = text.split_at(cut.unwrap_or(text.len()));
        open.text.push_str(text);
        if let Some(key) = open.key.filter(|_| open.ended.is_none()) {
            cx.events.push(Event::Append {
                key,
                text: text.into(),
            });
            return;
        }
        if open.key.is_none() {
            if open.text.trim().is_empty() {
                return;
            }
            open.text = open.text.trim_start_matches(['\r', '\n']).into();
        }
        let key = *open.key.get_or_insert_with(|| Key::after(last));
        cx.events.push(Event::Item {
            key,
            parent: None,
            status: open.ended.unwrap_or(Status::Running),
            content: kind.content(open.text.clone()),
            parts: None,
        });
        if cut.is_some() {
            open.key = None;
            open.text.clear();
            self.chunk(kind, message, rest, last, cx);
        }
    }

    /// Whether the agent has begun to write and did nothing else since.
    pub fn writes(&self) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.kind == Kind::Text && open.key.is_some())
    }

    /// Whether this is more of what it wrote at the end of the last turn.
    pub fn late(&self, kind: Kind, message: &str) -> bool {
        let late =
            |open: &Open| open.ended.is_some() && open.kind == kind && open.message == message;
        !message.is_empty() && self.open.as_ref().is_some_and(late)
    }

    pub fn close(&mut self, status: Status, cx: &mut Cx) {
        self.end(status, cx);
        self.open = None;
    }

    fn end(&mut self, status: Status, cx: &mut Cx) {
        if let Some(open) = self.open.as_mut().filter(|open| open.ended.is_none()) {
            open.ended = Some(status);
            if let Some(key) = open.key {
                cx.events.push(Event::Item {
                    key,
                    parent: None,
                    status,
                    content: open.kind.content(open.text.clone()),
                    parts: None,
                });
            }
        }
    }

    pub fn end_turn(&mut self, status: Status, cx: &mut Cx) {
        self.end(status, cx);
        self.plan = None;
    }

    /// One row that changes in its place.
    pub fn plan(&mut self, entries: &Value, last: &mut u64, cx: &mut Cx) {
        let mut done = 0;
        let steps: Vec<_> = list(entries)
            .iter()
            .filter_map(|entry| {
                let text = nonempty(&entry["content"])?;
                let ticked = entry["status"] == "completed";
                done += usize::from(ticked);
                let words: Vec<_> = text.split_whitespace().collect();
                let tick = if ticked { 'x' } else { ' ' };
                Some(format!("- [{tick}] {}", words.join(" ")))
            })
            .collect();
        let text = steps.join("\n");
        if steps.is_empty() || self.plan.as_ref().is_some_and(|(_, old)| *old == text) {
            return;
        }
        let key = match self.plan.take() {
            Some((key, _)) => key,
            None => {
                self.close(Status::Done, cx);
                Key::after(last)
            }
        };
        self.plan = Some((key, text.clone()));
        cx.events.push(Event::Item {
            key,
            parent: None,
            status: Status::Done,
            content: Content::Tool(Tool {
                name: "plan".into(),
                kind: ToolKind::Other,
                label: "Plan".into(),
                detail: String::new(),
                note: format!("{done} of {}", steps.len()),
                changed: None,
                outside: None,
            }),
            parts: Some(vec![NewPart {
                format: Format::Markdown,
                text,
                total: None,
                file: None,
                picture: None,
            }]),
        });
    }
}

/// Where a line begins in `more`, which comes after `text`, outside of a code block.
fn next_line(text: &str, more: &str) -> Option<usize> {
    let whole = [text, more].concat();
    let mut code = None;
    let mut at = 0;
    for line in whole.split_inclusive('\n') {
        if at >= text.len() && code.is_none() {
            break;
        }
        at += line.len();
        let line = line.trim();
        let mark = line.chars().next().filter(|c| "`~".contains(*c));
        let marks = mark.map_or(0, |c| line.len() - line.trim_start_matches(c).len());
        code = match code {
            None if marks >= 3 => Some((mark, marks)),
            Some((c, n)) if c == mark && marks >= n && marks == line.len() => None,
            code => code,
        };
    }
    let begins = code.is_none() && whole.get(..at)?.ends_with('\n');
    begins.then(|| at.checked_sub(text.len())).flatten()
}

pub(crate) fn notice(warning: bool, text: String, last: &mut u64, cx: &mut Cx) {
    cx.events.push(Event::Item {
        key: Key::after(last),
        parent: None,
        status: Status::Done,
        content: Content::Notice(Notice::Said { warning, text }),
        parts: None,
    });
}
