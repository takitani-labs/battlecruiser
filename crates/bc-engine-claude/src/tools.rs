use crate::{nonempty, questions, string};
use bc_engine::{NewPart, rows::*};
use bc_proto::{Format, Tool, ToolKind};
use serde_json::Value;
use std::path::Path;

pub(crate) fn file_path(input: &Value) -> &str {
    nonempty(&input["notebook_path"]).unwrap_or_else(|| string(input, "file_path"))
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
        "Monitor" if !get("command").is_empty() => (
            Command,
            nonempty(&input["description"]).unwrap_or("Monitor").into(),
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
            agent_label(get("description")),
            get("subagent_type").into(),
        ),
        "Workflow" => (
            Agent,
            nonempty(&input["name"]).map_or("Workflow".into(), agent_label),
            "workflow".into(),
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
        ToolKind::Agent if tool.name == "Workflow" => {
            let script = nonempty(&input["script"]).map_or_else(|| pretty(input), str::to_owned);
            if input.is_object() {
                add(&mut parts, Format::Source { from: 1 }, script);
            }
        }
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
