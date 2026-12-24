use crate::{launch::Paths, nonempty, questions, string};
use bc_engine::NewPart;
use bc_proto::{Format, Tool, ToolKind};
use serde_json::Value;
use std::path::Path;

pub(crate) fn line(text: &str) -> String {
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

pub(crate) fn file_path(input: &Value) -> &str {
    nonempty(&input["notebook_path"]).unwrap_or_else(|| string(input, "file_path"))
}

fn with_detail(label: &str, detail: &str, separator: &str) -> String {
    if detail.trim().is_empty() {
        label.into()
    } else {
        format!("{label}{separator}{detail}")
    }
}

pub(crate) fn file_label(label: &str, path: &str) -> String {
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    line(&with_detail(label, name, " "))
}

fn host(url: &str) -> &str {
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

fn private(key: &str, value: &Value, encoded: bool) -> bool {
    matches!(
        key,
        "originalFile" | "original_file" | "updated_file" | "base64"
    ) || (encoded && key == "data")
        || value
            .as_str()
            .is_some_and(|s| s.starts_with("data:") && s.contains(";base64,"))
}

fn encoded(kind: &Value) -> bool {
    matches!(
        kind.as_str(),
        Some("base64" | "image" | "audio" | "document")
    )
}

pub(crate) fn pretty(input: &Value) -> String {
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

pub(crate) fn row(name: &str, input: &Value, paths: &Paths) -> Tool {
    use ToolKind::*;
    let get = |key| string(input, key);
    let mut note = String::new();
    let (kind, label, detail) = match name {
        "Bash" => (
            Command,
            nonempty(&input["description"]).unwrap_or("Run").into(),
            get("command").into(),
        ),
        "Read" | "Edit" | "Write" | "NotebookEdit" => {
            let path = file_path(input);
            let folder = Path::new(path)
                .parent()
                .map(|p| paths.display(p))
                .unwrap_or_default();
            let action = if name == "NotebookEdit" {
                if let mode @ ("insert" | "delete") = get("edit_mode") {
                    note = mode.into();
                }
                "Edit"
            } else {
                name
            };
            (
                if name == "Read" { Read } else { Edit },
                file_label(action, path),
                folder,
            )
        }
        "Grep" | "Glob" => {
            let label = if name == "Grep" {
                "Search"
            } else {
                "Find files"
            };
            let path = paths.display(Path::new(get("path")));
            let location = nonempty(&input["glob"]).unwrap_or(&path);
            (
                Search,
                label.into(),
                with_detail(get("pattern"), location, " in "),
            )
        }
        "WebFetch" => (
            Fetch,
            with_detail("Fetch", host(get("url")), " "),
            get("url").into(),
        ),
        "WebSearch" => (Fetch, "Search the web".into(), get("query").into()),
        "Agent" | "Task" => (
            Agent,
            with_detail("Agent", &line(get("description")), ": "),
            get("subagent_type").into(),
        ),
        "AskUserQuestion" => (Question, questions::label(input), String::new()),
        _ => {
            let (label, detail) = match name {
                "Skill" => ("Skill".into(), get("skill")),
                "ToolSearch" => ("Load tools".into(), get("query")),
                "SendMessage" => (
                    "Message".into(),
                    nonempty(&input["summary"]).unwrap_or(get("to")),
                ),
                "TaskStop" => ("Stop background task".into(), get("task_id")),
                "TaskOutput" => ("Read background output".into(), get("task_id")),
                "Monitor" => ("Monitor".into(), get("description")),
                "Workflow" => ("Workflow".into(), get("name")),
                _ => other(name, input),
            };
            (Other, label, detail.into())
        }
    };
    Tool {
        name: name.into(),
        kind,
        label: line(&label),
        detail: line(&detail),
        note,
        changed: None,
    }
}

fn other<'a>(name: &str, input: &'a Value) -> (String, &'a str) {
    if let Some((server, tool)) = name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        let arg = input
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, value)| !private(key, value, encoded(&input["type"])))
            .filter_map(|(_, value)| nonempty(value))
            .find(|s| !s.contains(['\n', '\r']) && s.chars().nth(200).is_none());
        return (format!("{server}: {tool}"), arg.unwrap_or_default());
    }
    let detail = [
        "subject",
        "description",
        "title",
        "name",
        "query",
        "path",
        "file_path",
        "command",
        "url",
        "prompt",
    ]
    .into_iter()
    .find_map(|key| nonempty(&input[key]).filter(|_| !private(key, &input[key], false)))
    .unwrap_or_default();
    (name.into(), detail)
}

pub(crate) fn add(parts: &mut Vec<NewPart>, format: Format, text: String) {
    if !text.is_empty() {
        parts.push(NewPart {
            format,
            text,
            total: None,
            file: None,
        });
    }
}

pub(crate) fn input_parts(tool: &Tool, input: &Value) -> Vec<NewPart> {
    let mut parts = Vec::new();
    match tool.kind {
        ToolKind::Command => add(&mut parts, Format::Command, string(input, "command").into()),
        ToolKind::Edit if tool.name == "NotebookEdit" => add(
            &mut parts,
            Format::Source { from: 1 },
            string(input, "new_source").into(),
        ),
        ToolKind::Fetch => add(&mut parts, Format::Plain, string(input, "prompt").into()),
        ToolKind::Agent => add(&mut parts, Format::Markdown, string(input, "prompt").into()),
        ToolKind::Question => add(
            &mut parts,
            Format::Markdown,
            questions::body(input, &Value::Null).1,
        ),
        ToolKind::Other if input.is_object() => add(&mut parts, Format::Plain, pretty(input)),
        _ => {}
    }
    parts
}
