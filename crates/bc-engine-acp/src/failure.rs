use crate::{agents::Agent, nonempty};
use bc_proto::{Failure, Millis};
use serde_json::Value;

/// What an error of the agent says, and whom it says it about.
pub(crate) fn failure(agent: &Agent, login: &str, error: &Value) -> Failure {
    // Gemini uses the code for all that goes wrong before a session, so the protocol's words for it count too.
    let signed_out = error["code"] == -32000 && says(error, &["authentication required"]);
    if signed_out || says(error, agent.signed_out) {
        Failure::SignedOut {
            command: login.into(),
        }
    } else if says(error, agent.limit) {
        Failure::Limit {
            name: "usage limit".into(),
            until: time(error),
        }
    } else {
        Failure::Agent {
            message: message(error),
        }
    }
}

/// Whether it does not know the conversation. Any other trouble with it can pass.
pub(crate) fn no_session(agent: &Agent, error: &Value) -> bool {
    error["code"] == -32002 || says(error, agent.no_session)
}

pub(crate) fn says(error: &Value, words: &[&str]) -> bool {
    let error = error.to_string().to_lowercase();
    words.iter().any(|word| error.contains(word))
}

pub(crate) fn message(error: &Value) -> String {
    let data = &error["data"];
    let text = [
        &data["message"],
        &data["details"],
        &data["detail"],
        data,
        &error["message"],
    ]
    .into_iter()
    .find_map(nonempty)
    .unwrap_or("The agent gave no reason.");
    // Some pass on the answer of their service as it came.
    let service = serde_json::from_str::<Value>(text).unwrap_or_default();
    nonempty(&service["error"]["message"])
        .unwrap_or(text)
        .trim_start_matches("Internal error: ")
        .into()
}

fn time(error: &Value) -> Option<Millis> {
    let text = error.to_string().replace("\\n", " ");
    text.split(|c: char| c.is_whitespace() || "\"\\,;()".contains(c))
        .filter_map(|word| chrono::DateTime::parse_from_rfc3339(word.trim_end_matches('.')).ok())
        .map(|time| time.timestamp_millis())
        .next()
}
