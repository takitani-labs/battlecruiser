//! Codex over `codex app-server`.

mod agents;
mod asks;
mod changes;
mod command;
mod failure;
mod items;
mod launch;
mod messages;
mod protocol;
mod rpc;
mod running;
mod tools;

use serde_json::Value;

pub struct Codex;

fn string<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
