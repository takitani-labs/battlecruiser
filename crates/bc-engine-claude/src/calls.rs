use crate::{list, nonempty, result, string, tools};
use bc_engine::{
    Cx, Event, Key, NewPart,
    rows::{self, Paths},
};
use bc_proto::{Content, Format, Status, Tool, ToolKind};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Calls {
    // A child can arrive long after its parent's result.
    ids: HashMap<String, Key>,
    calls: BTreeMap<Key, Call>,
    tasks: HashSet<String>,
    descriptions: Vec<String>,
}

struct Call {
    parent: Option<Key>,
    tool: Tool,
    parts: Vec<NewPart>,
    agent_type: String,
    task: Option<String>,
    phase: Phase,
}

#[derive(PartialEq)]
enum Phase {
    Foreground,
    Background,
    // Disappearance stops the row, but a later notification can still correct it.
    Missing,
}

impl Calls {
    pub fn key(&self, id: &Value) -> Option<Key> {
        self.ids.get(id.as_str()?).copied()
    }

    pub fn start(
        &mut self,
        id: String,
        key: Key,
        parent: Option<Key>,
        block: &Value,
        paths: &Paths,
        cx: &mut Cx,
    ) {
        let input = &block["input"];
        let tool = tools::row(string(block, "name"), input, paths);
        let parts = tools::input_parts(&tool, input);
        let call = Call {
            agent_type: if tool.kind == ToolKind::Agent {
                tool.detail.clone()
            } else {
                String::new()
            },
            tool,
            parts,
            parent,
            task: None,
            phase: Phase::Foreground,
        };
        call.show(key, Status::Running, Some(call.parts.clone()), cx);
        self.ids.insert(id, key);
        self.calls.insert(key, call);
    }

    pub fn results(&mut self, frame: &Value, content: &[Value], cx: &mut Cx) {
        let results = content
            .iter()
            .filter(|block| block["type"] == "tool_result");
        let data = if results.clone().count() == 1 {
            &frame["tool_use_result"]
        } else {
            &Value::Null
        };
        for block in results {
            let id = &block["tool_use_id"];
            let Some(key) = self.key(id) else { continue };
            let Some(call) = self
                .calls
                .get_mut(&key)
                .filter(|c| c.phase == Phase::Foreground)
            else {
                continue;
            };
            let meta = list(&frame["tool_result_meta"])
                .iter()
                .find(|m| m["id"] == *id)
                .unwrap_or(&Value::Null);
            let status = result::finish(&mut call.tool, &mut call.parts, block, data, meta);
            if status == Status::Done
                && call.task.as_ref().is_some_and(|id| self.tasks.contains(id))
            {
                call.phase = Phase::Background;
                let parts = if call.tool.kind == ToolKind::Agent {
                    None
                } else {
                    call.tool.note = "background".into();
                    Some(std::mem::take(&mut call.parts))
                };
                call.show(key, Status::Running, parts, cx);
            } else {
                call.restore_detail();
                let parts = std::mem::take(&mut call.parts);
                call.show(key, status, Some(parts), cx);
                self.calls.remove(&key);
            }
        }
    }

    pub fn background(&mut self, tasks: &Value, cx: &mut Cx) {
        let Some(tasks) = tasks.as_array() else {
            return;
        };
        let mut ids = HashSet::new();
        let mut descriptions = Vec::new();
        for task in tasks {
            let Some(id) = nonempty(&task["task_id"]) else {
                return;
            };
            ids.insert(id.to_owned());
            if task["ambient"] != true {
                let Some(description) = task["description"].as_str() else {
                    return;
                };
                descriptions.push(description.into());
            }
        }
        self.tasks = ids;
        let mut missing = HashSet::new();
        for (&key, call) in &mut self.calls {
            if call.phase == Phase::Background
                && call
                    .task
                    .as_ref()
                    .is_some_and(|id| !self.tasks.contains(id))
            {
                call.phase = Phase::Missing;
                call.stop(key, cx);
                missing.insert(key);
            }
        }
        if !missing.is_empty() {
            self.stop_children(missing, cx);
        }
        if descriptions != self.descriptions {
            self.descriptions.clone_from(&descriptions);
            cx.events.push(Event::Background(descriptions));
        }
    }

    pub fn task(&mut self, frame: &Value, cx: &mut Cx) {
        let Some(task) = nonempty(&frame["task_id"]) else {
            return;
        };
        let Some(key) = self.key(&frame["tool_use_id"]).or_else(|| {
            self.calls
                .iter()
                .rfind(|(_, call)| call.task.as_deref() == Some(task))
                .map(|(key, _)| *key)
        }) else {
            return;
        };
        let Some(call) = self.calls.get_mut(&key) else {
            return;
        };
        match string(frame, "subtype") {
            "task_started" => {
                call.task = Some(task.into());
                if call.tool.name == "Workflow"
                    && let Some(name) = nonempty(&frame["workflow_name"])
                {
                    call.tool.detail = rows::line(name);
                    call.show(key, Status::Running, None, cx);
                }
            }
            "task_progress"
                if call.phase != Phase::Missing && call.tool.kind == ToolKind::Agent =>
            {
                let detail = rows::line(string(frame, "description"));
                if !detail.is_empty() && detail != call.tool.detail {
                    call.tool.detail = detail;
                    call.show(key, Status::Running, None, cx);
                }
            }
            "task_notification"
                if call.phase != Phase::Foreground && call.task.as_deref() == Some(task) =>
            {
                let Some(status) = nonempty(&frame["status"]) else {
                    return;
                };
                let status = match status {
                    "completed" => Status::Done,
                    "failed" => Status::Failed,
                    _ => Status::Stopped,
                };
                call.notify(key, status, frame, cx);
                self.calls.remove(&key);
                self.stop_children(HashSet::from([key]), cx);
            }
            _ => {}
        }
    }

    fn stop_children(&mut self, mut ended: HashSet<Key>, cx: &mut Cx) {
        self.calls.retain(|&key, call| {
            if call.phase == Phase::Foreground && call.parent.is_some_and(|p| ended.contains(&p)) {
                call.stop(key, cx);
                ended.insert(key);
                return false;
            }
            true
        });
    }

    pub fn end_turn(&mut self, cx: &mut Cx) {
        let mut background = HashSet::new();
        self.calls.retain(|&key, call| {
            if call.phase == Phase::Missing {
                return true;
            }
            if call.phase == Phase::Background
                || call.parent.is_some_and(|p| background.contains(&p))
            {
                background.insert(key);
                return true;
            }
            call.stop(key, cx);
            false
        });
    }
}

impl Call {
    fn show(&self, key: Key, status: Status, parts: Option<Vec<NewPart>>, cx: &mut Cx) {
        cx.events.push(Event::Item {
            key,
            parent: self.parent,
            status,
            content: Content::Tool(self.tool.clone()),
            parts,
        });
    }

    fn restore_detail(&mut self) {
        if self.tool.kind == ToolKind::Agent {
            self.tool.detail.clone_from(&self.agent_type);
        }
    }

    fn stop(&mut self, key: Key, cx: &mut Cx) {
        self.restore_detail();
        self.tool.note.clear();
        self.show(key, Status::Stopped, None, cx);
    }

    fn notify(&mut self, key: Key, status: Status, frame: &Value, cx: &mut Cx) {
        self.restore_detail();
        let summary = string(frame, "summary");
        let exit = summary
            .rsplit_once("exit code ")
            .and_then(|(_, s)| result::exit_code(s));
        self.tool.note = if let Some(code) = exit.filter(|c| *c != 0) {
            format!("exit {code}")
        } else if status == Status::Failed {
            "failed".into()
        } else {
            String::new()
        };
        let mut parts = None;
        if self.tool.kind == ToolKind::Agent {
            if let Some(n) = frame["usage"]["tool_uses"].as_u64() {
                self.tool.note = rows::call_count(n);
            }
            if frame["summary_is_report"] == true {
                rows::add(&mut self.parts, Format::Markdown, summary.into());
                parts = Some(std::mem::take(&mut self.parts));
            }
        }
        self.show(key, status, parts, cx);
    }
}
