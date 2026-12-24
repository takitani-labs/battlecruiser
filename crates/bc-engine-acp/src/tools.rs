use crate::{diff, list, nonempty, string};
use bc_engine::{NewPart, plain_output, rows::*};
use bc_proto::{Ask, Changed, Format, Status, Tool, ToolKind};
use serde_json::Value;
use std::path::Path;

pub(crate) fn is_diff(block: &Value) -> bool {
    block["type"] == "diff"
}

/// A field of the input. The names are lower case and have no underscores: each agent writes them in its own way.
fn field<'a>(call: &'a Value, names: &[&str]) -> &'a str {
    let same = |key: &str, name: &str| {
        key.chars()
            .filter(|c| *c != '_')
            .flat_map(char::to_lowercase)
            .eq(name.chars())
    };
    let input = call["rawInput"].as_object();
    names
        .iter()
        .find_map(|name| {
            input?
                .iter()
                .find(|(key, value)| same(key, name) && nonempty(value).is_some())?
                .1
                .as_str()
        })
        .unwrap_or_default()
}

/// Without an input the title is all there is. OpenCode begins with the name of the tool there.
fn command(call: &Value) -> &str {
    let command = field(call, &["command", "commandline", "cmd"]);
    let title = string(call, "title");
    if command.is_empty() && title != string(call, "name") {
        title
    } else {
        command
    }
}

fn path(call: &Value) -> &str {
    nonempty(&call["locations"][0]["path"])
        .or_else(|| {
            let diff = list(&call["content"]).iter().find(|b| is_diff(b))?;
            nonempty(&diff["path"])
        })
        .unwrap_or_else(|| {
            field(
                call,
                &["path", "filepath", "targetfile", "absolutepath", "file"],
            )
        })
}

pub(crate) fn row(call: &Value, paths: &Paths) -> Tool {
    use ToolKind::*;
    let title = nonempty(&call["title"])
        .or_else(|| nonempty(&call["name"]))
        .unwrap_or("Tool");
    let path = path(call);
    let folder = || {
        let folder = Path::new(path).parent().map(|p| paths.display(p));
        folder.unwrap_or_default()
    };
    let kind = match string(call, "kind") {
        "read" if !field(call, &["pattern"]).is_empty() => "search",
        kind => kind,
    };
    let prompt = field(call, &["prompt"]);
    let task = field(call, &["description", "role"]);
    let (kind, label, detail) = match kind {
        "execute" => {
            let command = command(call);
            (Command, purpose(call, command).into(), command.into())
        }
        "read" if !path.is_empty() => (Read, file_label("Read", path), folder()),
        "edit" if files(call).len() > 1 => {
            (Edit, format!("Edit {} files", files(call).len()), folder())
        }
        "edit" if !path.is_empty() => {
            let whole = !field(call, &["content"]).is_empty();
            let action = if whole { "Write" } else { "Edit" };
            (Edit, file_label(action, path), folder())
        }
        "delete" if !path.is_empty() => (Edit, file_label("Delete", path), folder()),
        "move" if !path.is_empty() => (Edit, file_label("Move", path), folder()),
        "read" => (Read, phrase(title, "Read").into(), String::new()),
        "edit" | "delete" | "move" => (Edit, phrase(title, "Edit").into(), String::new()),
        "search" => {
            let pattern = field(call, &["pattern", "query", "regex"]);
            let place = field(call, &["glob", "include"]);
            let folder = field(call, &["path", "searchpath", "directory"]);
            let folder = paths.display(Path::new(folder));
            let place = if place.is_empty() { &folder } else { place };
            let detail = match pattern {
                "" if title == string(call, "name") => String::new(),
                "" => title.into(),
                _ => with_detail(pattern, place, " in "),
            };
            (Search, "Search".into(), detail)
        }
        "fetch" => match (field(call, &["url"]), field(call, &["query"])) {
            ("", "") => (Fetch, phrase(title, "Fetch").into(), String::new()),
            ("", query) => (Fetch, "Search the web".into(), query.into()),
            (url, _) => (Fetch, with_detail("Fetch", host(url), " "), url.into()),
        },
        _ if !prompt.is_empty() && !task.is_empty() => (
            Agent,
            with_detail("Agent", &line(task), ": "),
            field(call, &["subagenttype", "agent", "typename"]).into(),
        ),
        _ => {
            let detail = field(
                call,
                &[
                    "description",
                    "name",
                    "query",
                    "path",
                    "command",
                    "url",
                    "prompt",
                ],
            );
            let twice = title.contains(detail);
            (Other, title.into(), if twice { "" } else { detail }.into())
        }
    };
    Tool {
        name: nonempty(&call["name"])
            .or(nonempty(&call["kind"]))
            .unwrap_or("other")
            .into(),
        kind,
        label: line(&label),
        detail: line(&detail),
        note: String::new(),
        changed: None,
    }
}

/// A title of one word is the name of a tool.
fn phrase<'a>(title: &'a str, word: &'static str) -> &'a str {
    if title.contains(' ') { title } else { word }
}

/// What a command is for, when the agent says it.
fn purpose<'a>(call: &'a Value, command: &str) -> &'a str {
    let start: String = line(command).chars().take(20).collect();
    let title = string(call, "title");
    // Most write the command there, some with a word before it.
    let title = if title.contains(&start) {
        "Run"
    } else {
        phrase(title, "Run")
    };
    let said = field(call, &["description", "toolsummary"]);
    if said.is_empty() { title } else { said }
}

/// The paths that the call changes, each once.
fn files(call: &Value) -> Vec<&str> {
    let mut files: Vec<&str> = Vec::new();
    for diff in list(&call["content"]).iter().filter(|b| is_diff(b)) {
        let path = string(diff, "path");
        if !files.contains(&path) {
            files.push(path);
        }
    }
    files
}

pub(crate) fn input_parts(tool: &Tool, call: &Value) -> Vec<NewPart> {
    let mut parts = Vec::new();
    let input = &call["rawInput"];
    match tool.kind {
        ToolKind::Command => add(&mut parts, Format::Command, command(call).into()),
        ToolKind::Agent => add(
            &mut parts,
            Format::Markdown,
            field(call, &["prompt"]).into(),
        ),
        ToolKind::Fetch => add(&mut parts, Format::Plain, field(call, &["prompt"]).into()),
        ToolKind::Other if input.as_object().is_some_and(|o| !o.is_empty()) => {
            add(&mut parts, Format::Plain, pretty(input))
        }
        _ => {}
    }
    parts
}

/// How a call ended: its note, and its input with what came of it.
pub(crate) fn end(call: &Value, tool: &mut Tool, paths: &Paths) -> (Status, Vec<NewPart>) {
    let mut parts = input_parts(tool, call);
    let failed = call["status"] == "failed";
    let text = said(call, command(call));
    if tool.kind == ToolKind::Command {
        let code = exit_code(call, failed.then_some(&text)).filter(|code| *code != 0);
        add(&mut parts, Format::Output, plain_output(&text));
        if let Some(code) = code {
            tool.note = format!("exit {code}");
            return (Status::Failed, parts);
        }
    } else if tool.kind == ToolKind::Edit && !failed {
        edited(call, tool, paths, &mut parts);
    } else {
        let format = match tool.kind {
            ToolKind::Agent | ToolKind::Fetch if !failed => Format::Markdown,
            _ => Format::Plain,
        };
        add(&mut parts, format, text);
    }
    if failed {
        tool.note = "failed".into();
        return (Status::Failed, parts);
    }
    (Status::Done, parts)
}

fn edited(call: &Value, tool: &mut Tool, paths: &Paths, parts: &mut Vec<NewPart>) {
    let diffs: Vec<_> = list(&call["content"])
        .iter()
        .filter(|b| is_diff(b))
        .collect();
    let source = match diffs[..] {
        [] => field(call, &["content"]),
        [only] if string(only, "oldText").is_empty() => {
            tool.label = file_label("Create", path(call));
            string(only, "newText")
        }
        _ => "",
    };
    if !source.is_empty() {
        tool.note = line_count(source.lines().count());
        add(parts, Format::Source { from: 1 }, source.into());
        return;
    }
    let files = files(call);
    let mut changed = Changed {
        added: 0,
        removed: 0,
    };
    for file in &files {
        let mut text = String::new();
        for diff in diffs.iter().filter(|diff| string(diff, "path") == *file) {
            let (lines, hunks) = diff::unified(string(diff, "oldText"), string(diff, "newText"));
            changed.added += lines.added;
            changed.removed += lines.removed;
            text.push_str(&hunks);
        }
        if files.len() > 1 && !text.is_empty() {
            add(parts, Format::Plain, paths.display(Path::new(file)));
        }
        add(parts, Format::Diff, text);
    }
    if changed.added + changed.removed > 0 {
        tool.changed = Some(changed);
    } else {
        add(parts, Format::Plain, said(call, ""));
    }
}

/// The text of a call, without what only says the command again.
fn said(call: &Value, command: &str) -> String {
    let mut text = String::new();
    for block in list(&call["content"]) {
        let block = &block["content"];
        let words = nonempty(&block["text"])
            .or_else(|| nonempty(&block["resource"]["text"]))
            .or_else(|| nonempty(&block["uri"]))
            .unwrap_or_default();
        let inner = words.trim_matches(['`', '\n']);
        if inner.is_empty() || (!command.is_empty() && inner == command) {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(words);
    }
    text
}

/// The protocol has no place for it. A failed command can say it in words.
fn exit_code(call: &Value, failed: Option<&String>) -> Option<i64> {
    let output = &call["rawOutput"];
    let inner = output
        .as_str()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or_default();
    [output, &inner]
        .into_iter()
        .flat_map(|output| [&output["exit_code"], &output["metadata"]["exit"]])
        .find_map(Value::as_i64)
        .or_else(|| {
            let text = failed?.to_lowercase();
            let (_, rest) = text.rsplit_once("exit code")?;
            let digits: String = rest
                .trim_start_matches([':', ' '])
                .chars()
                .take(9)
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().ok()
        })
}

pub(crate) fn ask(call: &Value, asked: &Value, paths: &Paths) -> Ask {
    let tool = row(call, paths);
    let (title, subject) = match tool.kind {
        ToolKind::Command => ("Run a command".into(), command(call).into()),
        ToolKind::Edit | ToolKind::Read if !path(call).is_empty() => {
            (tool.label, path(call).into())
        }
        ToolKind::Other | ToolKind::Agent => {
            let input = &call["rawInput"];
            let input = if input.is_null() {
                String::new()
            } else {
                pretty(input)
            };
            (format!("Use {}", tool.label), input)
        }
        _ => (tool.label, tool.detail),
    };
    let reason = said(asked, &subject);
    Ask::Approval {
        title,
        subject,
        reason: if reason.is_empty() {
            field(call, &["description", "toolsummary"]).into()
        } else {
            reason
        },
    }
}
