use crate::{allocate, list, nonempty};
use bc_engine::{Cx, Event, Key, NewPart};
use bc_proto::{Content, Format, Notice, Status, Tool, ToolKind};
use serde_json::Value;

/// A notice is written again for each piece that comes, so a long one goes on in another.
const NOTICE: usize = 4000;

/// What the agent writes. It comes in pieces, and nothing says which is the last.
#[derive(Default)]
pub(crate) struct Words {
    open: Option<Open>,
    plan: Option<(Key, String)>,
}

struct Open {
    kind: Kind,
    message: String,
    key: Option<Key>,
    text: String,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Text,
    Thinking,
    /// Outside of a turn.
    Notice,
}

impl Kind {
    fn content(self, text: String) -> Content {
        match self {
            Self::Text => Content::Text(text),
            Self::Thinking => Content::Thinking(text),
            Self::Notice => Content::Notice(Notice::Said {
                warning: false,
                text,
            }),
        }
    }
}

impl Words {
    pub fn chunk(&mut self, kind: Kind, message: &str, text: &str, last: &mut u64, cx: &mut Cx) {
        if text.is_empty() {
            return;
        }
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.kind != kind || open.message != message)
        {
            self.close(Status::Done, cx);
        }
        let open = self.open.get_or_insert_with(|| Open {
            kind,
            message: message.into(),
            key: None,
            text: String::new(),
        });
        open.text.push_str(text);
        if let Some(key) = open.key.filter(|_| kind != Kind::Notice) {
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
        let key = *open.key.get_or_insert_with(|| allocate(last));
        cx.events.push(Event::Item {
            key,
            parent: None,
            status: if kind == Kind::Notice {
                Status::Done
            } else {
                Status::Running
            },
            content: kind.content(open.text.clone()),
            parts: None,
        });
        if kind == Kind::Notice && open.text.len() > NOTICE {
            self.open = None;
        }
    }

    pub fn close(&mut self, status: Status, cx: &mut Cx) {
        if let Some(open) = self.open.take()
            && let Some(key) = open.key.filter(|_| open.kind != Kind::Notice)
        {
            cx.events.push(Event::Item {
                key,
                parent: None,
                status,
                content: open.kind.content(open.text),
                parts: None,
            });
        }
    }

    pub fn end_turn(&mut self, status: Status, cx: &mut Cx) {
        self.close(status, cx);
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
                allocate(last)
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
            }),
            parts: Some(vec![NewPart {
                format: Format::Markdown,
                text,
                total: None,
                file: None,
            }]),
        });
    }
}

pub(crate) fn notice(warning: bool, text: String, last: &mut u64, cx: &mut Cx) {
    cx.events.push(Event::Item {
        key: allocate(last),
        parent: None,
        status: Status::Done,
        content: Content::Notice(Notice::Said { warning, text }),
        parts: None,
    });
}
