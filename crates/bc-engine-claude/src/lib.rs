//! Claude Code over `stream-json`.

mod blocks;
mod calls;
mod control;
mod launch;
mod protocol;
mod questions;
mod result;
mod tools;
mod workflow;

use serde_json::Value;

pub struct Claude;

fn string<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn texts(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    list(value)
        .iter()
        .filter(|v| v["type"] == "text" || v["type"].is_null())
        .filter_map(|v| v["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
