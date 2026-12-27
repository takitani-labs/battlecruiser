//! Tells an old conversation the way Claude Code tells a new one, so that the same code makes its rows.

use crate::{
    past::words::{self, Words},
    protocol::Wire,
    tasks::Tasks,
    texts,
};
use bc_engine::{Cx, Event, Key, list, nonempty, rows::Paths, string};
use bc_proto::{Content, Millis, Notice, Status, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize)]
pub(crate) struct Replay {
    wire: Wire,
    #[serde(skip)]
    cx: Cx,
    #[serde(skip)]
    pub out: VecDeque<(Millis, Event)>,
    /// When the last of the turn happened.
    at: Millis,
    turn: Option<Last>,
    /// A compaction that is not told yet: what it kept, and the command that asked for it, can stand after it.
    compaction: Option<(Millis, Value)>,
    /// How many calls a subagent made, if the file says it.
    calls: HashMap<Key, u32>,
    /// The subagents that say already that nothing of their work is here.
    unread: HashSet<Key>,
    told: bool,
}

/// What the running turn did last.
#[derive(Serialize, Deserialize)]
enum Last {
    Work,
    Answer,
    Error(String),
}

impl Replay {
    pub fn new(paths: Paths) -> Self {
        // Where the session wrote what its commands printed, if that is still where this program would write it.
        let mut tasks = Tasks::new(&vec![]);
        tasks.works_in(&paths.cwd.to_string_lossy(), None);
        Self {
            wire: Wire::new(paths, tasks, String::new()),
            cx: Cx::default(),
            out: VecDeque::new(),
            at: 0,
            turn: None,
            compaction: None,
            calls: HashMap::new(),
            unread: HashSet::new(),
            told: false,
        }
    }

    pub fn row(&mut self, row: Value, beside: bool) {
        let at = millis(&row).unwrap_or(self.at);
        match string(&row, "type") {
            "assistant" => self.agent(row, at),
            "user" => self.user(row, at, beside),
            "system" => self.system(&row, at),
            "attachment" if row["attachment"]["type"] == "queued_command" => {
                let queued = &row["attachment"];
                if queued["isMeta"] != true {
                    self.words(&queued["prompt"], &queued["origin"], at, true);
                }
            }
            _ => {}
        }
    }

    /// Nothing runs any more.
    pub fn over(&mut self) {
        self.close();
        self.compacted(Millis::MAX);
        let nothing = json!([]);
        let next = &mut self.wire.blocks.next;
        self.wire.calls.background(&nothing, next, &mut self.cx);
        self.flush(self.at);
    }

    /// What comes now is not in the file.
    pub fn end(&mut self) {
        self.over();
        if self.told {
            let here = "Continued here from a session of Claude Code. That session is left as it was. \
                If it goes on there before your first message, the agent knows that too, but it is not shown here.";
            self.said(here.into());
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            self.flush(now.map_or(0, |now| now.as_millis() as Millis));
        }
    }

    fn agent(&mut self, mut row: Value, at: Millis) {
        let message = take(&mut row, "message");
        let failed = row["isApiErrorMessage"] == true && row["apiError"] != "media_removed";
        let own = message["model"] == "<synthetic>" && !failed;
        if own && texts(&message["content"]) == "No response requested." {
            return;
        }
        self.compacted(at);
        self.open(true, at);
        if failed {
            self.turn = Some(Last::Error(texts(&message["content"])));
        } else {
            let aborted = row["isAbortedMidStream"] == true;
            let calls = list(&message["content"])
                .last()
                .is_some_and(|block| block["type"] == "tool_use");
            self.turn = Some(match message["stop_reason"].as_str() {
                Some("tool_use" | "pause_turn") => Last::Work,
                None if calls => Last::Work,
                _ if aborted => Last::Work,
                _ => Last::Answer,
            });
            let frame = json!({
                "type": "assistant",
                "message": message,
                "aborted": aborted,
                "is_api_error_message": row["isApiErrorMessage"],
                "api_error": row["apiError"],
            });
            self.wire.frame(&frame, &mut self.cx);
        }
        self.flush(at);
    }

    fn user(&mut self, mut row: Value, at: Millis, beside: bool) {
        let content = take(&mut take(&mut row, "message"), "content");
        if list(&content).iter().any(|b| b["type"] == "tool_result") {
            self.compacted(at);
            self.results(row, content);
            self.flush(at);
        } else if beside || row["isCompactSummary"] == true {
        } else if row["isMeta"] != true {
            self.words(&content, &row["origin"], at, false);
        } else if row["promptSource"] == "system" {
            // What comes now, the agent does by itself.
            self.close();
        }
    }

    fn results(&mut self, mut row: Value, content: Value) {
        let data = take(&mut row, "toolUseResult");
        let call = list(&content)
            .iter()
            .find(|b| b["type"] == "tool_result")
            .map_or(&Value::Null, |block| &block["tool_use_id"]);
        self.started(call, &data, &row["sessionId"]);

        let mut ended = take(&mut row, "toolCallEnded");
        let mut decision = take(&mut row, "permissionDecision");
        match nonempty(&row["toolDenialKind"]) {
            Some("interrupted") if ended.is_null() => ended = "stopped_during_run".into(),
            Some(_) if decision.is_null() => decision = json!({"decision": "reject"}),
            _ => {}
        }
        let meta: Vec<_> = list(&content)
            .iter()
            .map(|block| {
                json!({
                    "id": block["tool_use_id"],
                    "call_ended": ended,
                    "permission_decision": decision,
                })
            })
            .collect();
        let frame = json!({
            "type": "user",
            "message": {"content": content},
            "tool_use_result": data,
            "tool_result_meta": meta,
        });
        self.wire.frame(&frame, &mut self.cx);
        if self.turn.is_some() {
            self.turn = Some(Last::Work);
        }
    }

    /// The stream says what a call started before it has a result, and the file says it only there.
    fn started(&mut self, call: &Value, data: &Value, session: &Value) {
        let launched = data["status"] == "async_launched" || data.get("persistent").is_some();
        let resumed = nonempty(&data["resumedAgentId"]);
        let task = nonempty(&data["backgroundTaskId"])
            .or(resumed)
            .or_else(|| nonempty(&data["agentId"]))
            .or_else(|| nonempty(&data["taskId"]).filter(|_| launched));
        let Some(task) = task else {
            return;
        };
        if launched || resumed.is_some() || !data["backgroundTaskId"].is_null() {
            self.wire.calls.tasks.insert(task.into());
        }
        let skill = data["status"] == "forked";
        let shell = !data["backgroundTaskId"].is_null() || data.get("persistent").is_some();
        let name = format!("/{}", string(data, "commandName"));
        let frame = json!({
            "type": "system",
            "subtype": "task_started",
            "task_id": task,
            "tool_use_id": call,
            "task_type": if skill { "local_agent" } else if shell { "local_bash" } else { "" },
            "session_id": session,
            "description": if skill { &name } else { "" },
            "prompt": if skill { &name } else { "" },
            "subagent_type": data["agentType"],
            "workflow_name": data["workflowName"],
        });
        self.wire.frame(&frame, &mut self.cx);
        self.counted(task, data["totalToolUseCount"].as_u64());
    }

    fn counted(&mut self, task: &str, calls: Option<u64>) {
        let Some(calls) = calls.and_then(|n| u32::try_from(n).ok()) else {
            return;
        };
        if let Some(key) = self.wire.calls.agent(task) {
            let sum = self.calls.entry(key).or_default();
            *sum = sum.saturating_add(calls);
            self.made(key);
        }
    }

    fn made(&mut self, key: Key) {
        self.cx.events.push(Event::Progress {
            key,
            calls: self.calls.get(&key).copied().unwrap_or_default(),
            line: "Its work was not read".into(),
        });
    }

    fn news(&mut self, text: &str) {
        let Some((frame, calls)) = words::news(text) else {
            return;
        };
        let task = string(&frame, "task_id");
        // It may have come back before and gone on since.
        let goes_on = json!({
            "type": "system",
            "subtype": "task_started",
            "task_id": task,
            "tool_use_id": frame["tool_use_id"],
        });
        self.wire.frame(&goes_on, &mut self.cx);
        self.counted(task, calls.map(u64::from));
        self.wire.frame(&frame, &mut self.cx);
        self.wire.calls.tasks.remove(task);
    }

    fn system(&mut self, row: &Value, at: Millis) {
        match string(row, "subtype") {
            "compact_boundary" => {
                self.compacted(Millis::MAX);
                if !self.told {
                    let before = "This conversation began in another session. What was said there is not shown here.";
                    self.said(before.into());
                    self.flush(at);
                }
                let meta = &row["compactMetadata"];
                let frame = json!({
                    "type": "system",
                    "subtype": "compact_boundary",
                    "compact_metadata": {
                        "pre_tokens": meta["preTokens"],
                        "post_tokens": meta["postTokens"],
                    },
                });
                self.compaction = Some((at, frame));
            }
            "local_command" => self.words(&row["content"], &Value::Null, at, false),
            "turn_duration" => {
                self.at = self.at.max(at);
                self.close();
            }
            "informational"
            | "model_fallback"
            | "model_refusal_fallback"
            | "model_refusal_no_fallback" => {
                self.compacted(at);
                // Of a swapped model the stream says no level.
                let level = (row["subtype"] == "informational").then_some(&row["level"]);
                let frame = json!({
                    "type": "system",
                    "subtype": row["subtype"],
                    "content": row["content"],
                    "level": level,
                });
                self.wire.frame(&frame, &mut self.cx);
                self.flush(at);
            }
            _ => {}
        }
    }

    /// Somebody wrote this, or Claude Code did in the person's place. Claude Code puts messages that waited together into
    /// one row, and takes the ones that it reads while it works into the turn.
    fn words(&mut self, content: &Value, origin: &Value, at: Millis, joins: bool) {
        let texts: Vec<_> = match content.as_str() {
            Some(text) => vec![text],
            None => list(content)
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect(),
        };
        let pictures = list(content).iter().filter(|b| b["type"] == "image");
        let mut pictures = pictures.count();
        let mut messages = vec![];
        let mut ran = false;
        for text in texts {
            match Words::read(text, origin) {
                Words::Typed(text) => messages.push(text),
                Words::Ran(text) => {
                    ran = true;
                    messages.push(text);
                }
                Words::Printed(text) => self.printed(text, at),
                Words::Interrupted => {
                    if self.turn.is_some() {
                        self.turn = Some(Last::Work);
                    }
                    self.at = self.at.max(at);
                    self.close();
                }
                Words::News(text) => {
                    if !joins {
                        self.close();
                    }
                    self.news(&text);
                    self.flush(at);
                }
                Words::Foreign => {
                    if !joins {
                        self.close();
                    }
                    pictures = 0;
                }
            }
        }
        messages.retain(|text| !text.trim().is_empty());
        if let Some((_, waited)) = messages.split_last_mut() {
            for text in waited.iter_mut().filter(|text| text.ends_with('\n')) {
                text.pop();
            }
        }
        self.message(messages, pictures, ran, at, joins);
    }

    fn message(
        &mut self,
        messages: Vec<String>,
        pictures: usize,
        ran: bool,
        at: Millis,
        joins: bool,
    ) {
        if messages.is_empty() && pictures == 0 {
            return;
        }
        if !joins {
            self.close();
        }
        let compacts = messages.iter().any(|text| text.starts_with("/compact"));
        if !compacts {
            self.compacted(at);
        }
        self.open(false, at);
        self.turn = Some(if ran { Last::Answer } else { Last::Work });
        for text in messages {
            self.cx.events.push(Event::Item {
                key: Key::after(&mut self.wire.blocks.next),
                parent: None,
                status: Status::Done,
                content: Content::User(text.into()),
                parts: None,
            });
        }
        if compacts {
            self.compacted(Millis::MAX);
        }
        match pictures {
            0 => {}
            1 => self.said("This message had 1 picture. It is not shown here.".into()),
            n => self.said(format!(
                "This message had {n} pictures. They are not shown here."
            )),
        }
        self.flush(at);
    }

    fn printed(&mut self, text: String, at: Millis) {
        // The compaction says that itself.
        if !text.starts_with("Compacted ") {
            self.compacted(at);
            self.said(text);
            self.flush(at);
        }
        if self.turn.is_some() {
            self.turn = Some(Last::Answer);
        }
    }

    fn said(&mut self, text: String) {
        let notice = Notice::Said {
            warning: false,
            text,
        };
        self.wire.blocks.notice(None, notice, &mut self.cx);
    }

    /// Tells a compaction that is older than what comes next.
    fn compacted(&mut self, before: Millis) {
        if let Some((at, frame)) = self.compaction.take_if(|(at, _)| *at <= before) {
            self.wire.frame(&frame, &mut self.cx);
            self.flush(at);
        }
    }

    fn open(&mut self, by_agent: bool, at: Millis) {
        if self.turn.is_none() {
            self.at = at;
            self.wire.start(by_agent, &mut self.cx);
        }
    }

    fn close(&mut self) {
        let frame = match self.turn.take() {
            None => return,
            Some(Last::Answer) => json!({"type": "result", "subtype": "success"}),
            Some(Last::Work) => {
                json!({"type": "result", "subtype": "success", "terminal_reason": "aborted_"})
            }
            Some(Last::Error(text)) => {
                json!({"type": "result", "subtype": "error", "is_error": true, "result": text})
            }
        };
        self.wire.frame(&frame, &mut self.cx);
        self.flush(self.at);
    }

    fn flush(&mut self, at: Millis) {
        if self.turn.is_some() {
            self.at = self.at.max(at);
        }
        for event in std::mem::take(&mut self.cx.events) {
            let over = match &event {
                Event::Item {
                    key,
                    status,
                    content: Content::Tool(tool),
                    ..
                } if tool.kind == ToolKind::Agent && *status != Status::Running => {
                    let ran = !matches!(tool.note.as_str(), "not run" | "denied");
                    ran.then_some(*key)
                }
                _ => None,
            };
            self.out.push_back((at, event));
            self.told = true;
            if let Some(key) = over
                && self.unread.insert(key)
            {
                let notice = Notice::Said {
                    warning: false,
                    text: "What this subagent did is in the old session and was not read.".into(),
                };
                self.wire.blocks.notice(Some(key), notice, &mut self.cx);
                self.made(key);
                let own = std::mem::take(&mut self.cx.events);
                self.out.extend(own.into_iter().map(|event| (at, event)));
            }
        }
    }
}

fn take(value: &mut Value, field: &str) -> Value {
    value.get_mut(field).map(Value::take).unwrap_or_default()
}

fn millis(row: &Value) -> Option<Millis> {
    bc_engine::millis(row["timestamp"].as_str()?)
}
