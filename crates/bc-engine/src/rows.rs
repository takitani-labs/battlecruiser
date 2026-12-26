//! The words of the rows. Every engine takes them from here, so that the same thing is called the same everywhere.

use crate::{NewPart, NewPicture};
use bc_proto::{Format, Sort, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The first line that has text, cut after 200 characters. `Tool` holds nothing longer.
pub fn line(text: &str) -> String {
    let first = text
        .split(['\n', '\r'])
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let mut chars = first.chars();
    let mut result: String = chars.by_ref().take(200).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

/// `Fetch` and `example.com` with a space between them, or only `Fetch`.
pub fn with_detail(label: &str, detail: &str, separator: &str) -> String {
    if detail.trim().is_empty() {
        label.into()
    } else {
        format!("{label}{separator}{detail}")
    }
}

/// Such as "Edit importer.rs".
pub fn file_label(label: &str, path: &str) -> String {
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    line(&with_detail(label, name, " "))
}

/// The host of a URL, without a user or a port.
pub fn host(url: &str) -> &str {
    let Some((_, rest)) = url.split_once("://") else {
        return "";
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    if let Some((ip, _)) = host.split_once(']') {
        host.get(..=ip.len()).unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    }
}

/// The call that starts a subagent, such as "Agent: check the links".
pub fn agent_label(title: &str) -> String {
    line(&with_detail("Agent", title, ": "))
}

/// The title in it. A subagent that has none is an "Agent".
pub fn agent_title(label: &str) -> &str {
    label.strip_prefix("Agent: ").unwrap_or(label)
}

/// What a call is when it runs on without its agent, as far as its tool tells.
pub fn sort(tool: &Tool) -> Sort {
    match tool.kind {
        ToolKind::Command => Sort::Command,
        _ if tool.name.starts_with("mcp__") => Sort::Other("MCP call".into()),
        _ => Sort::Other(line(&tool.name)),
    }
}

pub fn line_count(n: usize) -> String {
    if n == 1 {
        "1 line".into()
    } else {
        format!("{n} lines")
    }
}

/// Whether a field holds a file or a picture instead of something to read. `encoded` is about the object around it.
pub fn private(key: &str, value: &Value, encoded: bool) -> bool {
    matches!(
        key,
        "originalFile" | "original_file" | "updated_file" | "base64"
    ) || (encoded && key == "data")
        || value
            .as_str()
            .is_some_and(|s| s.starts_with("data:") && s.contains(";base64,"))
}

/// Whether an object of this `type` keeps such data in its `data`.
pub fn encoded(kind: &Value) -> bool {
    matches!(
        kind.as_str(),
        Some("base64" | "image" | "audio" | "document")
    )
}

/// The input of a call as indented JSON, without the files and the pictures in it.
pub fn pretty(input: &Value) -> String {
    let mut clean = input.clone();
    let mut stack = vec![&mut clean];
    while let Some(value) = stack.pop() {
        match value {
            Value::Array(items) => stack.extend(items.iter_mut()),
            Value::Object(fields) => {
                let binary = fields.get("type").is_some_and(encoded);
                fields.retain(|key, value| !private(key, value, binary));
                stack.extend(fields.values_mut());
            }
            _ => {}
        }
    }
    serde_json::to_string_pretty(&clean).unwrap_or_default()
}

/// A part without text is no part.
pub fn add(parts: &mut Vec<NewPart>, format: Format, text: String) {
    if !text.is_empty() {
        parts.push(NewPart {
            format,
            text,
            total: None,
            file: None,
            picture: None,
        });
    }
}

pub fn add_picture(parts: &mut Vec<NewPart>, picture: NewPicture) {
    parts.push(NewPart {
        format: Format::Plain,
        text: String::new(),
        total: None,
        file: None,
        picture: Some(picture),
    });
}

/// What came back, in its order: the pictures, and between them the `words` of the other blocks.
pub fn add_blocks(
    parts: &mut Vec<NewPart>,
    format: Format,
    blocks: &[Value],
    words: impl Fn(&[Value]) -> String,
    picture: impl Fn(&Value) -> Option<NewPicture>,
) {
    let mut from = 0;
    for (at, block) in blocks.iter().enumerate() {
        if let Some(picture) = picture(block) {
            add(parts, format, words(&blocks[from..at]));
            add_picture(parts, picture);
            from = at + 1;
        }
    }
    add(parts, format, words(&blocks[from..]));
}

/// Writes a folder as short as it can be: from the thread's folder, else from the person's.
#[derive(Serialize, Deserialize)]
pub struct Paths {
    pub cwd: PathBuf,
    pub person: Option<PathBuf>,
}

impl Paths {
    pub fn display(&self, path: &Path) -> String {
        if let Ok(relative) = path.strip_prefix(&self.cwd) {
            return relative.to_string_lossy().into_owned();
        }
        if let Some(relative) = self.person.as_ref().and_then(|p| path.strip_prefix(p).ok()) {
            if relative.as_os_str().is_empty() {
                return "~".into();
            }
            return Path::new("~").join(relative).to_string_lossy().into_owned();
        }
        if path == Path::new(".") {
            String::new()
        } else {
            path.to_string_lossy().into_owned()
        }
    }
}
