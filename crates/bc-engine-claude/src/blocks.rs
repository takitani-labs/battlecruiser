use crate::{calls::Calls, nonempty, string, tools};
use bc_engine::{Cx, Event, Key, rows::Paths};
use bc_proto::{Content, Notice, Status};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Blocks {
    pub next: u64,
    #[serde(with = "bc_engine::pairs")]
    lanes: BTreeMap<Option<Key>, Lane>,
}

#[derive(Serialize, Deserialize)]
struct Lane {
    message: String,
    open: Option<Block>,
    unconfirmed: Vec<Key>,
}

#[derive(Serialize, Deserialize)]
struct Block {
    index: u64,
    kind: Kind,
    key: Option<Key>,
    leading: String,
}

#[derive(PartialEq, Serialize, Deserialize)]
enum Kind {
    Text,
    Thinking,
    Tool(String),
}

impl Kind {
    fn parse(block: &Value) -> Option<Self> {
        match string(block, "type") {
            "text" if block.get("text").is_none_or(Value::is_string) => Some(Self::Text),
            "thinking" if block.get("thinking").is_none_or(Value::is_string) => {
                Some(Self::Thinking)
            }
            "tool_use" if nonempty(&block["name"]).is_some() => {
                Some(Self::Tool(nonempty(&block["id"])?.into()))
            }
            _ => None,
        }
    }

    fn text<'a>(&self, value: &'a Value) -> Option<&'a str> {
        match self {
            Self::Text => value["text"].as_str(),
            Self::Thinking => value["thinking"].as_str(),
            Self::Tool(_) => None,
        }
    }

    fn content(&self, text: String) -> Content {
        if *self == Self::Thinking {
            Content::Thinking(text)
        } else {
            Content::Text(text)
        }
    }
}

impl Lane {
    // A stop also follows abandoned blocks. Only the full frame can confirm one.
    fn close(&mut self) {
        if let Some(key) = self.open.take().and_then(|b| b.key) {
            self.unconfirmed.push(key);
        }
    }

    fn discard(&mut self, cx: &mut Cx) {
        self.close();
        cx.events
            .extend(self.unconfirmed.drain(..).map(Event::Removed));
    }
}

impl Blocks {
    pub fn discard(&mut self, parent: Option<Key>, cx: &mut Cx) {
        if let Some(mut lane) = self.lanes.remove(&parent) {
            lane.discard(cx);
        }
    }

    pub fn end(&mut self, cx: &mut Cx) {
        for lane in self.lanes.values_mut() {
            lane.discard(cx);
        }
        self.lanes.clear();
    }

    pub fn notice(&mut self, parent: Option<Key>, notice: Notice, cx: &mut Cx) {
        if matches!(&notice, Notice::Said { text, .. } if text.trim().is_empty()) {
            return;
        }
        cx.events.push(Event::Item {
            key: Key::after(&mut self.next),
            parent,
            status: Status::Done,
            content: Content::Notice(notice),
            parts: None,
        });
    }

    pub fn stream(&mut self, parent: Option<Key>, frame: &Value, paths: &Paths, cx: &mut Cx) {
        let event = &frame["event"];
        let ty = string(event, "type");
        if ty == "message_start" {
            if let Some(id) = nonempty(&event["message"]["id"]) {
                self.discard(parent, cx);
                self.lanes.insert(
                    parent,
                    Lane {
                        message: id.into(),
                        open: None,
                        unconfirmed: Vec::new(),
                    },
                );
            }
            return;
        }
        let Some(lane) = self.lanes.get_mut(&parent) else {
            return;
        };
        if let Some(id) = frame["api_message_id"].as_str()
            && id != lane.message
        {
            return;
        }
        let Some(index) = event["index"].as_u64() else {
            return;
        };
        if ty == "content_block_start" {
            let block = &event["content_block"];
            let Some(kind) = Kind::parse(block) else {
                return;
            };
            lane.close();
            let mut live = Block {
                index,
                kind,
                key: None,
                leading: String::new(),
            };
            if let Some(text) = live.kind.text(block) {
                live.delta(text, &mut self.next, parent, cx);
            } else if matches!(live.kind, Kind::Tool(_)) {
                let key = Key::after(&mut self.next);
                live.key = Some(key);
                let tool = tools::row(string(block, "name"), &Value::Null, paths);
                cx.events.push(Event::Item {
                    key,
                    parent,
                    status: Status::Running,
                    content: Content::Tool(tool),
                    parts: None,
                });
            }
            lane.open = Some(live);
            return;
        }
        let Some(live) = lane.open.as_mut().filter(|b| b.index == index) else {
            return;
        };
        let delta = &event["delta"];
        match ty {
            "content_block_stop" => lane.close(),
            "content_block_delta"
                if matches!(
                    (&live.kind, string(delta, "type")),
                    (Kind::Text, "text_delta") | (Kind::Thinking, "thinking_delta")
                ) =>
            {
                if let Some(text) = live.kind.text(delta) {
                    live.delta(text, &mut self.next, parent, cx);
                }
            }
            _ => {}
        }
    }

    pub fn confirm(
        &mut self,
        parent: Option<Key>,
        frame: &Value,
        block: &Value,
        calls: &mut Calls,
        paths: &Paths,
        cx: &mut Cx,
    ) {
        let Some(kind) = Kind::parse(block) else {
            return;
        };
        let text = kind.text(block);
        if text.is_none() && !matches!(kind, Kind::Tool(_)) {
            return;
        }
        let mut key = None;
        if let Some(lane) = self.lanes.get_mut(&parent) {
            if lane.message == string(&frame["message"], "id")
                && lane.open.as_ref().is_some_and(|b| b.kind == kind)
            {
                key = lane.open.take().and_then(|b| b.key);
            } else {
                lane.discard(cx);
            }
        }
        if let Kind::Tool(id) = kind {
            if calls.key(&block["id"]).is_some() {
                // It is there since its task started.
                cx.events.extend(key.map(Event::Removed));
                return;
            }
            let key = key.unwrap_or_else(|| Key::after(&mut self.next));
            calls.start(id, key, parent, block, paths, cx);
        } else if let Some(text) = text.filter(|s| !s.trim().is_empty()) {
            let status = if frame["aborted"] == true {
                Status::Stopped
            } else {
                Status::Done
            };
            cx.events.push(Event::Item {
                key: key.unwrap_or_else(|| Key::after(&mut self.next)),
                parent,
                status,
                content: kind.content(text.into()),
                parts: None,
            });
        } else if let Some(key) = key {
            cx.events.push(Event::Removed(key));
        }
    }
}

impl Block {
    fn delta(&mut self, text: &str, next: &mut u64, parent: Option<Key>, cx: &mut Cx) {
        if text.is_empty() {
            return;
        }
        if let Some(key) = self.key {
            cx.events.push(Event::Append {
                key,
                text: text.into(),
            });
            return;
        }
        self.leading.push_str(text);
        if !text.trim().is_empty() {
            let key = Key::after(next);
            self.key = Some(key);
            cx.events.push(Event::Item {
                key,
                parent,
                status: Status::Running,
                content: self.kind.content(std::mem::take(&mut self.leading)),
                parts: None,
            });
        }
    }
}
