use crate::{
    failure::{Limits, failure},
    items::Items,
    list, nonempty,
    outside::MAIN,
    protocol::hello,
    string,
};
use bc_engine::{Batch, Cx, Event, Teller, frame, rows::Paths, told};
use bc_proto::{Content, Millis, Notice, Outcome, Status, ToolKind};
use serde_json::{Value, json};
use std::io;

/// Of the error for a method that is not there.
const UNKNOWN: i64 = -32601;
const NOT_READ: &str = "What this subagent did is in the old session and was not read.";

enum Asked {
    Hello,
    Turn,
    /// Of this turn. It can have many megabytes, so they come in parts.
    Items(Value),
}

/// One conversation, turn by turn.
pub(crate) struct Turns {
    id: String,
    login: String,
    items: Items,
    sent: u64,
    asked: Asked,
    /// Of the turn that was asked for, and of the one after it.
    cursor: Value,
    next: Value,
    /// Codex has no parts of a turn in an old file.
    whole: bool,
    at: Millis,
    told: bool,
    cx: Cx,
}

impl Turns {
    pub fn new(paths: Paths, login: String, id: String) -> Self {
        let mut items = Items::new(paths);
        items.main = MAIN.into();
        Self {
            id,
            login,
            items,
            sent: 0,
            asked: Asked::Hello,
            cursor: Value::Null,
            next: Value::Null,
            whole: false,
            at: 0,
            told: false,
            cx: Cx::default(),
        }
    }

    fn ask(&mut self, method: &str, mut params: Value, cursor: Value) {
        self.sent += 1;
        if !cursor.is_null() {
            params["cursor"] = cursor;
        }
        let request = json!({"id":self.sent,"method":method,"params":params});
        self.cx.lines.push(request.to_string());
    }

    fn turn(&mut self) {
        self.asked = Asked::Turn;
        let view = if self.whole { "full" } else { "notLoaded" };
        let params = json!({
            "threadId":self.id,"limit":1,"sortDirection":"asc","itemsView":view,"deferImages":true
        });
        self.ask("thread/turns/list", params, self.cursor.clone());
    }

    fn part(&mut self, turn: Value, cursor: Value) {
        let params = json!({
            "threadId":self.id,"turnId":turn["id"],"limit":100,"deferImages":true
        });
        self.asked = Asked::Items(turn);
        self.ask("thread/items/list", params, cursor);
    }

    /// Whether that was the last of it.
    fn answer(&mut self, mut result: Value, now: Millis, batch: &mut Batch) -> io::Result<bool> {
        let next = nonempty(&result["nextCursor"]).map_or(Value::Null, Into::into);
        match std::mem::replace(&mut self.asked, Asked::Turn) {
            Asked::Hello => {
                let ready = json!({"method":"initialized"}).to_string();
                self.cx.lines.push(ready);
                self.turn();
                return Ok(false);
            }
            Asked::Turn => {
                self.next = next;
                match result.pointer_mut("/data/0").map(Value::take) {
                    Some(turn) if self.whole => {
                        self.begin(&turn, batch);
                        for item in list(&turn["items"]) {
                            self.item(item, None, batch);
                        }
                        self.end(&turn, batch);
                    }
                    Some(turn) => {
                        self.part(turn, Value::Null);
                        return Ok(false);
                    }
                    None => {}
                }
            }
            Asked::Items(turn) => {
                self.begin(&turn, batch);
                for entry in list(&result["data"]) {
                    let at = ["completedAtMs", "startedAtMs"];
                    let at = at.iter().find_map(|field| entry[field].as_i64());
                    self.item(&entry["item"], at, batch);
                }
                if !next.is_null() {
                    self.part(turn, next);
                    return Ok(false);
                }
                self.end(&turn, batch);
            }
        }
        if !self.next.is_null() && self.next != self.cursor {
            self.cursor = self.next.take();
            self.turn();
            return Ok(false);
        }
        if !self.told {
            let why = "With this account, Codex tells nothing of what is in it.";
            return Err(io::Error::other(why));
        }
        self.notice(told::continued("Codex", true));
        self.emit(Some(now), batch);
        Ok(true)
    }

    /// All that came until now is from this time, unless something later was told before it.
    fn emit(&mut self, at: Option<Millis>, batch: &mut Batch) {
        self.at = self.at.max(at.unwrap_or_default());
        let events = self.cx.events.drain(..);
        batch.events.extend(events.map(|event| (self.at, event)));
    }

    fn begin(&mut self, turn: &Value, batch: &mut Batch) {
        if std::mem::replace(&mut self.items.open, true) {
            return;
        }
        self.told = true;
        self.cx.events.push(Event::TurnStarted { by_agent: false });
        self.emit(time(&turn["startedAt"]), batch);
    }

    fn item(&mut self, item: &Value, at: Option<Millis>, batch: &mut Batch) {
        match string(item, "type") {
            "userMessage" => self.said(item),
            "contextCompaction" => {
                let notice = Notice::Compacted {
                    before: None,
                    after: None,
                };
                self.items.notice(notice, &mut self.cx);
            }
            kind => {
                // The end of an agent is an item of its own.
                let done = kind != "subAgentActivity";
                self.items.item(MAIN, item, done, &mut self.cx);
            }
        }
        self.emit(at, batch);
    }

    fn end(&mut self, turn: &Value, batch: &mut Batch) {
        let rows = self.items.rows.iter();
        let agents = rows.filter(|(_, row)| row.tool.kind == ToolKind::Agent);
        for agent in agents.map(|(key, _)| *key).collect::<Vec<_>>() {
            self.cx.events.push(Event::Item {
                key: self.items.key(),
                parent: Some(agent),
                status: Status::Done,
                content: Content::Notice(said(NOT_READ.into())),
                parts: None,
            });
        }
        let outcome = match string(turn, "status") {
            "completed" => Outcome::Completed,
            "failed" => Outcome::Failed(failure(&turn["error"], &Limits::default(), &self.login)),
            _ => Outcome::Stopped,
        };
        self.items.close(outcome, &mut self.cx);
        self.emit(time(&turn["completedAt"]), batch);
    }

    fn said(&mut self, item: &Value) {
        let parts = list(&item["content"]);
        let texts = parts.iter().filter_map(|part| nonempty(&part["text"]));
        let text = texts.collect::<Vec<_>>().join("\n");
        if !text.trim().is_empty() {
            self.cx.events.push(Event::Item {
                key: self.items.key(),
                parent: None,
                status: Status::Done,
                content: Content::User(text.into()),
                parts: None,
            });
        }
        let picture = |part: &&Value| matches!(string(part, "type"), "image" | "localImage");
        if let Some(text) = told::left_out(parts.iter().filter(picture).count(), "picture") {
            self.notice(text);
        }
    }

    fn notice(&mut self, text: String) {
        self.items.notice(said(text), &mut self.cx);
    }
}

fn time(seconds: &Value) -> Option<Millis> {
    Some(seconds.as_i64()?.saturating_mul(1000))
}

fn said(text: String) -> Notice {
    Notice::Said {
        warning: false,
        text,
    }
}

impl Teller for Turns {
    fn open(&mut self) -> Vec<String> {
        self.ask("initialize", hello(), Value::Null);
        std::mem::take(&mut self.cx.lines)
    }

    fn line(&mut self, line: &[u8], now: Millis) -> io::Result<Batch> {
        let mut batch = Batch::default();
        let mut frame = frame(line).unwrap_or_default();
        if frame["id"] != self.sent || frame["method"].is_string() {
            return Ok(batch);
        }
        let error = &frame["error"];
        if !error.is_object() {
            batch.done = self.answer(frame["result"].take(), now, &mut batch)?;
        } else if matches!(self.asked, Asked::Items(_)) && error["code"] == UNKNOWN {
            self.whole = true;
            self.turn();
        } else {
            let why = nonempty(&error["message"]).unwrap_or("Codex gave no reason.");
            return Err(io::Error::other(why));
        }
        batch.lines = std::mem::take(&mut self.cx.lines);
        Ok(batch)
    }
}
