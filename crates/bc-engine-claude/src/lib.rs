//! Claude Code over `stream-json`.

mod blocks;
mod calls;
mod control;
mod launch;
mod protocol;
mod questions;
mod result;
mod tasks;
mod tools;
mod workflow;

use bc_engine::{list, nonempty, string};
use serde_json::Value;

pub struct Claude;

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
