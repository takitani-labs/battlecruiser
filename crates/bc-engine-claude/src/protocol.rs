use crate::{
    blocks::Blocks,
    calls::Calls,
    control::{Control, uuid},
    nonempty, string,
    tasks::Tasks,
    texts,
};
use bc_engine::{Command, Cx, Event, Protocol, frame, mode_in_words, rows::Paths};
use bc_proto::{Failure, Notice, Outcome, Quota, Used};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

/// The turn goes on without it, and Claude's own words are about files.
const DROPPED: &str = "Claude could not use a picture in this conversation and dropped it. It may no longer see the other pictures that came with it.";

/// The mode in which it acts without asking. An organization can forbid it, and then Claude starts in another one.
pub(crate) const FULL: &str = "bypassPermissions";

#[derive(Serialize, Deserialize)]
pub(crate) struct Wire {
    paths: Paths,
    login: String,
    control: Control,
    session: Option<String>,
    /// The mode it said last.
    #[serde(default)]
    mode: Option<String>,
    /// The mode that the person chose. `None` is full access.
    #[serde(default)]
    pub chosen: Option<String>,
    turn: bool,
    paused: bool,
    /// Said once: some refusals come back whenever the conversation is resumed.
    dropped_picture: bool,
    error: ErrorHint,
    pub blocks: Blocks,
    pub calls: Calls,
}

impl Wire {
    pub fn new(
        paths: Paths,
        tasks: Tasks,
        login: String,
        efforts: HashMap<String, String>,
        custom_models: Vec<String>,
    ) -> Self {
        Self {
            paths,
            login,
            control: Control::new(efforts, custom_models),
            session: None,
            mode: None,
            chosen: None,
            turn: false,
            paused: false,
            dropped_picture: false,
            error: ErrorHint::default(),
            blocks: Blocks::default(),
            calls: Calls::new(tasks),
        }
    }

    pub fn start(&mut self, by_agent: bool, cx: &mut Cx) {
        if !self.turn {
            self.turn = true;
            cx.events.push(Event::TurnStarted { by_agent });
        }
    }

    fn system(&mut self, frame: &Value, cx: &mut Cx) {
        match string(frame, "subtype") {
            "init" => {
                let Some(id) = nonempty(&frame["session_id"]) else {
                    return;
                };
                // Where the agent is by now can be a folder below.
                let folder = nonempty(&frame["original_cwd"]);
                let folder = folder.unwrap_or(string(frame, "cwd"));
                self.calls.files.works_in(folder, Some(id));
                if self.session.as_deref() != Some(id) {
                    self.session = Some(id.into());
                    cx.events.push(Event::Session(id.into()));
                }
                let mode = nonempty(&frame["permissionMode"]);
                if let Some(mode) = mode.filter(|mode| self.mode.as_deref() != Some(mode)) {
                    self.mode = Some(mode.into());
                    cx.events.push(Event::Mode(mode_in_words(mode, FULL)));
                    if let Some(chosen) = &self.chosen
                        && chosen != mode
                    {
                        let [is, not] = [mode, chosen].map(|id| mode_in_words(id, FULL).name);
                        let text = format!("Claude runs in the mode \"{is}\", not in \"{not}\".");
                        self.blocks.notice(
                            None,
                            Notice::Said {
                                warning: true,
                                text,
                            },
                            cx,
                        );
                    }
                }
            }
            // It runs a program, and Claude needs a file for that before it goes back into a worktree.
            "hook_started" if !self.calls.files.used => {
                let (files, began) = (&mut self.calls.files, self.paths.cwd.to_string_lossy());
                files.works_in(&began, nonempty(&frame["session_id"]));
                files.used = true;
            }
            "status" => match frame.get("status") {
                Some(Value::Null) => cx.working(&mut self.paused),
                Some(s) if s == "requesting" => {
                    self.start(true, cx);
                    cx.working(&mut self.paused);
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
                cx.working(&mut self.paused);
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
            "background_tasks_changed" => {
                self.calls
                    .background(&frame["tasks"], &mut self.blocks.next, cx)
            }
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
                cx.working(&mut self.paused);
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
            if let Some(agent) = parent {
                self.calls.runs_on(agent, string(message, "model"), cx);
            }
            for block in content {
                let before = cx.events.len();
                self.blocks
                    .confirm(parent, frame, block, &mut self.calls, &self.paths, cx);
                if self.paused && parent.is_none() && cx.events.len() > before {
                    cx.working(&mut self.paused);
                }
            }
        }
    }

    fn result(&mut self, frame: &Value, cx: &mut Cx) {
        let Some(subtype) = nonempty(&frame["subtype"]) else {
            return;
        };
        cx.working(&mut self.paused);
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

    pub fn frame(&mut self, frame: &Value, cx: &mut Cx) {
        match string(frame, "type") {
            "system" => self.system(frame, cx),
            "command_lifecycle" => {
                let Some(id) = uuid(&frame["command_uuid"]) else {
                    return;
                };
                match string(frame, "state") {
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
            "stream_event" | "assistant" | "user" => self.message(frame, cx),
            "control_response" => self.control.response(&frame["response"]["response"], cx),
            "control_request" => self.control.request(frame, &self.paths, cx),
            "control_cancel_request" => self.control.withdraw(frame, cx),
            "conversation_reset" => self.blocks.notice(
                None,
                Notice::Said {
                    warning: false,
                    text: bc_engine::told::CLEARED.into(),
                },
                cx,
            ),
            "result" => self.result(frame, cx),
            "rate_limit_event" => {
                let windows = &frame["rate_limit_info"]["unifiedWindows"];
                let used = |name: &str| {
                    let window = &windows[name];
                    let renews = window["resetsAt"].as_i64();
                    Some(Used::new(
                        window["utilization"].as_f64()? * 100.,
                        renews.and_then(|s| s.checked_mul(1000)),
                    ))
                };
                let quota = Quota {
                    short: used("five_hour"),
                    long: used("seven_day"),
                };
                if quota != Quota::default() {
                    cx.events.push(Event::Quota(quota));
                }
            }
            _ => {}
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

    fn save(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        if let Some(frame) = frame(line) {
            self.frame(&frame, cx);
        }
    }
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

#[derive(Default, Serialize, Deserialize)]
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
            // Of a login that ran out it says neither the status nor the code.
            signed_out: frame["api_error_status"] == 401
                || frame["api_error"] == "no_credential"
                || frame["error"] == "authentication_failed",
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
