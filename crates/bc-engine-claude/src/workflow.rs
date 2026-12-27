use crate::{list, nonempty, string, tools};
use bc_engine::{Cx, Event, Key, NewPart, rows};
use bc_proto::{Content, Format, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// The agents of a workflow. Claude says how far they are, and nothing of what they do.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Workflow {
    agents: BTreeMap<u64, Agent>,
}

#[derive(Serialize, Deserialize)]
struct Agent {
    key: Key,
    status: Status,
    tool: Tool,
    parts: Vec<NewPart>,
    calls: u32,
    line: String,
}

impl Agent {
    fn read(key: Key, agent: &Value) -> Self {
        let status = match string(agent, "state") {
            "done" => Status::Done,
            "error" if agent["endedWithRun"] == "stopped" => Status::Stopped,
            "error" => Status::Failed,
            _ => Status::Running,
        };
        let calls = calls(&agent["toolCalls"]);
        let sort = [&agent["phaseTitle"], &agent["agentType"]];
        let sort: Vec<_> = sort.into_iter().filter_map(nonempty).collect();
        // Both are cut by Claude, which marks that with an ellipsis.
        let mut parts = vec![];
        rows::add(
            &mut parts,
            Format::Markdown,
            string(agent, "promptPreview").into(),
        );
        match status {
            Status::Done => {
                let report = string(agent, "resultPreview").into();
                rows::add(&mut parts, Format::Markdown, report);
            }
            Status::Failed => rows::add(&mut parts, Format::Plain, string(agent, "error").into()),
            Status::Running | Status::Stopped => {}
        }
        Self {
            key,
            status,
            tool: Tool {
                name: "Agent".into(),
                kind: ToolKind::Agent,
                label: rows::agent_label(string(agent, "label")),
                detail: tools::on_model(&rows::line(&sort.join(", ")), string(agent, "model")),
                note: match status {
                    Status::Failed => "failed".into(),
                    _ => String::new(),
                },
                changed: None,
                outside: None,
            },
            parts,
            calls,
            line: if status == Status::Running && nonempty(&agent["agentId"]).is_none() {
                "Waiting to start".into()
            } else {
                let last = string(agent, "lastToolName");
                rows::line(&rows::with_detail(
                    last,
                    string(agent, "lastToolSummary"),
                    ": ",
                ))
            },
        }
    }

    fn progress(&self, cx: &mut Cx) {
        cx.events.push(Event::Progress {
            key: self.key,
            calls: self.calls,
            line: self.line.clone(),
        });
    }

    fn show(&self, workflow: Key, parts: Option<Vec<NewPart>>, cx: &mut Cx) {
        cx.events.push(Event::Item {
            key: self.key,
            parent: Some(workflow),
            status: self.status,
            content: Content::Tool(self.tool.clone()),
            parts,
        });
    }
}

fn calls(count: &Value) -> u32 {
    u32::try_from(count.as_u64().unwrap_or_default()).unwrap_or(u32::MAX)
}

impl Workflow {
    /// `frame` has all of them, or only how many calls some have made.
    pub fn progress(
        &mut self,
        workflow: Key,
        frame: &Value,
        mut key: impl FnMut() -> Key,
        cx: &mut Cx,
    ) {
        for agent in list(&frame["workflow_progress"]) {
            let Some(index) = agent["index"].as_u64() else {
                continue;
            };
            if agent["type"] != "workflow_agent" {
                continue;
            }
            let old = self.agents.get(&index);
            let new = Agent::read(old.map_or_else(&mut key, |old| old.key), agent);
            if old.is_none_or(|old| {
                (old.status, &old.tool, &old.parts) != (new.status, &new.tool, &new.parts)
            }) {
                new.show(workflow, Some(new.parts.clone()), cx);
            }
            if (old.map_or((0, ""), |old| (old.calls, &old.line))) != (new.calls, &new.line) {
                new.progress(cx);
            }
            self.agents.insert(index, new);
        }
        for count in list(&frame["workflow_agent_tool_calls"]) {
            if let Some(agent) = (count["index"].as_u64()).and_then(|i| self.agents.get_mut(&i))
                && agent.calls != calls(&count["toolCalls"])
            {
                agent.calls = calls(&count["toolCalls"]);
                agent.progress(cx);
            }
        }
    }

    /// None of them outlives it.
    pub fn end(&mut self, workflow: Key, cx: &mut Cx) {
        for agent in self.agents.values_mut() {
            if agent.status == Status::Running {
                agent.status = Status::Stopped;
                agent.show(workflow, None, cx);
            }
        }
    }
}
