use crate::{
    items::Items,
    list, nonempty,
    rpc::Rpc,
    running::{Phase, Row},
    string,
    tools::{self, Shown},
};
use bc_engine::{Cx, Event, Key, NewPart, rows::*};
use bc_proto::{Content, Format, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An agent of the agent. It has a thread of its own, and one row for all its turns in there.
#[derive(Serialize, Deserialize)]
pub(crate) struct Agent {
    name: String,
    task: String,
    #[serde(default)]
    model: String,
    /// The thread of whoever told it something last.
    of: String,
    /// The row of whoever began it.
    parent: Option<Key>,
    pub turn: u64,
    /// `Key(0)` until it has a turn.
    pub row: Key,
    pub runs: bool,
    /// What it said last.
    pub report: String,
}

impl Agent {
    fn new(of: &str, parent: Option<Key>, name: &str, task: &str) -> Self {
        Self {
            name: called(name, task),
            task: task.into(),
            model: String::new(),
            of: of.into(),
            parent,
            turn: 0,
            row: Key(0),
            runs: false,
            report: String::new(),
        }
    }

    fn tool(&self) -> Tool {
        let label = agent_label(&self.name);
        tools::tool("spawn_agent", ToolKind::Agent, &label, &self.model)
    }

    fn parts(&self) -> Vec<NewPart> {
        let mut parts = vec![];
        add(&mut parts, Format::Markdown, self.task.clone());
        parts
    }
}

/// "gpt-6.3-astra · low".
pub(crate) fn on_model(model: &str, effort: &str) -> String {
    let both = [model, effort].into_iter().filter(|word| !word.is_empty());
    both.collect::<Vec<_>>().join(" · ")
}

fn runs_on(item: &Value) -> String {
    match string(item, "model") {
        "" => String::new(),
        model => on_model(model, string(item, "reasoningEffort")),
    }
}

fn called(name: &str, task: &str) -> String {
    if name.is_empty() {
        line(task)
    } else {
        name.into()
    }
}

impl Items {
    /// The current models name an agent and keep its task to themselves.
    pub fn activity(&mut self, thread: &str, item: &Value, done: bool, cx: &mut Cx) {
        // By the end of it the agent can have begun, and then nobody would know whose it is.
        let Some(child) = nonempty(&item["agentThreadId"]).filter(|_| !done) else {
            return;
        };
        let path = string(item, "agentPath");
        let name = path.rsplit('/').next().unwrap_or(path);
        match string(item, "kind") {
            "started" => self.agent(thread, child, name, "", &runs_on(item), cx),
            "interacted" => self.message(thread, child, name, "", cx),
            _ => {}
        }
    }

    /// Other models give the task and no name.
    pub fn collaboration(&mut self, thread: &str, item: &Value, done: bool, cx: &mut Cx) {
        self.spawning.clear();
        if !done {
            if item["tool"] == "spawnAgent" {
                self.spawning.push_str(thread);
            }
            return;
        }
        let children = list(&item["receiverThreadIds"]);
        let child = children.first().and_then(nonempty);
        let words = string(item, "prompt");
        match (string(item, "tool"), child) {
            ("spawnAgent", Some(child)) => {
                self.agent(thread, child, "", words, &runs_on(item), cx);
            }
            ("spawnAgent", None) => {
                let label = agent_label(&line(words));
                let mut tool = tools::tool("spawn_agent", ToolKind::Agent, &label, "");
                tool.note = "failed".into();
                self.row(thread, tool, Status::Failed, words, cx);
            }
            ("sendInput" | "sendMessage" | "followupTask", Some(child)) => {
                let agent = self.agents.get(child);
                let name = agent.map(|a| a.name.clone()).unwrap_or_default();
                self.message(thread, child, &name, words, cx);
            }
            _ => {}
        }
    }

    fn message(&mut self, thread: &str, child: &str, name: &str, words: &str, cx: &mut Cx) {
        let tool = tools::tool("send_message", ToolKind::Other, "Message", name);
        self.row(thread, tool, Status::Done, words, cx);
        // An agent also writes to whoever it works for.
        let Some(parent) = self.place(thread).filter(|_| child != self.main) else {
            return;
        };
        self.name(child, name, "", "", cx);
        let new = || Agent::new(thread, parent, name, "");
        let agent = self.agents.entry(child.into()).or_insert_with(new);
        agent.of = thread.into();
        if agent.row != Key(0) && !words.is_empty() {
            let parent = Some(agent.row);
            cx.events.push(Event::Item {
                key: self.key(),
                parent,
                status: Status::Done,
                content: Content::User(words.into()),
                parts: None,
            });
        }
    }

    fn row(&mut self, thread: &str, tool: Tool, status: Status, words: &str, cx: &mut Cx) {
        let Some(parent) = self.place(thread) else {
            return;
        };
        let mut parts = vec![];
        add(&mut parts, Format::Markdown, words.into());
        cx.events.push(Event::Item {
            key: self.key(),
            parent,
            status,
            content: Content::Tool(tool),
            parts: Some(parts),
        });
    }

    fn agent(
        &mut self,
        thread: &str,
        child: &str,
        name: &str,
        task: &str,
        model: &str,
        cx: &mut Cx,
    ) {
        let Some(parent) = self.place(thread) else {
            return;
        };
        if self.place(child).is_none() {
            let mut agent = Agent::new(thread, parent, name, task);
            agent.model = model.into();
            self.begin(child, agent, cx);
        } else {
            self.name(child, name, task, model, cx);
        }
    }

    /// For one that began before anything said whose it is.
    fn name(&mut self, child: &str, name: &str, task: &str, model: &str, cx: &mut Cx) {
        let Some(agent) = self.agents.get_mut(child) else {
            return;
        };
        if !agent.name.is_empty() {
            return;
        }
        (agent.name, agent.task) = (called(name, task), task.into());
        if !model.is_empty() {
            agent.model = model.into();
        }
        if let Some(row) = self.rows.get_mut(&agent.row) {
            row.tool = agent.tool();
            cx.events.push(Event::Item {
                key: agent.row,
                parent: row.parent,
                status: Status::Running,
                content: Content::Tool(row.tool.clone()),
                parts: Some(agent.parts()),
            });
        }
    }

    fn begin(&mut self, child: &str, mut agent: Agent, cx: &mut Cx) {
        // Later it goes on where it was, with what it was asked and what it said.
        let parts = (agent.row == Key(0)).then(|| agent.parts());
        if parts.is_some() {
            agent.row = self.key();
        }
        let key = agent.row;
        agent.runs = true;
        agent.turn = self.origin(&agent.of);
        let row = Row {
            thread: agent.of.clone(),
            id: child.into(),
            parent: agent.parent,
            tool: agent.tool(),
            phase: self.phase(&agent.of),
            left: false,
            turn: agent.turn,
        };
        cx.events.push(Event::Item {
            key,
            parent: agent.parent,
            status: Status::Running,
            content: Content::Tool(row.tool.clone()),
            parts,
        });
        self.rows.insert(key, row);
        self.agents.insert(child.into(), agent);
        self.tell_background(cx);
    }

    pub fn agent_turn(&mut self, child: &str, cx: &mut Cx) {
        if self.agents.get(child).is_some_and(|agent| agent.runs) {
            return;
        }
        let agent = match self.agents.remove(child) {
            Some(agent) => agent,
            None if child.is_empty() || self.main.is_empty() => return,
            None => {
                let of = if self.spawning.is_empty() {
                    &self.main
                } else {
                    &self.spawning
                };
                Agent::new(of, self.place(of).flatten(), "", "")
            }
        };
        self.begin(child, agent, cx);
    }

    pub fn agent_ended(&mut self, child: &str, turn: &Value, rpc: &mut Rpc, cx: &mut Cx) {
        let state = string(turn, "status");
        // What it began after the stop is stopped with it.
        let row = self.agents.get(child).and_then(|a| self.rows.get(&a.row));
        let killed = row.is_some_and(|row| row.phase == Phase::Killed);
        self.end(child, state == "interrupted", killed, rpc, cx);
        self.finish_agent(child, turn, cx);
    }

    pub(crate) fn finish_agent(&mut self, child: &str, turn: &Value, cx: &mut Cx) {
        let state = string(turn, "status");
        let Some(agent) = self.agents.get_mut(child) else {
            return;
        };
        if !std::mem::take(&mut agent.runs) {
            return;
        }
        let (mut tool, mut parts) = (agent.tool(), agent.parts());
        // The first part is what it was asked. Without that the report is only in its transcript.
        if !parts.is_empty() {
            add(&mut parts, Format::Markdown, agent.report.clone());
        }
        let status = match state {
            "completed" => Status::Done,
            "interrupted" => Status::Stopped,
            _ => {
                tool.note = "failed".into();
                let why = string(&turn["error"], "message").into();
                add(&mut parts, Format::Plain, why);
                Status::Failed
            }
        };
        let shown = Shown {
            tool,
            parts,
            status,
        };
        let key = agent.row;
        self.finish(key, shown, cx);
    }
}
