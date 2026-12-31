//! The session of a Codex that somebody else runs, as the file that it writes. In there an item has the fields of the
//! `app-server`, written another way.

use crate::{
    agents::on_model,
    items::Items,
    list, nonempty, string,
    tools::{self, Shown},
};
use bc_engine::{Cx, Event, Key, Reader, frame, rows};
use bc_proto::{Content, Failure, Format, Notice, Outcome, Status, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::PathBuf;

pub(crate) const MAIN: &str = "main";

#[derive(Serialize, Deserialize)]
pub(crate) struct Rollout {
    items: Items,
    model: String,
    effort: String,
    /// The calls of the agent whose rows are still theirs. An item says what one did, but only at its end.
    calls: Vec<Call>,
    #[serde(default)]
    legacy: bool,
    #[serde(default)]
    interactive: bool,
}

#[derive(Serialize, Deserialize)]
struct Call {
    /// Whoever gives its result: its own id, or after a while the cell that it runs in.
    id: String,
    row: Key,
}

impl Rollout {
    pub fn new(paths: rows::Paths) -> Self {
        let mut items = Items::new(paths);
        items.main = MAIN.into();
        Self {
            items,
            model: String::new(),
            effort: String::new(),
            calls: vec![],
            legacy: false,
            interactive: false,
        }
    }

    pub(crate) fn history(&mut self, meta: &Value) {
        self.legacy = meta["history_mode"] != "paginated";
        self.interactive = true;
    }

    pub(crate) fn record(&mut self, row: &Value, cx: &mut Cx) {
        let what = &row["payload"];
        match string(row, "type") {
            "session_meta" => {
                if let Some(cwd) = nonempty(&what["cwd"]) {
                    self.items.paths.cwd = PathBuf::from(cwd);
                }
            }
            "turn_context" => {
                self.model = string(what, "model").into();
                self.effort = string(what, "effort").into();
            }
            "event_msg" => self.event(what, cx),
            "response_item" => self.response(what, cx),
            _ => {}
        }
    }

    fn event(&mut self, event: &Value, cx: &mut Cx) {
        match string(event, "type") {
            "task_started" => {
                if !std::mem::replace(&mut self.items.open, true) {
                    cx.events.push(Event::TurnStarted { by_agent: false });
                }
            }
            "user_message" | "agent_message" | "agent_reasoning" if self.legacy => {
                let content = match string(event, "type") {
                    "user_message" => nonempty(&event["message"]).map(|s| Content::User(s.into())),
                    "agent_message" => nonempty(&event["message"]).map(|s| Content::Text(s.into())),
                    _ => nonempty(&event["text"]).map(|s| Content::Thinking(s.into())),
                };
                if let Some(content) = content {
                    cx.events.push(Event::Item {
                        key: self.items.key(),
                        parent: None,
                        status: Status::Done,
                        content,
                        parts: None,
                    });
                }
            }
            "web_search_end" if self.legacy => {
                let search = json!({
                    "type":"WebSearch", "id":event["call_id"],
                    "query":event["query"], "action":event["action"]
                });
                self.items.item(MAIN, &translated(&search), true, cx);
            }
            "item_completed" => self.item(&event["item"], cx),
            "task_complete" => {
                let error = &event["error"];
                let words = nonempty(&error["message"]).or(nonempty(error));
                self.close(
                    match words {
                        None => Outcome::Completed,
                        Some(message) => Outcome::Failed(Failure::Agent {
                            message: message.into(),
                        }),
                    },
                    cx,
                );
            }
            "turn_aborted" => self.close(Outcome::Stopped, cx),
            _ => {}
        }
    }

    fn item(&mut self, item: &Value, cx: &mut Cx) {
        match string(item, "type") {
            "UserMessage" => {
                let text = texts(&item["content"]);
                if !text.trim().is_empty() {
                    cx.events.push(Event::Item {
                        key: self.items.key(),
                        parent: None,
                        status: Status::Done,
                        content: Content::User(text.into()),
                        parts: None,
                    });
                }
            }
            "ContextCompaction" => {
                let notice = Notice::Compacted {
                    before: None,
                    after: None,
                };
                self.items.notice(notice, cx);
            }
            kind => {
                let item = translated(item);
                let id = string(&item, "id");
                let call_id = nonempty(&item["callId"]);
                let at = self
                    .calls
                    .iter()
                    .position(|c| c.id == call_id.unwrap_or(id));
                // Older command items have an independent id and no call_id.
                let single =
                    call_id.is_none() && kind == "CommandExecution" && self.calls.len() == 1;
                if !id.is_empty()
                    && let Some(at) = at.or(single.then_some(0))
                {
                    let call = self.calls.remove(at);
                    if let Some(row) = self.items.rows.get_mut(&call.row) {
                        row.id = id.into();
                    }
                }
                let begins = item["type"] == "subAgentActivity";
                if begins
                    && matches!(
                        string(&item, "kind"),
                        "completed" | "failed" | "interrupted"
                    )
                {
                    self.items.finish_agent(
                        string(&item, "agentThreadId"),
                        &json!({"status":item["kind"]}),
                        cx,
                    );
                    return;
                }
                self.items.item(MAIN, &item, !begins, cx);
            }
        }
    }

    /// What the agent calls, and what it gets back.
    fn response(&mut self, item: &Value, cx: &mut Cx) {
        let id = string(item, "call_id");
        match string(item, "type") {
            "custom_tool_call" => self.call(id, &command(string(item, "input")), cx),
            "function_call" => {
                let args = frame(string(item, "arguments").as_bytes()).unwrap_or_default();
                if let Some(cell) = nonempty(&args["cell_id"]) {
                    let mut calls = self.calls.iter_mut();
                    if let Some(call) = calls.find(|call| call.id == cell) {
                        call.id = id.into();
                    }
                } else if let Some(command) = nonempty(&args["cmd"]).or(nonempty(&args["command"]))
                {
                    self.call(id, command, cx);
                } else if self.legacy
                    && let Some(name) = nonempty(&item["name"])
                {
                    let tool = tools::tool(name, ToolKind::Other, name, "");
                    self.begin(id, tool, cx);
                }
            }
            "custom_tool_call_output" | "function_call_output" => {
                let output = &item["output"];
                let first = list(output).first().map(|part| string(part, "text"));
                let output = output.as_str().or(first).unwrap_or_default();
                let Some(at) = self.calls.iter().position(|call| call.id == id) else {
                    return;
                };
                let line = output.lines().next().unwrap_or_default();
                if let Some(cell) = line.strip_prefix("Script running with cell ID ") {
                    self.calls[at].id = cell.trim().into();
                } else {
                    let call = self.calls.remove(at);
                    // Legacy sessions have no completed item to replace this call.
                    if self.legacy {
                        if let Some(row) = self.items.rows.get(&call.row) {
                            let mut parts = vec![];
                            rows::add(&mut parts, Format::Output, output.into());
                            let shown = Shown {
                                tool: row.tool.clone(),
                                parts,
                                status: if item["status"] == "failed" {
                                    Status::Failed
                                } else {
                                    Status::Done
                                },
                            };
                            self.items.finish(call.row, shown, cx);
                        }
                    } else {
                        self.items.rows.remove(&call.row);
                        cx.events.push(Event::Removed(call.row));
                        self.items.tell_background(cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, id: &str, command: &str, cx: &mut Cx) {
        let tool = tools::tool("exec", ToolKind::Command, "Run", command);
        self.begin(id, tool, cx);
    }

    fn begin(&mut self, id: &str, tool: bc_proto::Tool, cx: &mut Cx) {
        if id.is_empty() {
            return;
        }
        let shown = Shown {
            tool,
            parts: vec![],
            status: Status::Running,
        };
        let row = self.items.tool(MAIN, id, None, shown, cx);
        self.calls
            .extend(row.map(|row| Call { id: id.into(), row }));
    }

    fn close(&mut self, outcome: Outcome, cx: &mut Cx) {
        if self.interactive {
            for row in self.items.rows.values_mut() {
                row.phase = crate::running::Phase::After;
            }
            self.items.tell_background(cx);
            if std::mem::take(&mut self.items.open) {
                cx.events.push(Event::TurnEnded(outcome));
            }
            return;
        }
        self.calls.clear();
        self.items.close(outcome, cx);
        self.items.tell_background(cx);
    }
}

impl Reader for Rollout {
    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        #[derive(Deserialize)]
        struct Head {
            r#type: String,
        }
        let head = serde_json::from_slice::<Head>(line);
        let kind = head.map(|head| head.r#type).unwrap_or_default();
        if !matches!(
            &*kind,
            "session_meta" | "turn_context" | "event_msg" | "response_item"
        ) {
            return;
        }
        if let Some(row) = frame(line) {
            self.record(&row, cx);
        }
    }

    fn end(&mut self, cx: &mut Cx) {
        self.interactive = false;
        self.close(Outcome::Stopped, cx);
    }

    fn model(&self) -> String {
        rows::line(&on_model(&self.model, &self.effort))
    }

    fn save(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }
}

pub(crate) fn texts(content: &Value) -> String {
    let texts = list(content)
        .iter()
        .filter_map(|part| part["text"].as_str());
    texts.collect::<Vec<_>>().join("\n")
}

/// `exit_code` as `exitCode`, and `CommandExecution` as `commandExecution`.
fn camel(name: &str) -> String {
    let mut words = name.split('_');
    let first = words.next().unwrap_or_default();
    let mut letters = first.chars();
    let mut name: String = letters
        .next()
        .map(|c| c.to_ascii_lowercase())
        .into_iter()
        .collect();
    name.push_str(letters.as_str());
    for word in words {
        let mut letters = word.chars();
        name.extend(letters.next().map(|c| c.to_ascii_uppercase()));
        name.push_str(letters.as_str());
    }
    name
}

fn renamed(object: &Value) -> Map<String, Value> {
    let fields = object.as_object().into_iter().flatten();
    fields
        .map(|(name, value)| (camel(name), value.clone()))
        .collect()
}

/// Whose names are values here.
fn rename(fields: &mut Map<String, Value>, field: &str) {
    if let Some(Value::String(name)) = fields.get_mut(field) {
        *name = camel(name);
    }
}

/// An item of the file as the `app-server` would send it.
fn translated(item: &Value) -> Value {
    let mut new = renamed(item);
    if item["type"] == "Extension" {
        new.insert("type".into(), item["kind"].clone());
    }
    rename(&mut new, "type");
    match string(item, "type") {
        "AgentMessage" => {
            new.insert("text".into(), texts(&item["content"]).into());
        }
        "Reasoning" => {
            new.insert("summary".into(), item["summary_text"].clone());
        }
        "CommandExecution" => {
            let words = list(&item["command"]).iter().filter_map(Value::as_str);
            let command = shlex::try_join(words).unwrap_or_default();
            new.insert("command".into(), command.into());
            let actions = list(&item["parsed_cmd"]).iter().map(|action| {
                let mut action = renamed(action);
                rename(&mut action, "type");
                Value::Object(action)
            });
            new.insert("commandActions".into(), actions.collect());
        }
        "FileChange" => {
            let changes = item["changes"].as_object().into_iter().flatten();
            let changes = changes.map(|(path, change)| {
                let diff = nonempty(&change["unified_diff"]).unwrap_or(string(change, "content"));
                json!({"path": path, "kind": change, "diff": diff})
            });
            new.insert("changes".into(), changes.collect());
        }
        "ImageView" => {
            let path = string(item, "path");
            new.insert("path".into(), local(path).into());
        }
        "CollabAgentToolCall" => rename(&mut new, "tool"),
        "Extension" | "WebSearch" => {
            let mut action = renamed(&item["action"]);
            rename(&mut action, "type");
            new.insert("action".into(), Value::Object(action));
        }
        _ => {}
    }
    Value::Object(new)
}

/// The path in a `file` URL.
fn local(url: &str) -> String {
    let Some(path) = url.strip_prefix("file://") else {
        return url.into();
    };
    let mut bytes = vec![];
    let mut rest = path.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        let code = after.get(..2).filter(|_| byte == b'%');
        let code = code.and_then(|code| std::str::from_utf8(code).ok());
        if let Some(code) = code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            bytes.push(code);
            rest = &after[2..];
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The first command in a script that runs some, else the script.
fn command(script: &str) -> String {
    let after = script.split_once("cmd:").or(script.split_once("\"cmd\":"));
    let mut letters = after.map_or("", |(_, after)| after.trim_start()).chars();
    let Some(quote @ ('"' | '\'' | '`')) = letters.next() else {
        return script.into();
    };
    let mut command = String::new();
    while let Some(letter) = letters.next().filter(|letter| *letter != quote) {
        command.push(match letter {
            '\\' => match letters.next() {
                Some('n') => '\n',
                Some(other) => other,
                None => break,
            },
            letter => letter,
        });
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_is_named_after_its_first_command() {
        for (script, name) in [
            (
                r#"text(await tools.exec_command({cmd:"cat \"a b\"",x:1}))"#,
                r#"cat "a b""#,
            ),
            (r#"await tools.exec_command({"cmd":"ls\npwd"})"#, "ls\npwd"),
            ("run({cmd: `git status\nls`, cwd})", "git status\nls"),
            ("run({cmd: lines.join(' ')})", "run({cmd: lines.join(' ')})"),
            ("text(1)", "text(1)"),
            ("run({cmd:'open", "open"),
        ] {
            assert_eq!(command(script), name);
        }
    }

    #[test]
    fn a_url_of_a_file_is_a_path() {
        for (url, path) in [
            ("file:///a/b.png", "/a/b.png"),
            ("file:///a%20%C3%A7/100%", "/a \u{e7}/100%"),
            ("/plain/a%20b", "/plain/a%20b"),
        ] {
            assert_eq!(local(url), path);
        }
    }
}
