use crate::{nonempty, string};
use bc_engine::{Event, rows::line};
use bc_proto::Failure;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// The windows of each limit, as last reported. A report leaves out what it does not know.
#[derive(Default)]
pub(crate) struct Limits(BTreeMap<String, [Value; 2]>);

impl Limits {
    pub fn update(&mut self, report: &Value) {
        let known = self.0.entry(string(report, "limitId").into()).or_default();
        for (window, name) in known.iter_mut().zip(["primary", "secondary"]) {
            if report[name].is_object() {
                window.clone_from(&report[name]);
            }
        }
    }

    /// Of several that are used up, the one that lasts longest.
    fn reached(&self) -> Option<Failure> {
        let windows = self.0.values().flatten();
        let window = windows
            .filter(|w| w["usedPercent"].as_f64().is_some_and(|used| used >= 100.))
            .max_by_key(|w| w["resetsAt"].as_i64())?;
        let minutes = window["windowDurationMins"].as_u64().unwrap_or_default();
        let name = match minutes.saturating_add(30) / 60 {
            0 => "usage limit".into(),
            24 => "daily limit".into(),
            168 => "weekly limit".into(),
            720..=744 => "monthly limit".into(),
            hours => format!("{hours}-hour limit"),
        };
        let until = window["resetsAt"].as_i64();
        Some(Failure::Limit {
            name,
            until: until.and_then(|s| s.checked_mul(1000)),
        })
    }
}

fn status(error: &Value) -> Option<u64> {
    let info = error["codexErrorInfo"].as_object()?;
    info.values().find_map(|v| v["httpStatusCode"].as_u64())
}

pub(crate) fn failure(error: &Value, limits: &Limits, login: &str) -> Failure {
    let info = &error["codexErrorInfo"];
    if info == "usageLimitExceeded"
        && let Some(limit) = limits.reached()
    {
        return limit;
    }
    if info == "unauthorized" || status(error) == Some(401) {
        return Failure::SignedOut {
            command: login.into(),
        };
    }
    let message = string(error, "message");
    // Codex passes some refusals on as the body it got.
    let body: Value = serde_json::from_str(message).unwrap_or_default();
    let inside = nonempty(&body["detail"]).or_else(|| nonempty(&body["error"]["message"]));
    Failure::Agent {
        message: inside.unwrap_or(message).into(),
    }
}

/// For a conversation that could not be opened.
pub(crate) fn not_opened(error: &Value) -> Failure {
    let message = string(error, "message");
    if message.starts_with("no rollout found") || message.starts_with("invalid session id") {
        return Failure::NoSession;
    }
    // The rest quotes the settings.
    if message.starts_with("failed to load configuration") {
        return Failure::Agent {
            message: "Codex cannot read the settings of this account.".into(),
        };
    }
    Failure::Agent {
        message: message.into(),
    }
}

/// Codex says which attempt it is only in its text: "Reconnecting... 2/5".
pub(crate) fn retry(error: &Value) -> Option<Event> {
    let (_, count) = string(error, "message").rsplit_once(' ')?;
    let (attempt, of) = count.split_once('/')?;
    let why = match status(error) {
        Some(code) => format!("The API answered {code}"),
        None => {
            nonempty(&error["additionalDetails"]).map_or("The connection was lost".into(), line)
        }
    };
    Some(Event::Retrying {
        attempt: attempt.parse().ok()?,
        of: of.parse().ok()?,
        after: Duration::ZERO,
        why,
    })
}
