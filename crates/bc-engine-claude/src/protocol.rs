use crate::{
    blocks::Blocks,
    calls::Calls,
    control::{Control, uuid},
    nonempty, string, texts,
};
use bc_engine::{Command, Cx, Event, Protocol, rows::Paths};
use bc_proto::{Failure, Notice, Outcome};
use serde_json::Value;
use std::time::Duration;

/// The turn goes on without it, and Claude's own words are about files.
const DROPPED: &str = "Claude could not use a picture in this conversation and dropped it. It may no longer see the other pictures that came with it.";

pub(crate) struct Wire {
    paths: Paths,
    login: String,
    control: Control,
    session: Option<String>,
    turn: bool,
    paused: bool,
    /// Said once: some refusals come back whenever the conversation is resumed.
    dropped_picture: bool,
    error: ErrorHint,
    blocks: Blocks,
    calls: Calls,
}

impl Wire {
    pub fn new(paths: Paths, login: String) -> Self {
        Self {
            paths,
            login,
            control: Control::default(),
            session: None,
            turn: false,
            paused: false,
            dropped_picture: false,
            error: ErrorHint::default(),
            blocks: Blocks::default(),
            calls: Calls::default(),
        }
    }

    fn start(&mut self, by_agent: bool, cx: &mut Cx) {
        if !self.turn {
            self.turn = true;
            cx.events.push(Event::TurnStarted { by_agent });
        }
    }

    fn working(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.paused) {
            cx.events.push(Event::Working);
        }
    }

    fn system(&mut self, frame: &Value, cx: &mut Cx) {
        match string(frame, "subtype") {
            "init" => {
                let Some(id) = nonempty(&frame["session_id"]) else {
                    return;
                };
                if self.session.as_deref() != Some(id) {
                    self.session = Some(id.into());
                    cx.events.push(Event::Session(id.into()));
                }
            }
            "status" => match frame.get("status") {
                Some(Value::Null) => self.working(cx),
                Some(s) if s == "requesting" => {
                    self.start(true, cx);
                    self.working(cx);
                }
                Some(s) if s == "compacting" => {
                    self.paused = true;
                    cx.events.push(Event::Compacting);
                }
                _ => {}
            },
            "api_retry" => {
                if let Some(retry) = retry(frame) {
                    self.paused = true;
                    cx.events.push(retry);
                }
            }
            "compact_boundary" => {
                self.working(cx);
                let meta = &frame["compact_metadata"];
                self.blocks.notice(
                    None,
                    Notice::Compacted {
                        before: meta["pre_tokens"].as_u64(),
                        after: meta["post_tokens"].as_u64(),
                    },
                    cx,
                );
            }
            "informational"
            | "model_fallback"
            | "model_refusal_fallback"
            | "model_refusal_no_fallback"
            | "local_command_output" => {
                let warning = matches!(string(frame, "level"), "warning" | "error");
                let text = nonempty(&frame["content"]).or_else(|| nonempty(&frame["message"]));
                if let Some(text) = text {
                    self.blocks.notice(
                        None,
                        Notice::Said {
                            warning,
                            text: text.into(),
                        },
                        cx,
                    );
                }
            }
            "background_tasks_changed" => self.calls.background(&frame["tasks"], cx),
            "task_started" | "task_progress" | "task_notification" => {
                self.calls.task(frame, &mut self.blocks.next, cx)
            }
            _ => {}
        }
    }

    fn message(&mut self, frame: &Value, cx: &mut Cx) {
        let parent = match frame.get("parent_tool_use_id") {
            None | Some(Value::Null) => None,
            Some(id) => {
                let agent = || self.calls.agent(string(frame, "agent_id"));
                let Some(key) = self.calls.key(id).or_else(agent) else {
                    return;
                };
                Some(key)
            }
        };
        if frame["type"] == "stream_event" {
            let event = &frame["event"];
            if parent.is_none()
                && event["type"] == "message_start"
                && nonempty(&event["message"]["id"]).is_some()
            {
                self.working(cx);
            }
            self.blocks.stream(parent, frame, &self.paths, cx);
            return;
        }
        let message = &frame["message"];
        let Some(content) = message["content"].as_array() else {
            return;
        };
        if frame["type"] == "user" {
            self.calls
                .results(frame, content, &mut self.blocks.next, cx);
        } else if frame["is_api_error_message"] == true || message["model"] == "<synthetic>" {
            self.blocks.discard(parent, cx);
            if frame["is_api_error_message"] == true {
                if parent.is_some() {
                    return;
                }
                if frame["api_error"] != "media_removed" {
                    self.error = ErrorHint::from_frame(frame);
                } else if !self.dropped_picture {
                    self.dropped_picture = true;
                    self.blocks.notice(
                        None,
                        Notice::Said {
                            warning: true,
                            text: DROPPED.into(),
                        },
                        cx,
                    );
                }
            } else {
                self.blocks.notice(
                    parent,
                    Notice::Said {
                        warning: false,
                        text: texts(&message["content"]),
                    },
                    cx,
                );
            }
        } else {
            for block in content {
                let before = cx.events.len();
                self.blocks
                    .confirm(parent, frame, block, &mut self.calls, &self.paths, cx);
                if self.paused && parent.is_none() && cx.events.len() > before {
                    self.working(cx);
                }
            }
        }
    }

    fn result(&mut self, frame: &Value, cx: &mut Cx) {
        let Some(subtype) = nonempty(&frame["subtype"]) else {
            return;
        };
        self.working(cx);
        self.blocks.end(cx);
        self.calls.end_turn(cx);
        let hint = std::mem::take(&mut self.error);
        let outcome = if string(frame, "terminal_reason").starts_with("aborted_") {
            Outcome::Stopped
        } else if frame["is_error"] == true || subtype != "success" {
            Outcome::Failed(hint.failure(frame, &self.login, self.control.external_login))
        } else {
            Outcome::Completed
        };
        // Claude's note that a command was lost with an earlier process ends as well, but is no turn.
        if std::mem::take(&mut self.turn) || outcome != Outcome::Completed {
            cx.events.push(Event::TurnEnded(outcome));
        }
    }
}

impl Protocol for Wire {
    fn open(&mut self, cx: &mut Cx) {
        self.control.open(cx);
    }

    fn command(&mut self, command: Command, cx: &mut Cx) {
        self.control.command(command, cx);
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let frame = serde_json::from_slice::<Value>(line)
            .or_else(|_| serde_json::from_slice(&whole_characters(line)));
        let Ok(frame) = frame else {
            return;
        };
        match string(&frame, "type") {
            "system" => self.system(&frame, cx),
            "command_lifecycle" => {
                let Some(id) = uuid(&frame["command_uuid"]) else {
                    return;
                };
                match string(&frame, "state") {
                    "started" if self.control.started(id) => {
                        self.start(false, cx);
                        cx.events.push(Event::Read(id));
                    }
                    "completed" | "cancelled" | "refused" | "discarded" => {
                        self.control.unread(id, cx)
                    }
                    _ => {}
                }
            }
            "stream_event" | "assistant" | "user" => self.message(&frame, cx),
            "control_response" => self.control.response(&frame["response"]["response"], cx),
            "control_request" => self.control.request(&frame, &self.paths, cx),
            "control_cancel_request" => self.control.withdraw(&frame, cx),
            "conversation_reset" => self.blocks.notice(
                None,
                Notice::Said {
                    warning: false,
                    text: "The conversation was cleared. The agent no longer knows what is above."
                        .into(),
                },
                cx,
            ),
            "result" => self.result(&frame, cx),
            _ => {}
        }
    }
}

/// JavaScript cuts text between the two halves of an emoji and writes the half that is left, which serde_json refuses.
fn whole_characters(line: &[u8]) -> Vec<u8> {
    let unit = |at: usize| {
        let hex = line.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    };
    let mut out = Vec::with_capacity(line.len());
    let mut at = 0;
    while let Some(byte) = line.get(at) {
        let length = match (unit(at), unit(at + 6)) {
            (Some(0xd800..=0xdbff), Some(0xdc00..=0xdfff)) => 12,
            (Some(0xd800..=0xdfff), _) => {
                out.extend_from_slice(b"\\ufffd");
                at += 6;
                continue;
            }
            _ if *byte == b'\\' => 2,
            _ => 1,
        };
        out.extend(line.iter().skip(at).take(length));
        at += length;
    }
    out
}

fn retry(frame: &Value) -> Option<Event> {
    let status = frame["error_status"].as_u64();
    if !frame["error_status"].is_null() && status.is_none() {
        return None;
    }
    let why = match status {
        _ if status == Some(529) || frame["error"] == "overloaded" => "Claude's API is busy".into(),
        None => "There is no connection to Claude's API".into(),
        Some(code) => format!("Claude's API answered {code}"),
    };
    Some(Event::Retrying {
        attempt: frame["attempt"].as_u64()?.try_into().ok()?,
        of: frame["max_retries"].as_u64()?.try_into().ok()?,
        after: Duration::from_millis(frame["retry_delay_ms"].as_u64()?),
        why,
    })
}

#[derive(Default)]
struct ErrorHint {
    startup: String,
    api: String,
    signed_out: bool,
    limit: String,
    until: Option<i64>,
}

impl ErrorHint {
    fn from_frame(frame: &Value) -> Self {
        let info = &frame["api_error_params"]["rate_limit_info"];
        Self {
            startup: string(frame, "startup_failure_reason").into(),
            api: string(frame, "api_error").into(),
            signed_out: frame["api_error_status"] == 401 || frame["api_error"] == "no_credential",
            limit: string(info, "rateLimitType").into(),
            until: info["resetsAt"].as_i64().and_then(|s| s.checked_mul(1000)),
        }
    }

    fn failure(self, frame: &Value, login: &str, external: bool) -> Failure {
        let result = Self::from_frame(frame);
        if result.startup == "resume_target_not_found" || self.startup == "resume_target_not_found"
        {
            return Failure::NoSession;
        }
        if result.api == "usage_limit_reached" || self.api == "usage_limit_reached" {
            let limit = if result.limit.is_empty() {
                self.limit
            } else {
                result.limit
            };
            let name = match limit.as_str() {
                "five_hour" => "5-hour limit",
                "seven_day" => "weekly limit",
                "seven_day_opus" => "weekly Opus limit",
                _ => "usage limit",
            };
            return Failure::Limit {
                name: name.into(),
                until: result.until.or(self.until),
            };
        }
        if !external && (self.signed_out || result.signed_out) {
            return Failure::SignedOut {
                command: login.into(),
            };
        }
        let message = [
            string(frame, "result"),
            frame["errors"][0].as_str().unwrap_or_default(),
            &result.startup,
            &self.startup,
            &result.api,
            &self.api,
            string(frame, "terminal_reason"),
            string(frame, "subtype"),
        ]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or_default();
        Failure::Agent {
            message: message.into(),
        }
    }
}
