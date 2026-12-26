use crate::{
    items::Items,
    list,
    rpc::{Rpc, Sent},
    string,
    tools::Shown,
};
use bc_engine::{
    Cx, Event, Key,
    rows::{agent_title, sort},
};
use bc_proto::{Content, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// A row whose call has not ended.
#[derive(Serialize, Deserialize)]
pub(crate) struct Row {
    pub thread: String,
    pub id: String,
    pub parent: Option<Key>,
    pub tool: Tool,
    pub phase: Phase,
    /// `Event::LeftRunning` has been sent.
    #[serde(default)]
    pub left: bool,
    /// Its origin: the turn in the person's thread that led to it, also through agents.
    pub turn: u64,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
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

    /// Whether it goes on when its turn ends, and Codex tells of its end after that.
    fn outlives(&self, stopped: bool) -> bool {
        let mcp = self.tool.name.starts_with("mcp__");
        self.is_command() || self.tool.kind == ToolKind::Agent || (mcp && !stopped)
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
            ToolKind::Agent => agent_title(label).into(),
            _ => format!("{label} {detail}").trim_end().into(),
        }
    }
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

    /// Of what begins in this thread.
    pub fn origin(&self, thread: &str) -> u64 {
        self.agents.get(thread).map_or(self.turn, |a| a.turn)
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
        for (&key, row) in &mut self.rows {
            if row.phase == Phase::After && row.tool.kind != ToolKind::Agent && !row.left {
                row.left = true;
                let sort = sort(&row.tool);
                cx.events.push(Event::LeftRunning { key, sort });
            }
        }
        let after = self.rows.values().filter(|row| row.phase == Phase::After);
        let words: Vec<_> = after.map(Row::words).collect();
        if words != self.background {
            self.background.clone_from(&words);
            cx.events.push(Event::Background(words));
        }
    }

    /// The turn of `thread` is over. Codex leaves its commands and its agents running, also after a stop. `kill` ends
    /// everything with the same origin, because a stop is meant for all of it.
    pub fn end(&mut self, thread: &str, stopped: bool, kill: bool, rpc: &mut Rpc, cx: &mut Cx) {
        if stopped {
            self.stop_texts(thread, cx);
        } else {
            self.forget_texts(thread, cx);
        }
        self.end_plan(thread);
        let turn = self.origin(thread);
        let (mut commands, mut agents) = (BTreeSet::new(), vec![]);
        for (key, row) in &mut self.rows {
            let agent = row.tool.kind == ToolKind::Agent;
            // A stop also ends the calls that an earlier turn left running, and Codex does not say so.
            let ends = match row.phase {
                Phase::Turn => true,
                Phase::After => !row.outlives(stopped),
                _ => false,
            };
            if kill && row.turn == turn && matches!(row.phase, Phase::Turn | Phase::After) {
                row.phase = Phase::Killed;
                row.stop(*key, cx);
                if agent {
                    rpc.call("turn/interrupt", json!({"threadId":row.id,"turnId":""}), cx);
                    agents.push(row.id.clone());
                }
            } else if row.thread != thread || !ends {
                continue;
            } else if row.outlives(stopped) {
                row.phase = Phase::After;
            } else {
                row.phase = Phase::Missing;
                row.stop(*key, cx);
            }
            if row.is_command() {
                commands.insert(row.thread.clone());
            }
        }
        for agent in agents {
            self.stop_texts(&agent, cx);
        }
        for thread in commands {
            let params = json!({"threadId":thread});
            let method = "thread/backgroundTerminals/list";
            rpc.ask(Sent::Commands(thread), method, params, cx);
        }
        self.tell_background(cx);
    }

    /// Codex can forget to say that a command ended, and it runs on until somebody asks for its end.
    pub fn commands(&mut self, thread: &str, result: &Value, rpc: &mut Rpc, cx: &mut Cx) {
        if !result["data"].is_array() || !result["nextCursor"].is_null() {
            return;
        }
        let running = list(&result["data"]);
        let rows = self.rows.iter_mut();
        for (key, row) in rows.filter(|(_, row)| row.thread == thread && row.is_command()) {
            let command = running.iter().find(|c| string(c, "itemId") == row.id);
            match (row.phase, command) {
                (Phase::Killed, Some(command)) => {
                    let params = json!({"threadId":thread,"processId":command["processId"]});
                    rpc.call("thread/backgroundTerminals/terminate", params, cx);
                }
                (Phase::After, None) => {
                    row.phase = Phase::Missing;
                    row.stop(*key, cx);
                }
                _ => {}
            }
        }
        self.tell_background(cx);
    }

    /// An agent can close one that it has. What that one left running goes with it, and Codex does not always say so.
    pub fn closed(&mut self, thread: &str, cx: &mut Cx) {
        let rows = self.rows.iter_mut().filter(|(_, row)| row.thread == thread);
        for (key, row) in rows.filter(|(_, row)| row.phase == Phase::After) {
            row.phase = Phase::Missing;
            row.stop(*key, cx);
        }
        self.tell_background(cx);
    }
}
