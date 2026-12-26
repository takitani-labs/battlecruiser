//! Which lines of a session file are the conversation that `claude --resume` goes on with.

use bc_engine::{frame, nonempty, string};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, PartialEq)]
pub(crate) struct Line {
    pub at: u64,
    pub bytes: usize,
    /// Hangs beside the chain, where only the results of calls belong to the conversation.
    pub beside: bool,
}

#[derive(Default)]
pub(crate) struct Chain {
    ids: HashMap<String, usize>,
    /// By id: the last row that has it, and whether another row follows it.
    known: Vec<Known>,
    rows: Vec<Row>,
    lines: usize,
    boundary: usize,
    pointer: Option<Pointer>,
    rewind: Option<Pointer>,
}

#[derive(Default)]
struct Known {
    row: Option<usize>,
    followed: bool,
}

struct Row {
    at: u64,
    bytes: usize,
    line: usize,
    kind: Kind,
    parent: Option<usize>,
    message: Option<usize>,
}

#[derive(PartialEq)]
enum Kind {
    Message,
    Assistant,
    /// With the last message that was kept as it is.
    Boundary(Option<usize>),
    /// Holds no message, but links those that do.
    Link,
}

#[derive(Clone, Copy)]
struct Pointer {
    line: usize,
    id: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Head {
    r#type: String,
    subtype: Option<String>,
    uuid: Option<String>,
    parent_uuid: Option<String>,
    logical_parent_uuid: Option<String>,
    is_sidechain: bool,
    message: Option<Message>,
    compact_metadata: Option<Compact>,
    leaf_uuid: Option<String>,
    explicit: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    id: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Compact {
    preserved_segment: Option<Segment>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Segment {
    tail_uuid: Option<String>,
}

impl Head {
    fn read(line: &[u8]) -> Option<Self> {
        serde_json::from_slice(line)
            .ok()
            .or_else(|| Some(Self::from_any(&frame(line)?)))
    }

    /// Of a line in which a field is not what it always was.
    fn from_any(value: &Value) -> Self {
        let text = |value: &Value| nonempty(value).map(str::to_owned);
        Self {
            r#type: string(value, "type").into(),
            subtype: text(&value["subtype"]),
            uuid: text(&value["uuid"]),
            parent_uuid: text(&value["parentUuid"]),
            logical_parent_uuid: text(&value["logicalParentUuid"]),
            is_sidechain: value["isSidechain"] == true,
            message: Some(Message {
                id: text(&value["message"]["id"]),
            }),
            compact_metadata: Some(Compact {
                preserved_segment: Some(Segment {
                    tail_uuid: text(&value["compactMetadata"]["preservedSegment"]["tailUuid"]),
                }),
            }),
            leaf_uuid: text(&value["leafUuid"]),
            explicit: value["explicit"] == true,
        }
    }
}

impl Chain {
    pub fn line(&mut self, at: u64, line: &[u8]) {
        let Some(head) = Head::read(line) else {
            return;
        };
        self.lines += 1;
        if head.r#type == "last-prompt" {
            let pointer = Some(Pointer {
                line: self.lines,
                id: head.leaf_uuid.map(|id| self.id(id)),
            });
            if head.explicit {
                self.rewind = pointer;
            } else {
                self.pointer = pointer;
            }
            return;
        }
        let Some(id) = head.uuid.map(|id| self.id(id)) else {
            return;
        };
        let boundary = head.subtype.is_some_and(|s| s == "compact_boundary");
        let kind = match head.r#type.as_str() {
            _ if head.is_sidechain => Kind::Link,
            "system" if boundary => {
                self.boundary = self.lines;
                let segment = head.compact_metadata.and_then(|c| c.preserved_segment);
                Kind::Boundary(segment.and_then(|s| s.tail_uuid).map(|id| self.id(id)))
            }
            "assistant" => Kind::Assistant,
            "user" | "system" | "attachment" => Kind::Message,
            _ => Kind::Link,
        };
        let parent = if let Kind::Boundary(_) = kind {
            head.logical_parent_uuid.map(|id| self.id(id))
        } else {
            let parent = head.parent_uuid.map(|id| self.id(id));
            if let Some(known) = parent.and_then(|id| self.known.get_mut(id)) {
                known.followed = true;
            }
            parent
        };
        let message = head.message.and_then(|m| m.id).map(|id| self.id(id));
        let known = self.known.get_mut(id);
        let old = known.and_then(|known| known.row.replace(self.rows.len()));
        if let Some(old) = old.and_then(|row| self.rows.get_mut(row)) {
            old.kind = Kind::Link;
        }
        self.rows.push(Row {
            at,
            bytes: line.len(),
            line: self.lines,
            kind,
            parent,
            message,
        });
    }

    fn id(&mut self, id: String) -> usize {
        let next = self.known.len();
        let id = *self.ids.entry(id).or_insert(next);
        if id == next {
            self.known.push(Known::default());
        }
        id
    }

    fn row(&self, id: usize) -> Option<usize> {
        self.known.get(id)?.row
    }

    /// The last row before this one that holds something.
    fn last(&self, before: usize) -> Option<usize> {
        let rows = self.rows.get(..before)?;
        rows.iter().rposition(|row| row.kind != Kind::Link)
    }

    fn tip(&self, pointer: Option<Pointer>) -> Option<usize> {
        let pointer = pointer.filter(|p| p.line > self.boundary)?;
        let known = self.known.get(pointer.id?)?;
        known.row.filter(|_| !known.followed)
    }

    /// The last message of the conversation.
    fn end(&self) -> Option<usize> {
        let last = self.last(self.rows.len())?;
        let newer = |a: Option<Pointer>, b: Option<Pointer>| a.map(|p| p.line) > b.map(|p| p.line);
        if newer(self.pointer, self.rewind)
            && let Some(tip) = self.tip(self.pointer)
        {
            return Some(tip);
        }
        // The person went back in the conversation, and nothing was written since.
        if let Some(rewind) = self.rewind
            && self
                .rows
                .get(last)
                .is_some_and(|row| row.line < rewind.line)
        {
            return match rewind.id {
                Some(id) => self.row(id).or(Some(last)),
                None => None,
            };
        }
        self.tip(self.rewind).or(Some(last))
    }

    fn before(&self, row: usize) -> Option<usize> {
        let found = self.rows.get(row)?;
        let parent = found.parent.and_then(|id| self.row(id));
        if let Kind::Boundary(_) = found.kind {
            parent.filter(|p| *p < row).or_else(|| self.last(row))
        } else {
            parent
        }
    }

    /// In the order of the file.
    pub fn conversation(&self) -> Vec<Line> {
        let mut on = vec![false; self.rows.len()];
        let mut next = self.end();
        while let Some(row) = next
            && let Some(on) = on.get_mut(row)
            && !*on
        {
            *on = true;
            next = self.before(row);
        }

        // Claude Code writes every block of a message as a row, and hangs the next message behind only one of them.
        let messages: HashSet<_> = self
            .rows
            .iter()
            .zip(&on)
            .filter(|(row, on)| **on && row.kind == Kind::Assistant)
            .filter_map(|(row, _)| row.message)
            .collect();
        let mut blocks = HashSet::new();
        for (at, (row, on)) in self.rows.iter().zip(&mut on).enumerate() {
            let same = row.message.is_some_and(|id| messages.contains(&id));
            if row.kind == Kind::Assistant && (*on || same) {
                *on = true;
                blocks.insert(at);
            }
        }
        let end = on.iter().rposition(|on| *on);
        let kept = |tail: Option<usize>| {
            let row = tail.and_then(|id| self.row(id));
            row.and_then(|row| on.get(row)) == Some(&true)
        };
        let mut lines = vec![];
        for (at, (row, on)) in self.rows.iter().zip(&on).enumerate() {
            let parent = row.parent.and_then(|id| self.row(id));
            let beside = !on
                && row.kind == Kind::Message
                && parent.is_some_and(|parent| blocks.contains(&parent));
            let compacted =
                matches!(row.kind, Kind::Boundary(tail) if Some(at) < end && kept(tail));
            if *on || beside || compacted {
                lines.push(Line {
                    at: row.at,
                    bytes: row.bytes,
                    beside,
                });
            }
        }
        lines
    }
}
