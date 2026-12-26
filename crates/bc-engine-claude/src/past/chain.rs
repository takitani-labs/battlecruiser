//! Which lines of a session file are the conversation that `claude --resume` goes on with.

use bc_engine::{frame, nonempty, string};
use serde::{Deserialize, de::IgnoredAny};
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
    /// Whether the last compaction kept messages as they were.
    kept: bool,
    pointer: Option<Pointer>,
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
    result: bool,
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
    /// The person went back in the conversation.
    back: bool,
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
    tool_use_result: Option<IgnoredAny>,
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
            tool_use_result: (!value["toolUseResult"].is_null()).then_some(IgnoredAny),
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
            let id = head.leaf_uuid.map(|id| self.id(id));
            let repeats = self.pointer.is_some_and(|p| p.back && p.id == id);
            if head.explicit || id.is_some() && !repeats {
                self.pointer = Some(Pointer {
                    line: self.lines,
                    id,
                    back: head.explicit,
                });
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
                let tail = segment.and_then(|s| s.tail_uuid).map(|id| self.id(id));
                self.kept = tail.is_some();
                Kind::Boundary(tail)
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
            result: head.tool_use_result.is_some(),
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

    /// The last message of the conversation.
    fn end(&self) -> Option<usize> {
        let last = self.last(self.rows.len())?;
        let Some(pointer) = self.pointer.filter(|p| p.line > self.boundary) else {
            return Some(last);
        };
        let known = pointer.id.and_then(|id| self.known.get(id));
        let target = known.and_then(|known| known.row);
        if pointer.back && self.rows.get(last)?.line < pointer.line {
            return pointer.id.and(target.or(Some(last)));
        }
        // Claude Code writes the pointer before it has written the last rows, so they often go on from where it points.
        let on = self.on(last);
        let goes_on = |row: usize| {
            // The results of calls made at once hang side by side, each behind its own call.
            let result = self.rows.get(row).filter(|row| row.result);
            let call = result.and_then(|row| self.row(row.parent?));
            on.get(call.unwrap_or(row)) == Some(&true)
        };
        let followed = self.kept && known.is_some_and(|known| known.followed);
        target
            .filter(|row| !followed && !goes_on(*row))
            .or(Some(last))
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

    /// The rows from the first message to this one, with every block of each message.
    fn on(&self, end: usize) -> Vec<bool> {
        let mut on = vec![false; self.rows.len()];
        let mut next = Some(end);
        while let Some(row) = next
            && let Some(on) = on.get_mut(row)
            && !*on
        {
            *on = true;
            next = self.before(row);
        }

        // Claude Code writes every block of a message as a row, and hangs the next message behind only one of them.
        let block = |row: &Row| row.message.filter(|_| row.kind == Kind::Assistant);
        let rows = || self.rows.iter().map(block);
        let on_chain = rows().zip(&on).filter(|(_, on)| **on);
        let messages: HashSet<_> = on_chain.filter_map(|(id, _)| id).collect();
        for (id, on) in rows().zip(&mut on) {
            *on |= id.is_some_and(|id| messages.contains(&id));
        }
        on
    }

    /// In the order of the file.
    pub fn conversation(&self) -> Vec<Line> {
        let Some(end) = self.end() else {
            return vec![];
        };
        let on = self.on(end);
        let end = on.iter().rposition(|on| *on);
        let kept = |tail: Option<usize>| {
            let row = tail.and_then(|id| self.row(id));
            row.and_then(|row| on.get(row)) == Some(&true)
        };
        let block = |row: usize| {
            on.get(row) == Some(&true)
                && matches!(self.rows.get(row), Some(row) if row.kind == Kind::Assistant)
        };
        let mut lines = vec![];
        for (at, (row, on)) in self.rows.iter().zip(&on).enumerate() {
            let parent = row.parent.and_then(|id| self.row(id));
            let beside = !on && row.kind == Kind::Message && parent.is_some_and(block);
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
