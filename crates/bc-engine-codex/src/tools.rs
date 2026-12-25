use crate::{changes, command, list, nonempty, string};
use bc_engine::{NewPart, rows::*};
use bc_proto::{Format, Status, Tool, ToolKind};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

pub(crate) struct Shown {
    pub tool: Tool,
    pub parts: Vec<NewPart>,
    pub status: Status,
}

pub(crate) fn tool(name: &str, kind: ToolKind, label: &str, detail: &str) -> Tool {
    Tool {
        name: name.into(),
        kind,
        label: line(label),
        detail: line(detail),
        note: String::new(),
        changed: None,
    }
}

/// An item of Codex as a row, with everything there is to read in it. The output comes when it is `done`.
pub(crate) fn show(item: &Value, done: bool, paths: &Paths) -> Shown {
    let name = string(item, "type");
    let state = string(item, "status");
    let mut shown = Shown {
        tool: tool(name, ToolKind::Other, name, ""),
        parts: vec![],
        status: match state {
            _ if !done => Status::Running,
            "failed" | "declined" => Status::Failed,
            _ => Status::Done,
        },
    };
    let row = &mut shown.tool;
    match name {
        "commandExecution" => command::show(item, done, paths, &mut shown),
        "fileChange" => changes::show(item, done, paths, &mut shown),
        "mcpToolCall" => mcp(item, &mut shown),
        "webSearch" => web(item, row),
        "imageView" => {
            let path = string(item, "path");
            let folder = Path::new(path).parent().map(|p| paths.display(p));
            row.kind = ToolKind::Read;
            row.label = file_label("Read", path);
            row.detail = folder.unwrap_or_default();
            row.note = "image".into();
        }
        "imageGeneration" => {
            row.label = "Make a picture".into();
            row.detail = string(item, "revisedPrompt").into();
            let file = string(item, "savedPath").into();
            add(&mut shown.parts, Format::Plain, file);
        }
        "sleep" => {
            let time = Duration::from_millis(item["durationMs"].as_u64().unwrap_or_default());
            row.label = "Wait".into();
            row.detail = format!("{time:?}");
        }
        _ => {
            if let Some(tool) = nonempty(&item["tool"]) {
                row.label = tool.into();
            }
            let mut input = item.clone();
            if let Some(fields) = input.as_object_mut() {
                let known = ["type", "id", "status", "startedAtMs", "completedAtMs"];
                fields.retain(|key, value| !known.contains(&key.as_str()) && !value.is_null());
            }
            add(&mut shown.parts, Format::Plain, pretty(&input));
        }
    }
    let row = &mut shown.tool;
    row.label = line(&row.label);
    row.detail = line(&row.detail);
    if shown.status == Status::Failed && (row.note.is_empty() || state == "declined") {
        row.note = if state == "declined" {
            "denied".into()
        } else {
            "failed".into()
        };
    }
    shown
}

fn mcp(item: &Value, shown: &mut Shown) {
    let (server, name) = (string(item, "server"), string(item, "tool"));
    let input = &item["arguments"];
    let first = input
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, value)| !private(key, value, encoded(&input["type"])))
        .filter_map(|(_, value)| nonempty(value))
        .find(|s| !s.contains(['\n', '\r']) && s.chars().nth(200).is_none());
    shown.tool = tool(
        &format!("mcp__{server}__{name}"),
        ToolKind::Other,
        &format!("{server}: {name}"),
        first.unwrap_or_default(),
    );
    if input.is_object() {
        add(&mut shown.parts, Format::Plain, pretty(input));
    }
    let result = &item["result"];
    let texts: Vec<_> = list(&result["content"])
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect();
    let text = if let Some(error) = nonempty(&item["error"]["message"]) {
        error.into()
    } else if texts.is_empty() && result["structuredContent"].is_object() {
        pretty(&result["structuredContent"])
    } else {
        texts.join("\n")
    };
    add(&mut shown.parts, Format::Plain, text);
}

fn web(item: &Value, row: &mut Tool) {
    let action = &item["action"];
    let url = string(action, "url");
    let detail = match (string(action, "type"), nonempty(&action["pattern"])) {
        ("findInPage", Some(pattern)) => with_detail(pattern, url, " in "),
        ("openPage", _) => url.into(),
        _ => string(item, "query").into(),
    };
    row.kind = ToolKind::Fetch;
    row.label = if url.is_empty() {
        "Search the web".into()
    } else {
        with_detail("Fetch", host(url), " ")
    };
    row.detail = detail;
}
