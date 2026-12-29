//! The parts of an agent's JSON that the protocols have in common.

use crate::Image;
use serde_json::{Value, json};

pub fn string<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}

pub fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Only the last text block can be a slash command. The pictures belong to that message.
pub fn prompt_blocks(
    history: Option<String>,
    text: String,
    pictures: Vec<Image>,
    picture: impl Fn(Image) -> Value,
) -> Value {
    let words = |text: String| {
        let mut block = json!({"type":"text"});
        block["text"] = Value::String(text);
        block
    };
    let mut blocks = Vec::with_capacity(pictures.len() + 1 + usize::from(history.is_some()));
    blocks.extend(history.map(words));
    blocks.extend(pictures.into_iter().map(picture));
    if blocks.is_empty() || !text.trim().is_empty() {
        blocks.push(words(text));
    }
    Value::Array(blocks)
}
