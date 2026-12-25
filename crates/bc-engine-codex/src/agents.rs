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
use serde_json::Value;

/// An agent of the agent. It has a thread of its own, and a row for every turn in there.
pub(crate) struct Agent {
    name: String,
    task: String,
    /// The thread of whoever told it something last, and the row that its next one goes under.
    of: String,
    parent: Option<Key>,
    pub turn: u64,
    /// The last one.
    pub row: Key,
    pub runs: bool,
    pub calls: u64,
    /// What it said last.
    pub report: String,
}

impl Agent {
    fn new(of: &str, parent: Option<Key>, name: &str, task: &str) -> Self {
        Self {
            name: called(name, task),
            task: task.into(),
            of: of.into(),
            parent,
            turn: 0,
            row: Key(0),
            runs: false,
            calls: 0,
            report: String::new(),
        }
    }

    fn tool(&self) -> Tool {
        let label = with_detail("Agent", &self.name, ": ");
        tools::tool("spawn_agent", ToolKind::Agent, &label, "")
    }

    fn parts(&self) -> Vec<NewPart> {
        let mut parts = vec![];
        add(&mut parts, Format::Markdown, self.task.clone());
        parts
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
            "started" => self.agent(thread, child, name, "", cx),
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
            ("spawnAgent", Some(child)) => self.agent(thread, child, "", words, cx),
            ("spawnAgent", None) => {
                let label = with_detail("Agent", &line(words), ": ");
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

    /// One more call that the agent in this thread made.
    pub fn count(&mut self, thread: &str) {
        if let Some(agent) = self.agents.get_mut(thread) {
            agent.calls = agent.calls.saturating_add(1);
        }
    }

    fn message(&mut self, thread: &str, child: &str, name: &str, words: &str, cx: &mut Cx) {
        let tool = tools::tool("send_message", ToolKind::Other, "Message", name);
        self.row(thread, tool, Status::Done, words, cx);
        // An agent also writes to whoever it works for.
        let Some(parent) = self.place(thread).filter(|_| child != self.main) else {
            return;
        };
        self.name(child, name, "", cx);
        let new = || Agent::new(thread, parent, name, "");
        let agent = self.agents.entry(child.into()).or_insert_with(new);
        (agent.of, agent.parent) = (thread.into(), parent);
    }

    fn row(&mut self, thread: &str, tool: Tool, status: Status, words: &str, cx: &mut Cx) {
        let Some(parent) = self.place(thread) else {
            return;
        };
        self.count(thread);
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

    fn agent(&mut self, thread: &str, child: &str, name: &str, task: &str, cx: &mut Cx) {
        let Some(parent) = self.place(thread) else {
            return;
        };
        self.count(thread);
        if self.place(child).is_none() {
            let agent = Agent::new(thread, parent, name, task);
            self.begin(child, agent, cx);
        } else {
            self.name(child, name, task, cx);
        }
    }

    /// For one that began before anything said whose it is.
    fn name(&mut self, child: &str, name: &str, task: &str, cx: &mut Cx) {
        let Some(agent) = self.agents.get_mut(child) else {
            return;
        };
        if !agent.name.is_empty() {
            return;
        }
        (agent.name, agent.task) = (called(name, task), task.into());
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
        let key = self.key();
        (agent.row, agent.runs) = (key, true);
        agent.turn = self.origin(&agent.of);
        let row = Row {
            thread: agent.of.clone(),
            id: child.into(),
            parent: agent.parent,
            tool: agent.tool(),
            phase: self.phase(&agent.of),
            turn: agent.turn,
        };
        cx.events.push(Event::Item {
            key,
            parent: agent.parent,
            status: Status::Running,
            content: Content::Tool(row.tool.clone()),
            parts: Some(agent.parts()),
        });
        self.rows.insert(key, row);
        self.agents.insert(child.into(), agent);
        self.tell_background(cx);
    }

    pub fn agent_turn(&mut self, child: &str, cx: &mut Cx) {
        let agent = match self.agents.get(child) {
            Some(agent) if agent.runs => return,
            Some(agent) => Agent::new(&agent.of, agent.parent, &agent.name, ""),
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
        let Some(agent) = self.agents.get_mut(child) else {
            return;
        };
        if !std::mem::take(&mut agent.runs) {
            return;
        }
        let (mut tool, mut parts) = (agent.tool(), agent.parts());
        tool.note = call_count(agent.calls);
        add(&mut parts, Format::Markdown, agent.report.clone());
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
