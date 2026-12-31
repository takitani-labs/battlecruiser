//! Claude Code over `stream-json`.

mod blocks;
mod calls;
mod commands;
mod control;
mod interactive;
mod launch;
mod trust;
pub use interactive::Journal;
mod past;
mod picture;
mod protocol;
mod questions;
mod result;
mod tasks;
mod tools;
mod workflow;

use bc_engine::{list, nonempty, string};
use serde_json::Value;

pub struct Claude;

/// What a message or a result holds. A text alone is one block.
fn blocks(value: &Value) -> &[Value] {
    match value {
        Value::String(_) => std::slice::from_ref(value),
        _ => list(value),
    }
}

fn words(blocks: &[Value]) -> String {
    blocks
        .iter()
        .filter(|v| v["type"] == "text" || v["type"].is_null())
        .filter_map(|v| v.as_str().or(v["text"].as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn texts(value: &Value) -> String {
    words(blocks(value))
}
