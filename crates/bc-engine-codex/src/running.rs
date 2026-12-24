use crate::{
    items::Items,
    list,
    rpc::{Rpc, Sent},
    string,
    tools::Shown,
};
use bc_engine::{Cx, Event, Key};
use bc_proto::{Content, Status, Tool, ToolKind};
use serde_json::{Value, json};

/// A row whose call has not ended.
pub(crate) struct Row {
    pub thread: String,
    pub id: String,
    pub parent: Option<Key>,
    pub tool: Tool,
    pub phase: Phase,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    /// In the turn that began it.
    Turn,
    /// That turn is over and it runs on.
    After,
    /// Shown as stopped, because nothing said how it ended. What says so later corrects it.
    Missing,
    /// The person stopped it.
    Killed,
}

impl Row {
    fn is_command(&self) -> bool {
        self.tool.name == "commandExecution"
    }

    fn stop(&mut self, key: Key, cx: &mut Cx) {
        self.tool.note.clear();
        cx.events.push(Event::Item {
            key,
            parent: self.parent,
            status: Status::Stopped,
            content: Content::Tool(self.tool.clone()),
            parts: None,
        });
    }

    fn words(&self) -> String {
        let Tool { label, detail, .. } = &self.tool;
        match self.tool.kind {
            ToolKind::Command => detail.clone(),
            ToolKind::Agent => name(label).into(),
            _ => format!("{label} {detail}").trim_end().into(),
        }
    }
}

/// Of an agent, from the label of its row.
pub(crate) fn name(label: &str) -> &str {
    label.strip_prefix("Agent: ").unwrap_or(label)
}

impl Items {
    /// What begins between two turns is not in any.
    pub fn phase(&self, thread: &str) -> Phase {
        let open = match self.agents.get(thread) {
            Some(agent) => agent.runs,
            None => self.open,
        };
        if open { Phase::Turn } else { Phase::After }
    }

    pub fn finish(&mut self, key: Key, shown: Shown, cx: &mut Cx) {
        let Some(row) = self.rows.remove(&key) else {
            return;
        };
        let Shown {
            mut tool,
            parts,
            mut status,
        } = shown;
        if row.phase == Phase::Killed {
            status = Status::Stopped;
            tool.note.clear();
        }
        cx.events.push(Event::Item {
            key,
            parent: row.parent,
            status,
            content: Content::Tool(tool),
            parts: Some(parts),
        });
        self.tell_background(cx);
    }

    pub fn tell_background(&mut self, cx: &mut Cx) {
        let after = self.rows.values().filter(|row| row.phase == Phase::After);
        let words: Vec<_> = after.map(Row::words).collect();
        if words != self.background {
            self.background.clone_from(&words);
            cx.events.push(Event::Background(words));
        }
    }

    /// The turn of `thread` is over. Codex leaves its commands and its agents running, also after a stop. `kill` ends
    /// those that this turn began, because a stop is meant for them too.
    pub fn end(&mut self, thread: &str, stopped: bool, kill: bool, rpc: &mut Rpc, cx: &mut Cx) {
        let mut threads = vec![thread.to_owned()];
        let mut agents = false;
        while let Some(thread) = threads.pop() {
            if stopped {
                self.stop_texts(&thread, cx);
            } else {
                self.forget_texts(&thread, cx);
            }
            self.end_plan(&thread);
            let mut commands = false;
            for (key, row) in &mut self.rows {
                let ends = row.phase == Phase::Turn || (agents && row.phase == Phase::After);
                if row.thread != thread || !ends {
                    continue;
                }
                let agent = row.tool.kind == ToolKind::Agent;
                if kill {
                    row.phase = Phase::Killed;
                    row.stop(*key, cx);
                    if agent {
                        rpc.call("turn/interrupt", json!({"threadId":row.id,"turnId":""}), cx);
                        threads.push(row.id.clone());
                    }
                } else if agent || row.is_command() {
                    row.phase = Phase::After;
                } else {
                    row.phase = Phase::Missing;
                    row.stop(*key, cx);
                }
                commands |= row.is_command();
            }
            agents = kill;
            if commands {
                let params = json!({"threadId":thread});
                let method = "thread/backgroundTerminals/list";
                rpc.ask(Sent::Commands(thread), method, params, cx);
            }
        }
        self.tell_background(cx);
    }

    /// Codex can forget to say that a command ended, and it runs on until somebody asks for its end.
    pub fn commands(&mut self, thread: &str, result: &Value, rpc: &mut Rpc, cx: &mut Cx) {
        if !result["data"].is_array() || !result["nextCursor"].is_null() {
            return;
        }
        let running = list(&result["data"]);
        self.rows.retain(|key, row| {
            if row.thread != thread || !row.is_command() {
                return true;
            }
            let command = running.iter().find(|c| string(c, "itemId") == row.id);
            match (row.phase, command) {
                (Phase::Killed, Some(command)) => {
                    let params = json!({"threadId":thread,"processId":command["processId"]});
                    rpc.call("thread/backgroundTerminals/terminate", params, cx);
                }
                (Phase::Killed, None) => return false,
                (Phase::After, None) => {
                    row.phase = Phase::Missing;
                    row.stop(*key, cx);
                }
                _ => {}
            }
            true
        });
        self.tell_background(cx);
    }
}
