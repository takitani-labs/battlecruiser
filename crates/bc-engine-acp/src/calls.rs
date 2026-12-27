use crate::{
    agents::{self, Agent, Mark},
    list, nonempty, tools,
};
use bc_engine::{
    Cx, Event, Key, NewPart,
    rows::{Paths, sort},
};
use bc_proto::{Ask, Content, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
#[derive(Serialize, Deserialize)]
pub(crate) struct Calls {
    #[serde(with = "agents::by_name")]
    agent: &'static Agent,
    open: HashMap<String, Call>,
    /// What runs on, as it was last sent.
    background: Vec<String>,
    /// The agent said that one was over, and may still go on by itself because of it.
    pub told: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Call {
    /// All that the agent said about it so far, in the fields of the protocol, and the exit code as `exit`.
    state: Value,
    shown: Option<(Key, Tool, Vec<NewPart>)>,
    denied: bool,
    /// It runs on after the turn. This is what the agent said when that began.
    background: Option<String>,
}

/// Whether one of the words is in its place.
pub(crate) fn marked(update: &Value, marks: &[Mark]) -> bool {
    marks
        .iter()
        .any(|(place, word)| match update.pointer(place) {
            Some(Value::String(text)) => text.contains(word),
            Some(Value::Bool(true)) => *word == "true",
            _ => false,
        })
}

impl Calls {
    pub fn new(agent: &'static Agent) -> Self {
        Self {
            agent,
            open: HashMap::new(),
            background: Vec::new(),
            told: false,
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

    /// Whether the agent waits for one.
    pub fn any(&self) -> bool {
        self.open.values().any(|call| call.background.is_none())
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
        if self.agent.names_first && call.state["title"].is_null() {
            call.learn("name", &word["title"]);
        }
        for field in FIELDS {
            call.learn(field, &word[field]);
        }
        if let Some(code) = tools::exit_code(&word["rawOutput"]) {
            call.state["exit"] = code.into();
        }
        let runs_on = marked(word, self.agent.runs_on);
        let left = runs_on && call.background.is_none();
        if runs_on {
            // Some say that the call is completed then.
            call.state["status"] = "in_progress".into();
            call.background = Some(tools::said(&call.state, &[]));
        }
        // The steps come as a plan as well.
        let steps = call.state["rawInput"]["todos"].is_array();
        if steps || matches!(call.state["status"].as_str(), Some("completed" | "failed")) {
            match self.open.remove(id) {
                Some(call) if !steps => self.ended(call, stopping, paths, last, cx),
                Some(call) => cx.events.extend(call.shown.map(|s| Event::Removed(s.0))),
                None => {}
            }
            return;
        }
        let mut tool = tools::row(&call.state, paths);
        if call.background.is_some() {
            tool.note = "background".into();
        }
        let parts = tools::input_parts(&tool, &call.state);
        let key = match &call.shown {
            Some((_, t, p)) if *t == tool && *p == parts => return,
            Some((key, ..)) => *key,
            None => Key::after(last),
        };
        call.shown = Some((key, tool.clone(), parts.clone()));
        let sort = (left && tool.kind != ToolKind::Agent).then(|| sort(&tool));
        show(key, Status::Running, tool, Some(parts), cx);
        cx.events
            .extend(sort.map(|sort| Event::LeftRunning { key, sort }));
        if runs_on {
            self.tell(cx);
        }
    }

    fn ended(&mut self, call: Call, stopped: bool, paths: &Paths, last: &mut u64, cx: &mut Cx) {
        self.told |= call.background.is_some();
        call.end(stopped, self.agent, paths, last, cx);
        self.tell(cx);
    }

    /// The agent says elsewhere that what it calls `name` is over.
    pub fn over(&mut self, name: &str, update: &Value, paths: &Paths, last: &mut u64, cx: &mut Cx) {
        let named = |call: &Call| call.background.as_ref().is_some_and(|b| b.contains(name));
        let id = self.open.iter().find(|(_, call)| named(call));
        if let Some(mut call) = id
            .map(|(id, _)| id.clone())
            .and_then(|id| self.open.remove(&id))
        {
            let status = nonempty(&update["status"]).unwrap_or("completed");
            call.state["status"] = status.into();
            // Without another word, the call still has the one that it runs on.
            if call.background == Some(tools::said(&call.state, &[])) {
                call.state["content"] = json!([{"content": {"text": update["output"]}}]);
            }
            self.ended(call, false, paths, last, cx);
        }
    }

    /// The agent did something by itself, as it does once for each call that ran on and is over.
    pub fn woke(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.told) || !self.agent.wakes {
            return;
        }
        // It does not say which. The newest is the least likely to be there for long.
        let newest = (self.open.iter())
            .filter(|(_, call)| call.background.is_some())
            .max_by_key(|(_, call)| call.shown.as_ref().map(|shown| shown.0))
            .map(|(id, _)| id.clone());
        if let Some(call) = newest.and_then(|id| self.open.remove(&id)) {
            call.leave(Status::Done, cx);
            self.tell(cx);
        }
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
        for call in self.take(|call| call.background.is_none()) {
            call.end(true, self.agent, paths, last, cx);
        }
    }

    pub fn finish(&mut self, paths: &Paths, last: &mut u64, cx: &mut Cx) {
        for mut call in self.take(|_| true) {
            if call.background.is_some() {
                call.leave(Status::Done, cx);
            } else {
                call.state["status"] = "completed".into();
                call.end(true, self.agent, paths, last, cx);
            }
        }
        self.tell(cx);
    }

    /// Nothing runs on.
    pub fn stop(&mut self, cx: &mut Cx) {
        for call in self.take(|call| call.background.is_some()) {
            call.leave(Status::Stopped, cx);
        }
        self.tell(cx);
    }

    /// In the order in which they are shown.
    fn take(&mut self, which: impl Fn(&Call) -> bool) -> Vec<Call> {
        let calls = self.open.extract_if(|_, call| which(call));
        let mut calls: Vec<_> = calls.map(|(_, call)| call).collect();
        calls.sort_by_key(|call| call.shown.as_ref().map(|shown| shown.0));
        calls
    }

    /// Says what runs on when that changed.
    fn tell(&mut self, cx: &mut Cx) {
        let mut shown: Vec<_> = (self.open.values())
            .filter(|call| call.background.is_some())
            .filter_map(|call| call.shown.as_ref())
            .collect();
        shown.sort_by_key(|shown| shown.0);
        let background: Vec<_> = shown
            .iter()
            .map(|(_, tool, _)| tools::about(tool))
            .collect();
        if background != self.background {
            self.background.clone_from(&background);
            cx.events.push(Event::Background(background));
        }
    }

    /// Whether the agent may be at work by itself because of one.
    pub fn runs_on(&self) -> bool {
        self.told || !self.background.is_empty()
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
    fn end(mut self, stopped: bool, agent: &Agent, paths: &Paths, last: &mut u64, cx: &mut Cx) {
        if self.denied {
            self.state["status"] = "failed".into();
        }
        let mut tool = tools::row(&self.state, paths);
        let (mut status, parts) = tools::end(&self.state, &mut tool, agent, paths);
        if self.denied {
            tool.note = "denied".into();
        } else if stopped && (status == Status::Failed || tool.kind == ToolKind::Command) {
            // Gemini calls a command that it was told to stop completed.
            tool.note.clear();
            status = Status::Stopped;
        }
        let key = self.shown.map_or_else(|| Key::after(last), |shown| shown.0);
        show(key, status, tool, Some(parts), cx);
    }

    /// It ran on, and nothing says what came of it.
    fn leave(self, status: Status, cx: &mut Cx) {
        if let Some((key, mut tool, _)) = self.shown {
            tool.note.clear();
            show(key, status, tool, None, cx);
        }
    }
}

fn show(key: Key, status: Status, tool: Tool, parts: Option<Vec<NewPart>>, cx: &mut Cx) {
    cx.events.push(Event::Item {
        key,
        parent: None,
        status,
        content: Content::Tool(tool),
        parts,
    });
}
