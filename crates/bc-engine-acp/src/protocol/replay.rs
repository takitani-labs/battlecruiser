use super::{Step, VERSION, Wire, failure, frame, notice};
use crate::{agents::CopySession, calls::marked, string};
use bc_engine::{Batch, Cx, Event, Key, Protocol, Teller};
use bc_proto::{Content, Failure, Millis, Outcome, Status};
use serde_json::{Value, json};
use std::io;

pub(crate) struct Replay {
    wire: Wire,
    last: Millis,
    turn: Option<Turn>,
    attachments: usize,
    done: bool,
}

#[derive(Default)]
struct Turn {
    at: Millis,
    acted: bool,
    wrote: bool,
}

impl Replay {
    pub fn new(wire: Wire, last: Millis) -> Self {
        Self {
            wire,
            last,
            turn: None,
            attachments: 0,
            done: false,
        }
    }

    fn answer(&mut self, frame: &Value, now: Millis, batch: &mut Batch) -> io::Result<()> {
        let wire = &mut self.wire;
        let title = wire.agent.title;
        let error = &frame["error"];
        if error.is_object() {
            let why = match failure::failure(wire.agent, &wire.login, error) {
                Failure::SignedOut { command } => {
                    format!("{title} is signed out. Sign in with {command}.")
                }
                _ => failure::message(error),
            };
            return Err(io::Error::other(why));
        }
        let Some(result) = frame.get("result") else {
            return Ok(());
        };
        if matches!(wire.step, Step::Hello) {
            if result["protocolVersion"] != VERSION {
                return Err(io::Error::other(format!(
                    "{title} speaks another version of its protocol than Battlecruiser."
                )));
            }
            if result["agentCapabilities"]["loadSession"] != true {
                return Err(io::Error::other(format!("{title} cannot load a session.")));
            }
            let mut cx = Cx::default();
            wire.reopen("session/load", &mut cx);
            batch.lines = cx.lines;
            // The live translator sees the updates as part of a prompt it already knows.
            wire.step = Step::Turn(None);
            wire.named = true;
        } else {
            self.finish(now, batch);
        }
        Ok(())
    }

    fn attachments(&mut self, batch: &mut Batch) {
        let text = match std::mem::take(&mut self.attachments) {
            0 => return,
            1 => "This message had 1 attachment. It is not shown here.".into(),
            n => format!("This message had {n} attachments. They are not shown here."),
        };
        let mut cx = Cx::default();
        notice(false, text, &mut self.wire.last, &mut cx);
        let at = self.turn.as_ref().map_or(0, |turn| turn.at);
        emit(batch, at, cx);
    }

    fn end(&mut self, explicit: Option<(Millis, Outcome)>, last: bool, batch: &mut Batch) {
        self.attachments(batch);
        let Some(turn) = self.turn.take() else { return };
        let wire = &mut self.wire;
        let (at, outcome) = explicit.unwrap_or_else(|| {
            let outcome = if let Some(message) = wire.failed.take() {
                Outcome::Failed(failure::failure(
                    wire.agent,
                    &wire.login,
                    &json!({"message":message}),
                ))
            } else if turn.wrote {
                Outcome::Completed
            } else {
                Outcome::Stopped
            };
            (turn.at, outcome)
        });
        let mut cx = Cx::default();
        let status = if outcome == Outcome::Stopped {
            Status::Stopped
        } else {
            Status::Done
        };
        wire.words.end_turn(status, &mut cx);
        wire.words = Default::default();
        emit(batch, at, cx);
        let end = if last && wire.agent.history.is_none() {
            self.last
        } else {
            at
        };
        batch.events.push((end, Event::TurnEnded(outcome)));
    }

    fn finish(&mut self, now: Millis, batch: &mut Batch) {
        self.done = true;
        batch.done = true;
        let empty = self.turn.is_none() && self.wire.last == 0;
        self.end(None, true, batch);
        let wire = &mut self.wire;
        let mut cx = Cx::default();
        wire.calls.finish(&wire.paths, &mut wire.last, &mut cx);
        emit(
            batch,
            if wire.agent.history.is_some() {
                self.last
            } else {
                0
            },
            cx,
        );
        if empty {
            return;
        }
        let title = wire.agent.title;
        let text = if wire.agent.copy == CopySession::Never {
            format!(
                "Continued here from a session of {title}, and not from a copy: {title} can't make one. What you write here goes into that session. If it goes on somewhere else, the agent knows that too, but it is not shown here."
            )
        } else {
            format!(
                "Continued here from a session of {title}. That session is left as it was. If it goes on there before your first message, the agent knows that too, but it is not shown here."
            )
        };
        let mut cx = Cx::default();
        notice(false, text, &mut wire.last, &mut cx);
        emit(batch, now, cx);
    }

    fn update(&mut self, method: &str, params: &Value, batch: &mut Batch) {
        let update = &params["update"];
        let agent = self.wire.agent;
        if !matches!(self.wire.step, Step::Turn(_))
            || params["sessionId"].as_str() != self.wire.session.as_deref()
            || marked(update, agent.skips)
        {
            return;
        }
        let kind = string(update, "sessionUpdate");
        let history = agent.history.as_ref();
        let timestamp = history.and_then(|h| params.pointer(h.timestamp)?.as_i64());
        if let Some(at) = timestamp {
            self.last = at;
        }
        let at = timestamp.unwrap_or_default();
        if let Some(h) = history.filter(|h| h.method == method && h.end == kind) {
            let outcome = match string(update, h.reason) {
                "end_turn" => Outcome::Completed,
                "interrupted" | "cancelled" => Outcome::Stopped,
                "error" => {
                    Outcome::Failed(failure::failure(agent, &self.wire.login, &update["error"]))
                }
                _ => return,
            };
            self.end(Some((at, outcome)), false, batch);
            return;
        }
        if method == "session/update" && kind == "user_message_chunk" {
            let hidden =
                history.is_some_and(|h| update.pointer(h.hidden) == Some(&Value::Bool(true)));
            if hidden || self.turn.as_ref().is_some_and(|t| t.acted) {
                self.end(None, false, batch);
            }
            if hidden {
                return;
            }
            self.turn
                .get_or_insert_with(|| {
                    batch
                        .events
                        .push((at, Event::TurnStarted { by_agent: false }));
                    Turn::default()
                })
                .at = at;
            if let Some(text) = update["content"]["text"].as_str() {
                if text.trim().is_empty() {
                    return;
                }
                batch.events.push((
                    at,
                    Event::Item {
                        key: Key::after(&mut self.wire.last),
                        parent: None,
                        status: Status::Done,
                        content: Content::User(text.to_owned().into()),
                        parts: None,
                    },
                ));
            } else {
                self.attachments += 1;
            }
            return;
        }
        let mut cx = Cx::default();
        let new = method == "session/update"
            && match kind {
                "agent_message_chunk" | "agent_thought_chunk" => {
                    crate::nonempty(&update["content"]["text"]).is_some()
                }
                "tool_call" => crate::nonempty(&update["toolCallId"]).is_some(),
                "plan" => crate::list(&update["entries"])
                    .iter()
                    .any(|entry| crate::nonempty(&entry["content"]).is_some()),
                _ => false,
            };
        if new {
            self.attachments(batch);
            let turn = self.turn.get_or_insert_with(|| {
                batch
                    .events
                    .push((at, Event::TurnStarted { by_agent: true }));
                Turn::default()
            });
            turn.acted = true;
            turn.wrote = kind == "agent_message_chunk";
            turn.at = at;
        }
        if method == "session/update" {
            self.wire.update(params, &mut cx);
        }
        self.wire.rests(params, &mut cx);
        if !cx.events.is_empty() {
            self.attachments(batch);
            if let Some(turn) = self.turn.as_mut() {
                turn.at = at;
            }
            emit(batch, at, cx);
        }
    }
}

fn emit(batch: &mut Batch, at: Millis, cx: Cx) {
    batch
        .events
        .extend(cx.events.into_iter().map(|event| (at, event)));
}

impl Teller for Replay {
    fn open(&mut self) -> Vec<String> {
        let mut cx = Cx::default();
        self.wire.open(&mut cx);
        cx.lines
    }

    fn line(&mut self, line: &[u8], now: Millis) -> io::Result<Batch> {
        let mut batch = Batch {
            done: self.done,
            ..Default::default()
        };
        if !self.done
            && let Some(frame) = frame(line)
        {
            let id = &frame["id"];
            match frame["method"].as_str() {
                Some(method) if id.is_string() || id.is_number() => {
                    let reply = if method == "session/request_permission" {
                        json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}})
                    } else {
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
                    };
                    batch.lines.push(reply.to_string());
                }
                Some(method) => self.update(method, &frame["params"], &mut batch),
                None if *id == self.wire.sent => self.answer(&frame, now, &mut batch)?,
                _ => {}
            }
        }
        Ok(batch)
    }
}
