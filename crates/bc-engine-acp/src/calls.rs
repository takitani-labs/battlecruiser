use crate::{allocate, list, nonempty, tools};
use bc_engine::{Cx, Event, Key, NewPart, rows::Paths};
use bc_proto::{Ask, Content, Status, Tool};
use serde_json::Value;
use std::collections::HashMap;

const FIELDS: [&str; 8] = [
    "title",
    "name",
    "kind",
    "status",
    "content",
    "locations",
    "rawInput",
    "rawOutput",
];

/// The calls of a turn by the agent's ids. One that ended keeps its id until the turn ends, so that a late word about
/// it makes no second row.
pub(crate) struct Calls {
    names_first: bool,
    calls: HashMap<String, Option<Call>>,
}

#[derive(Default)]
struct Call {
    /// All that the agent said about it so far, in the fields of the protocol.
    state: Value,
    shown: Option<(Key, Tool, Vec<NewPart>)>,
    denied: bool,
}

impl Calls {
    pub fn new(names_first: bool) -> Self {
        Self {
            names_first,
            calls: HashMap::new(),
        }
    }

    pub fn is_new(&self, update: &Value) -> bool {
        nonempty(&update["toolCallId"]).is_some_and(|id| !self.calls.contains_key(id))
    }

    /// The first word about a call and all later ones are the same here: some agents skip the first.
    pub fn update(
        &mut self,
        update: &Value,
        stopping: bool,
        paths: &Paths,
        last: &mut u64,
        cx: &mut Cx,
    ) {
        let Some(id) = nonempty(&update["toolCallId"]) else {
            return;
        };
        let slot = self
            .calls
            .entry(id.into())
            .or_insert_with(|| Some(Call::default()));
        let Some(call) = slot else {
            return;
        };
        if self.names_first && call.state["title"].is_null() {
            call.learn("name", &update["title"]);
        }
        for field in FIELDS {
            call.learn(field, &update[field]);
        }
        // The steps come as a plan as well.
        if call.state["rawInput"]["todos"].is_array() {
            if let Some((key, ..)) = call.shown {
                cx.events.push(Event::Removed(key));
            }
            *slot = None;
            return;
        }
        let mut tool = tools::row(&call.state, paths);
        let mut status = Status::Running;
        let parts;
        if matches!(call.state["status"].as_str(), Some("completed" | "failed")) {
            if call.denied {
                call.state["status"] = "failed".into();
            }
            (status, parts) = tools::end(&call.state, &mut tool, paths);
            if call.denied {
                tool.note = "denied".into();
            } else if stopping {
                tool.note.clear();
                status = Status::Stopped;
            }
        } else {
            parts = tools::input_parts(&tool, &call.state);
            let shown = call.shown.as_ref();
            if shown.is_some_and(|(_, t, p)| *t == tool && *p == parts) {
                return;
            }
        }
        let key = call
            .shown
            .as_ref()
            .map_or_else(|| allocate(last), |shown| shown.0);
        if status == Status::Running {
            call.shown = Some((key, tool.clone(), parts.clone()));
        } else {
            *slot = None;
        }
        show(key, status, tool, parts, cx);
    }

    pub fn ask(&self, asked: &Value, paths: &Paths) -> Ask {
        let mut call = Call::default();
        let known = asked["toolCallId"]
            .as_str()
            .and_then(|id| self.calls.get(id)?.as_ref());
        // What the call itself said comes last: Kimi asks about one with less than it told before.
        for state in [Some(asked), known.map(|call| &call.state)]
            .into_iter()
            .flatten()
        {
            for field in FIELDS {
                call.learn(field, &state[field]);
            }
        }
        tools::ask(&call.state, asked, paths)
    }

    pub fn deny(&mut self, id: &str) {
        if let Some(Some(call)) = self.calls.get_mut(id) {
            call.denied = true;
        }
    }

    pub fn end_turn(&mut self, cx: &mut Cx) {
        let open = self.calls.drain().filter_map(|(_, call)| call?.shown);
        let mut open: Vec<_> = open.collect();
        open.sort_by_key(|shown| shown.0);
        for (key, tool, parts) in open {
            show(key, Status::Stopped, tool, parts, cx);
        }
    }
}

impl Call {
    fn learn(&mut self, field: &str, value: &Value) {
        let known = match field {
            "content" | "locations" => value.is_array(),
            "rawInput" | "rawOutput" => !value.is_null(),
            _ => nonempty(value).is_some(),
        };
        if !known {
            return;
        }
        let mut value = value.clone();
        // Some show the change first and say only that it was made at the end.
        if let ("content", Some(blocks)) = (field, value.as_array_mut())
            && !blocks.iter().any(tools::is_diff)
        {
            let diffs = list(&self.state[field]).iter();
            blocks.extend(diffs.filter(|block| tools::is_diff(block)).cloned());
        }
        self.state[field] = value;
    }
}

fn show(key: Key, status: Status, tool: Tool, parts: Vec<NewPart>, cx: &mut Cx) {
    cx.events.push(Event::Item {
        key,
        parent: None,
        status,
        content: Content::Tool(tool),
        parts: Some(parts),
    });
}
