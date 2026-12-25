use crate::{allocate, list, nonempty, tools};
use bc_engine::{Cx, Event, Key, NewPart, rows::Paths};
use bc_proto::{Ask, Content, Status, Tool, ToolKind};
use serde_json::Value;
use std::collections::HashMap;

const FIELDS: [&str; 7] = [
    "title",
    "name",
    "kind",
    "status",
    "content",
    "locations",
    "rawInput",
];

/// The calls that have not ended, by the agent's ids. An update about any other one comes too late.
pub(crate) struct Calls {
    names_first: bool,
    open: HashMap<String, Call>,
}

#[derive(Default)]
struct Call {
    /// All that the agent said about it so far, in the fields of the protocol, and the exit code as `exit`.
    state: Value,
    shown: Option<(Key, Tool, Vec<NewPart>)>,
    denied: bool,
}

impl Calls {
    pub fn new(names_first: bool) -> Self {
        Self {
            names_first,
            open: HashMap::new(),
        }
    }

    /// Whether this is the first word about a call.
    pub fn begin(&mut self, word: &Value) -> bool {
        let Some(id) = nonempty(&word["toolCallId"]) else {
            return false;
        };
        let new = !self.open.contains_key(id);
        if new {
            self.open.insert(id.into(), Call::default());
        }
        new
    }

    pub fn update(
        &mut self,
        word: &Value,
        stopping: bool,
        paths: &Paths,
        last: &mut u64,
        cx: &mut Cx,
    ) {
        let id = word["toolCallId"].as_str().unwrap_or_default();
        let Some(call) = self.open.get_mut(id) else {
            return;
        };
        if self.names_first && call.state["title"].is_null() {
            call.learn("name", &word["title"]);
        }
        for field in FIELDS {
            call.learn(field, &word[field]);
        }
        if let Some(code) = tools::exit_code(&word["rawOutput"]) {
            call.state["exit"] = code.into();
        }
        // The steps come as a plan as well.
        let steps = call.state["rawInput"]["todos"].is_array();
        if steps || matches!(call.state["status"].as_str(), Some("completed" | "failed")) {
            match self.open.remove(id) {
                Some(call) if !steps => call.end(stopping, paths, last, cx),
                Some(call) => cx.events.extend(call.shown.map(|s| Event::Removed(s.0))),
                None => {}
            }
            return;
        }
        let tool = tools::row(&call.state, paths);
        let parts = tools::input_parts(&tool, &call.state);
        let key = match &call.shown {
            Some((_, t, p)) if *t == tool && *p == parts => return,
            Some((key, ..)) => *key,
            None => allocate(last),
        };
        call.shown = Some((key, tool.clone(), parts.clone()));
        show(key, Status::Running, tool, parts, cx);
    }

    pub fn ask(&self, asked: &Value, paths: &Paths) -> Ask {
        let known = asked["toolCallId"]
            .as_str()
            .and_then(|id| self.open.get(id));
        tools::ask(known.map_or(asked, |call| &call.state), asked, paths)
    }

    pub fn answered(&mut self, id: &str, denied: bool) {
        if let Some(call) = self.open.get_mut(id) {
            call.denied = denied;
        }
    }

    pub fn end_turn(&mut self, paths: &Paths, last: &mut u64, cx: &mut Cx) {
        let mut open: Vec<_> = self.open.drain().map(|(_, call)| call).collect();
        open.sort_by_key(|call| call.shown.as_ref().map(|shown| shown.0));
        for call in open {
            call.end(true, paths, last, cx);
        }
    }
}

impl Call {
    fn learn(&mut self, field: &str, value: &Value) {
        let known = match field {
            "content" | "locations" => value.is_array(),
            "rawInput" => !value.is_null(),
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

    /// `stopped` when the person stopped the turn, or when the turn ended without it.
    fn end(mut self, stopped: bool, paths: &Paths, last: &mut u64, cx: &mut Cx) {
        if self.denied {
            self.state["status"] = "failed".into();
        }
        let mut tool = tools::row(&self.state, paths);
        let (mut status, parts) = tools::end(&self.state, &mut tool, paths);
        if self.denied {
            tool.note = "denied".into();
        } else if stopped && (status == Status::Failed || tool.kind == ToolKind::Command) {
            // Gemini calls a command that it was told to stop completed.
            tool.note.clear();
            status = Status::Stopped;
        }
        let key = self.shown.map_or_else(|| allocate(last), |shown| shown.0);
        show(key, status, tool, parts, cx);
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
