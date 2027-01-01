use crate::{nonempty, string};
use bc_engine::{Event, rows::line};
use bc_proto::{Failure, Quota, Used};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

/// The windows of each limit, as last reported. A report leaves out what it does not know.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Limits {
    all: BTreeMap<String, [Value; 2]>,
    /// The one that was reported last. A refusal comes with a report of its own limit.
    last: String,
}

impl Limits {
    /// Gives what it says of the limit that all models share.
    pub fn update(&mut self, report: &Value) -> Option<Quota> {
        self.last = string(report, "limitId").into();
        let known = self.all.entry(self.last.clone()).or_default();
        let mut quota = Quota::default();
        for (window, name) in known.iter_mut().zip(["primary", "secondary"]) {
            let said = &report[name];
            if said.is_object() {
                window.clone_from(said);
                let renews = said["resetsAt"].as_i64().and_then(|s| s.checked_mul(1000));
                let used = said["usedPercent"].as_f64().map(|p| Used::new(p, renews));
                // A plan can have only the longer one, and then that is the first.
                let lasts = said["windowDurationMins"].as_u64().unwrap_or_default();
                let of = match lasts > 24 * 60 {
                    true => &mut quota.long,
                    false => &mut quota.short,
                };
                *of = used.or(*of);
            }
        }
        let shared = matches!(&*self.last, "" | "codex");
        (shared && quota != Quota::default()).then_some(quota)
    }

    /// Of several windows of a limit that are used up, the one that lasts longest.
    fn reached(&self) -> Failure {
        let limits = self.all.iter();
        let window = limits
            .flat_map(|(id, windows)| windows.iter().map(move |w| (*id == self.last, w)))
            .filter(|(_, w)| w["usedPercent"].as_f64().is_some_and(|used| used >= 100.))
            .max_by_key(|(last, w)| (*last, w["resetsAt"].as_i64()));
        let window = window.map_or(&Value::Null, |(_, window)| window);
        let minutes = window["windowDurationMins"].as_u64().unwrap_or_default();
        let name = match minutes.saturating_add(30) / 60 {
            0 => "usage limit".into(),
            24 => "daily limit".into(),
            168 => "weekly limit".into(),
            720..=744 => "monthly limit".into(),
            hours => format!("{hours}-hour limit"),
        };
        let until = window["resetsAt"].as_i64();
        Failure::Limit {
            name,
            until: until.and_then(|s| s.checked_mul(1000)),
        }
    }
}

fn status(error: &Value) -> Option<u64> {
    let info = error["codexErrorInfo"].as_object()?;
    info.values().find_map(|v| v["httpStatusCode"].as_u64())
}

pub(crate) fn failure(error: &Value, limits: &Limits, login: &str) -> Failure {
    let info = &error["codexErrorInfo"];
    if info == "usageLimitExceeded" {
        return limits.reached();
    }
    if info == "unauthorized" || status(error) == Some(401) {
        return Failure::SignedOut {
            command: login.into(),
        };
    }
    let message = string(error, "message");
    // Codex passes some refusals on as the body it got, some with words before it.
    let body = message.find('{').and_then(|at| message.get(at..));
    let body: Value = body
        .and_then(|body| serde_json::from_str(body).ok())
        .unwrap_or_default();
    // The thoughts in a conversation can only be read for the account that had them.
    if body["error"]["code"] == "invalid_encrypted_content" {
        return Failure::NoSession;
    }
    let inside = nonempty(&body["detail"]).or_else(|| nonempty(&body["error"]["message"]));
    Failure::Agent {
        message: inside.unwrap_or(message).into(),
    }
}

/// For a conversation that could not be opened.
pub(crate) fn not_opened(error: &Value) -> Failure {
    let message = string(error, "message");
    let gone = message.starts_with("failed to resolve rollout path")
        && message.ends_with("file does not exist");
    if gone || message.starts_with("no rollout found") {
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

/// Codex says which attempt it is only in its text: "Reconnecting... 2/5". Without a network it does not count them.
pub(crate) fn retry(error: &Value) -> Event {
    let message = string(error, "message");
    let count = message.rsplit_once(' ').and_then(|(_, count)| {
        let (attempt, of) = count.split_once('/')?;
        Some((attempt.parse().ok()?, of.parse().ok()?))
    });
    let why = match (status(error), nonempty(&error["additionalDetails"])) {
        (Some(code), _) => format!("The API answered {code}"),
        (None, _) if count.is_none() => line(message),
        (None, details) => details.map_or("The connection was lost".into(), line),
    };
    let (attempt, of) = count.unwrap_or_default();
    Event::Retrying {
        attempt,
        of,
        after: Duration::ZERO,
        why,
    }
}
