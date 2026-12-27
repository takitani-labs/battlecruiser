use crate::{
    agents::Agent,
    list, nonempty,
    running::Row,
    string,
    tools::{self, Shown},
};
use bc_engine::{Cx, Event, Key, NewPart, rows::Paths};
use bc_proto::{Content, Format, Notice, Outcome, Status, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

/// What the threads of Codex say and do. One is the thread that the person sees, the others are its agents.
#[derive(Serialize, Deserialize)]
pub(crate) struct Items {
    pub(crate) paths: Paths,
    pub main: String,
    /// Whether it has a turn, and how many it had.
    pub open: bool,
    pub turn: u64,
    next: u64,
    texts: Vec<Text>,
    pub(crate) rows: BTreeMap<Key, Row>,
    pub(crate) agents: HashMap<String, Agent>,
    /// The thread that is beginning an agent. Some models name the agent only after it began.
    pub(crate) spawning: String,
    plans: HashMap<String, Key>,
    pub(crate) background: Vec<String>,
}

/// A message or a thought that is being written.
#[derive(Serialize, Deserialize)]
struct Text {
    thread: String,
    id: String,
    /// From the first character that shows.
    key: Option<Key>,
    parent: Option<Key>,
    thinking: bool,
    section: u64,
    text: String,
}

impl Text {
    fn show(self, key: Key, status: Status, cx: &mut Cx) {
        cx.events.push(Event::Item {
            key,
            parent: self.parent,
            status,
            content: content(self.thinking, self.text),
            parts: None,
        });
    }
}

fn content(thinking: bool, text: String) -> Content {
    if thinking {
        Content::Thinking(text)
    } else {
        Content::Text(text)
    }
}

impl Items {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            main: String::new(),
            open: false,
            turn: 0,
            next: 0,
            texts: vec![],
            rows: BTreeMap::new(),
            agents: HashMap::new(),
            spawning: String::new(),
            plans: HashMap::new(),
            background: vec![],
        }
    }

    pub fn key(&mut self) -> Key {
        Key::after(&mut self.next)
    }

    /// The row that things in this thread belong under. The outer `None` is a thread that nobody has heard of.
    pub fn place(&self, thread: &str) -> Option<Option<Key>> {
        if thread.is_empty() {
            None
        } else if thread == self.main {
            Some(None)
        } else {
            self.agents.get(thread).map(|agent| Some(agent.row))
        }
    }

    pub fn notice(&mut self, notice: Notice, cx: &mut Cx) {
        cx.events.push(Event::Item {
            key: self.key(),
            parent: None,
            status: Status::Done,
            content: Content::Notice(notice),
            parts: None,
        });
    }

    pub fn item(&mut self, thread: &str, item: &Value, done: bool, cx: &mut Cx) {
        let (Some(parent), Some(id)) = (self.place(thread), nonempty(&item["id"])) else {
            return;
        };
        match string(item, "type") {
            // It cuts off what the agent was saying. That is said again, or never.
            "userMessage" => self.forget_texts(thread, cx),
            "" | "hookPrompt" | "functionCallOutput" | "contextCompaction" => {}
            "agentMessage" | "plan" | "reasoning" => self.text(thread, id, item, done, cx),
            "subAgentActivity" => self.activity(thread, item, done, cx),
            "collabAgentToolCall" => self.collaboration(thread, item, done, cx),
            _ => {
                let shown = tools::show(item, done, &self.paths);
                let _ = self.tool(thread, id, parent, shown, cx);
            }
        }
    }

    fn text(&mut self, thread: &str, id: &str, item: &Value, done: bool, cx: &mut Cx) {
        let thinking = item["type"] == "reasoning";
        let text = if thinking {
            let sections: Vec<_> = list(&item["summary"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            sections.join("\n\n")
        } else {
            string(item, "text").into()
        };
        let known = |t: &Text| t.thread == thread && t.id == id;
        let at = self.texts.iter().position(known);
        if !done {
            if at.is_none() {
                self.texts.push(Text {
                    thread: thread.into(),
                    id: id.into(),
                    key: None,
                    parent: self.place(thread).flatten(),
                    thinking,
                    section: 0,
                    text: String::new(),
                });
                self.delta(thread, id, 0, &text, cx);
            }
            return;
        }
        let old = at.map(|at| self.texts.remove(at));
        let (key, parent) = match old {
            Some(old) => (old.key, old.parent),
            None => (None, self.place(thread).flatten()),
        };
        if text.trim().is_empty() {
            cx.events.extend(key.map(Event::Removed));
            return;
        }
        if !thinking && let Some(agent) = self.agents.get_mut(thread) {
            agent.report.clone_from(&text);
        }
        cx.events.push(Event::Item {
            key: key.unwrap_or_else(|| self.key()),
            parent,
            status: Status::Done,
            content: content(thinking, text),
            parts: None,
        });
    }

    pub fn delta(&mut self, thread: &str, id: &str, section: u64, delta: &str, cx: &mut Cx) {
        let mut texts = self.texts.iter_mut();
        let Some(text) = texts.find(|t| t.thread == thread && t.id == id) else {
            return;
        };
        let mut new = String::new();
        if section > text.section && !delta.is_empty() {
            text.section = section;
            if !text.text.is_empty() {
                new.push_str("\n\n");
            }
        }
        new.push_str(delta);
        if new.is_empty() {
            return;
        }
        text.text.push_str(&new);
        if let Some(key) = text.key {
            cx.events.push(Event::Append { key, text: new });
        } else if !text.text.trim().is_empty() {
            let key = Key::after(&mut self.next);
            text.key = Some(key);
            cx.events.push(Event::Item {
                key,
                parent: text.parent,
                status: Status::Running,
                content: content(text.thinking, text.text.clone()),
                parts: None,
            });
        }
    }

    pub fn forget_texts(&mut self, thread: &str, cx: &mut Cx) {
        for text in self.texts.extract_if(.., |t| t.thread == thread) {
            cx.events.extend(text.key.map(Event::Removed));
        }
    }

    pub fn stop_texts(&mut self, thread: &str, cx: &mut Cx) {
        for text in self.texts.extract_if(.., |t| t.thread == thread) {
            if let Some(key) = text.key {
                text.show(key, Status::Stopped, cx);
            }
        }
    }

    /// Its key, if it is a new row and runs.
    pub fn tool(
        &mut self,
        thread: &str,
        id: &str,
        parent: Option<Key>,
        shown: Shown,
        cx: &mut Cx,
    ) -> Option<Key> {
        let known = |(_, row): &(&Key, &Row)| row.thread == thread && row.id == id;
        let old = self.rows.iter().find(known).map(|(key, _)| *key);
        if shown.status != Status::Running {
            if let Some(key) = old {
                self.finish(key, shown, cx);
                return None;
            }
        } else if old.is_some() {
            return None;
        }
        let key = self.key();
        let Shown {
            tool,
            parts,
            status,
        } = shown;
        cx.events.push(Event::Item {
            key,
            parent,
            status,
            content: Content::Tool(tool.clone()),
            parts: Some(parts),
        });
        if status == Status::Running {
            let row = Row {
                thread: thread.into(),
                id: id.into(),
                parent,
                tool,
                phase: self.phase(thread),
                left: false,
                turn: self.origin(thread),
            };
            self.rows.insert(key, row);
            self.tell_background(cx);
        }
        (status == Status::Running).then_some(key)
    }

    /// One row for each turn that has a plan. It changes in place.
    pub fn plan(&mut self, thread: &str, params: &Value, cx: &mut Cx) {
        let (Some(parent), steps) = (self.place(thread), list(&params["plan"])) else {
            return;
        };
        if steps.is_empty() {
            return;
        }
        let mut text = String::new();
        if let Some(why) = nonempty(&params["explanation"]) {
            let _ = writeln!(text, "{why}\n");
        }
        let (mut done, mut now) = (0, "");
        for step in steps {
            let (state, words) = (string(step, "status"), string(step, "step"));
            let mark = if state == "completed" { "x" } else { " " };
            let _ = writeln!(text, "- [{mark}] {words}");
            done += usize::from(state == "completed");
            if state == "inProgress" {
                now = words;
            }
        }
        let mut tool = tools::tool("update_plan", ToolKind::Other, "Plan", now);
        tool.note = format!("{done} of {}", steps.len());
        let key = match self.plans.get(thread) {
            Some(key) => *key,
            None => self.key(),
        };
        self.plans.insert(thread.into(), key);
        cx.events.push(Event::Item {
            key,
            parent,
            status: Status::Done,
            content: Content::Tool(tool),
            parts: Some(vec![NewPart {
                format: Format::Markdown,
                text,
                total: None,
                file: None,
                picture: None,
            }]),
        });
    }

    /// The turn is over, and nobody says how what still ran in it ended.
    pub fn close(&mut self, outcome: Outcome, cx: &mut Cx) {
        for (key, row) in std::mem::take(&mut self.rows) {
            // Of its own agents a finished conversation never says that.
            let status = if row.tool.kind == ToolKind::Agent && outcome == Outcome::Completed {
                Status::Done
            } else {
                Status::Stopped
            };
            let Row { parent, tool, .. } = row;
            cx.events.push(Event::Item {
                key,
                parent,
                status,
                content: Content::Tool(tool),
                parts: None,
            });
        }
        self.agents.clear();
        if std::mem::take(&mut self.open) {
            cx.events.push(Event::TurnEnded(outcome));
        }
    }

    pub fn end_plan(&mut self, thread: &str) {
        self.plans.remove(thread);
    }
}
