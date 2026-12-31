use crate::{
    agents::{Agent, GROK_HIDDEN},
    calls::Calls,
    list, nonempty, past, string,
    words::{Kind, Words},
};
use bc_engine::{Cx, Event, Key, rows::Paths};
use bc_proto::{Content, Outcome, Status};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io;

use super::INVALID;

#[derive(Serialize, Deserialize)]
pub(super) struct Transcript {
    pub paths: Paths,
    calls: Calls,
    words: Words,
    last: u64,
    pub running: bool,
    answered: bool,
    #[serde(default)]
    pub(super) gemini: Option<(String, Key, String)>,
    #[serde(default)]
    completed: HashSet<String>,
}

fn text(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.into();
    }
    list(value)
        .iter()
        .map(|part| string(part, "text"))
        .collect()
}

fn args(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| value.clone())
}

impl Transcript {
    pub fn new(agent: &'static Agent, paths: Paths) -> Self {
        Self {
            paths,
            calls: Calls::new(agent),
            words: Words::default(),
            last: 0,
            running: false,
            answered: false,
            gemini: None,
            completed: HashSet::new(),
        }
    }

    fn begin(&mut self, by_agent: bool, cx: &mut Cx) {
        if !std::mem::replace(&mut self.running, true) {
            cx.events.push(Event::TurnStarted { by_agent });
        }
    }

    pub fn end(&mut self, done: bool, cx: &mut Cx) {
        if !std::mem::take(&mut self.running) {
            return;
        }
        self.words
            .close(if done { Status::Done } else { Status::Stopped }, cx);
        self.calls.end_turn(&self.paths, &mut self.last, cx);
        self.answered = false;
        self.completed.clear();
        cx.events.push(Event::TurnEnded(if done {
            Outcome::Completed
        } else {
            Outcome::Stopped
        }));
    }

    pub fn settle(&mut self, cx: &mut Cx) {
        if self.answered && !self.calls.any() {
            self.end(true, cx);
        }
    }

    pub fn finish(&mut self, clean: bool, cx: &mut Cx) {
        self.end(clean && self.answered && !self.calls.any(), cx);
        self.calls.stop(cx);
    }

    pub fn user(&mut self, text: String, cx: &mut Cx) {
        if text.trim().is_empty() {
            return;
        }
        self.end(self.answered && !self.calls.any(), cx);
        self.gemini = None;
        self.begin(false, cx);
        cx.events.push(Event::Item {
            key: Key::after(&mut self.last),
            parent: None,
            status: Status::Done,
            content: Content::User(text.into()),
            parts: None,
        });
    }

    pub fn answer(&mut self, text: &str, cx: &mut Cx) {
        self.answer_at(text, None, cx);
    }

    pub fn answer_at(&mut self, text: &str, key: Option<Key>, cx: &mut Cx) -> Option<Key> {
        if text.trim().is_empty() {
            return None;
        }
        self.begin(true, cx);
        self.answered = true;
        let key = key.unwrap_or_else(|| Key::after(&mut self.last));
        cx.events.push(Event::Item {
            key,
            parent: None,
            status: Status::Done,
            content: Content::Text(text.into()),
            parts: None,
        });
        Some(key)
    }

    fn update(&mut self, call: &Value, new: bool, cx: &mut Cx) {
        let Some(id) = nonempty(&call["toolCallId"]) else {
            return;
        };
        if self.completed.contains(id) {
            return;
        }
        if new && self.calls.begin(call) {
            self.begin(true, cx);
            self.answered = false;
            self.words.close(Status::Done, cx);
        }
        self.calls
            .update(call, false, &self.paths, &mut self.last, cx);
        if matches!(string(call, "status"), "completed" | "failed") {
            self.completed.insert(id.into());
        }
    }

    pub fn call(&mut self, id: &str, name: &str, input: &Value, cx: &mut Cx) {
        let input = args(input);
        let kind = if input["command"].is_string() || input["CommandLine"].is_string() {
            "execute"
        } else {
            "other"
        };
        self.update(
            &json!({"toolCallId":id,"name":name,"title":name,"kind":kind,
            "rawInput":input, "status":"in_progress"}),
            true,
            cx,
        );
    }

    pub fn result(&mut self, id: &str, output: &str, failed: bool, cx: &mut Cx) {
        let status = if failed { "failed" } else { "completed" };
        self.update(
            &json!({"toolCallId":id,"status":status,
            "content":[{"type":"content","content":{"type":"text","text":output}}]}),
            false,
            cx,
        );
    }

    pub fn grok(&mut self, id: &str, row: &Value, cx: &mut Cx) -> io::Result<()> {
        let p = &row["params"];
        if p["sessionId"] != id {
            return Err(INVALID.into());
        }
        let u = &p["update"];
        let kind = string(u, "sessionUpdate");
        if u.pointer(GROK_HIDDEN) == Some(&Value::Bool(true))
            && !matches!(
                kind,
                "task_completed" | "subagent_finished" | "turn_completed"
            )
        {
            return Ok(());
        }
        let content = string(&u["content"], "text");
        match (string(row, "method"), kind) {
            ("session/update", "user_message_chunk") => self.user(content.into(), cx),
            ("session/update", kind @ ("agent_message_chunk" | "agent_thought_chunk"))
                if !content.is_empty() =>
            {
                self.begin(true, cx);
                self.answered = kind == "agent_message_chunk";
                let kind = if self.answered {
                    Kind::Text
                } else {
                    Kind::Thinking
                };
                self.words
                    .chunk(kind, string(u, "messageId"), content, &mut self.last, cx);
            }
            ("session/update", "tool_call") => self.update(u, true, cx),
            ("session/update", "tool_call_update") => self.update(u, false, cx),
            ("_x.ai/session/update" | "_x.ai/session_notification", "turn_completed") => {
                self.end(u["stop_reason"] == "end_turn", cx)
            }
            (_, kind @ ("task_completed" | "subagent_finished")) => {
                let name = if kind == "task_completed" {
                    &u["task_snapshot"]["task_id"]
                } else {
                    &u["subagent_id"]
                };
                if let Some(name) = nonempty(name) {
                    self.calls.over(name, u, &self.paths, &mut self.last, cx);
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn kimi(&mut self, row: &Value, cx: &mut Cx) {
        if row["agentId"].as_str().is_some_and(|a| a != "main") {
            return;
        }
        match string(row, "type") {
            "turn.prompt" if row["origin"]["kind"] == "user" => self.user(text(&row["input"]), cx),
            "prompt.steered" => self.user(text(&row["content"]), cx),
            "context.append_loop_event" => {
                let e = &row["event"];
                let id = string(e, "toolCallId");
                match string(e, "type") {
                    "content.part" if e["part"]["type"] == "text" => {
                        self.answer(string(&e["part"], "text"), cx)
                    }
                    "tool.call" => self.call(id, string(e, "name"), &e["args"], cx),
                    "tool.result" => self.result(
                        id,
                        &text(&e["result"]["output"]),
                        e["result"]["isError"] == true,
                        cx,
                    ),
                    _ => {}
                }
            }
            "turn.ended" => self.end(row["reason"] == "completed", cx),
            _ => {}
        }
    }

    pub fn muse(&mut self, id: &str, row: &Value, cx: &mut Cx) -> io::Result<()> {
        if row["stream"]["id"].as_str().is_some_and(|s| s != id) {
            return Err(INVALID.into());
        }
        let p = &row["payload"];
        match string(row, "payload_type") {
            "runtime.user_intent.accepted"
                if p["semantic_kind"]["kind"] == "chat" && p["source_session_id"] == id =>
            {
                self.user(text(&p["refill_blocks"]), cx);
            }
            "runtime.session" if p["kind"] == "run" => {
                if row["stream"]["id"] != id {
                    return Err(INVALID.into());
                }
                let e = &p["event"];
                match string(e, "kind") {
                    "assistant_message_committed" => self.answer(string(e, "text"), cx),
                    "assistant_tool_calls_committed" => {
                        for tool in list(&e["tool_calls"]) {
                            self.call(
                                string(tool, "call_id"),
                                string(tool, "name"),
                                &tool["args"],
                                cx,
                            );
                        }
                    }
                    "tool_result_batch_committed" => {
                        for result in list(&e["results"]) {
                            self.result(
                                string(result, "tool_call_id"),
                                string(result, "text"),
                                false,
                                cx,
                            );
                        }
                    }
                    "terminal" => self.end(e["terminal"] == "completed", cx),
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn gemini(&mut self, id: &str, row: &Value, cx: &mut Cx) -> io::Result<()> {
        if row["sessionId"].as_str().is_some_and(|s| s != id)
            || row["kind"].as_str().is_some_and(|k| k != "main")
            || !row["$set"]["messages"].is_null()
            || !row["$set"]["sessionId"].is_null()
        {
            return Err(INVALID.into());
        }
        if let Some(prompt) = past::typed(row) {
            self.user(prompt, cx);
        } else if row["type"] == "gemini" {
            // Gemini repeats the entire answer with each tool status change.
            let message = nonempty(&row["id"]).ok_or(INVALID)?;
            let text = text(&row["content"]);
            if !row["toolCalls"].is_null() && !row["toolCalls"].is_array() {
                return Err(INVALID.into());
            }
            self.answered = !text.trim().is_empty() && list(&row["toolCalls"]).is_empty();
            if !text.trim().is_empty() {
                let key = match &self.gemini {
                    Some((prev, key, old)) if prev == message => (old != &text).then_some(*key),
                    _ => Some(Key::after(&mut self.last)),
                };
                if let Some(key) = key {
                    self.begin(true, cx);
                    self.gemini = Some((message.into(), key, text.clone()));
                    cx.events.push(Event::Item {
                        key,
                        parent: None,
                        status: Status::Done,
                        content: Content::Text(text),
                        parts: None,
                    });
                }
            }
            for tool in list(&row["toolCalls"]) {
                let id = string(tool, "id");
                self.call(id, string(tool, "name"), &tool["args"], cx);
                let status = string(tool, "status");
                if matches!(status, "success" | "error" | "cancelled" | "canceled") {
                    let output: String = list(&tool["result"])
                        .iter()
                        .map(|part| string(&part["functionResponse"]["response"], "output"))
                        .collect();
                    self.result(id, &output, status != "success", cx);
                }
            }
        }
        Ok(())
    }
}
