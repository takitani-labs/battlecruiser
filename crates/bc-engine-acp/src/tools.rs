use crate::{agents::Agent, diff, list, nonempty, string};
use bc_engine::{NewPart, NewPicture, plain_output, rows::*};
use bc_proto::{Ask, Changed, Format, Status, Tool, ToolKind};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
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

const COMMAND: [&str; 3] = ["command", "commandline", "cmd"];

/// Without an input the title is all there is. OpenCode begins with the name of the tool there.
fn command(call: &Value) -> &str {
    let command = field(call, &COMMAND);
    let title = string(call, "title");
    if command.is_empty() && title != string(call, "name") {
        title
    } else {
        command
    }
}

/// The changes by file, in the order in which they came.
fn changes(call: &Value) -> Vec<(&str, Vec<&Value>)> {
    let mut places = HashMap::new();
    let mut files: Vec<(&str, Vec<&Value>)> = Vec::new();
    for diff in list(&call["content"]).iter().filter(|b| is_diff(b)) {
        let path = string(diff, "path");
        let place = *places.entry(path).or_insert(files.len());
        match files.get_mut(place) {
            Some((_, diffs)) => diffs.push(diff),
            None => files.push((path, vec![diff])),
        }
    }
    files
}

/// The files that the call is about, each once.
fn files(call: &Value) -> Vec<&str> {
    let changed: Vec<_> = changes(call).into_iter().map(|(path, _)| path).collect();
    let mut seen = HashSet::new();
    let located: Vec<_> = list(&call["locations"])
        .iter()
        .filter_map(|location| nonempty(&location["path"]))
        .filter(|path| seen.insert(*path))
        .collect();
    if changed.len() > 1 || (located.is_empty() && !changed.is_empty()) {
        return changed;
    }
    if !located.is_empty() {
        return located;
    }
    let names = ["path", "filepath", "targetfile", "absolutepath", "file"];
    Some(field(call, &names))
        .filter(|path| !path.is_empty())
        .into_iter()
        .collect()
}

/// The whole input as text.
fn input(call: &Value) -> String {
    match &call["rawInput"] {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Object(fields) if fields.is_empty() => String::new(),
        input => pretty(input),
    }
}

pub(crate) fn row(call: &Value, paths: &Paths) -> Tool {
    use ToolKind::*;
    let title = nonempty(&call["title"])
        .or_else(|| nonempty(&call["name"]))
        .unwrap_or("Tool");
    let files = files(call);
    let about = |action: &'static str, files: &[&str]| match files {
        [] => (phrase(title, action).into(), String::new()),
        [path] => {
            let folder = Path::new(path).parent().map(|p| paths.display(p));
            (file_label(action, path), folder.unwrap_or_default())
        }
        _ => (format!("{action} {} files", files.len()), String::new()),
    };
    let kind = match string(call, "kind") {
        "read" if !field(call, &["pattern"]).is_empty() => "search",
        // It runs something else, and the input says what.
        "execute"
            if field(call, &COMMAND).is_empty()
                && !command(call).is_empty()
                && !input(call).is_empty() =>
        {
            "other"
        }
        "" | "other" if !changes(call).is_empty() => "edit",
        kind => kind,
    };
    let prompt = field(call, &["prompt"]);
    let task = field(call, &["description", "role"]);
    let (kind, label, detail) = match kind {
        "execute" => {
            let command = command(call);
            (Command, purpose(call, command).into(), command.into())
        }
        "read" => {
            let (label, detail) = about("Read", &files);
            (Read, label, detail)
        }
        "edit" | "delete" | "move" => {
            let (label, detail) = match kind {
                "delete" => about("Delete", &files),
                // From there to the others.
                "move" => about("Move", files.get(..1).unwrap_or_default()),
                _ if field(call, &["content"]).is_empty() => about("Edit", &files),
                _ => about("Write", &files),
            };
            (Edit, label, detail)
        }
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
            agent_label(task),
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

/// A call in a few words.
pub(crate) fn about(tool: &Tool) -> String {
    if tool.label == "Run" {
        tool.detail.clone()
    } else {
        tool.label.clone()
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

pub(crate) fn input_parts(tool: &Tool, call: &Value) -> Vec<NewPart> {
    let mut parts = Vec::new();
    match tool.kind {
        ToolKind::Command => add(&mut parts, Format::Command, command(call).into()),
        ToolKind::Agent => add(
            &mut parts,
            Format::Markdown,
            field(call, &["prompt"]).into(),
        ),
        ToolKind::Fetch => add(&mut parts, Format::Plain, field(call, &["prompt"]).into()),
        ToolKind::Other => add(&mut parts, Format::Plain, input(call)),
        _ => {}
    }
    parts
}

/// What came of a call: its note, and its input with the result. One that did not end is one that failed.
pub(crate) fn end(
    call: &Value,
    tool: &mut Tool,
    agent: &Agent,
    paths: &Paths,
) -> (Status, Vec<NewPart>) {
    let mut parts = input_parts(tool, call);
    let failed = call["status"] != "completed";
    let known = match tool.kind {
        ToolKind::Command => [command(call), &tool.label],
        _ => ["", ""],
    };
    let blocks = if call["status"] == "in_progress" && call["rawInput"].is_null() {
        // Until the call runs, Kimi writes the input there as it comes.
        &[]
    } else {
        list(&call["content"])
    };
    if tool.kind == ToolKind::Command {
        let text = words(blocks, &known);
        let code = call["exit"].as_i64();
        let code = code.or_else(|| code_in(failed.then_some(&text)?));
        let code = code.filter(|code| *code != 0);
        add(&mut parts, Format::Output, plain_output(&text));
        add_pictures(&mut parts, blocks);
        if let Some(code) = code {
            tool.note = format!("exit {code}");
            return (Status::Failed, parts);
        }
    } else if tool.kind == ToolKind::Edit && !failed {
        edited(call, tool, agent, paths, &mut parts);
        add_pictures(&mut parts, blocks);
    } else {
        let format = match tool.kind {
            ToolKind::Agent | ToolKind::Fetch if !failed => Format::Markdown,
            _ => Format::Plain,
        };
        add_blocks(&mut parts, format, blocks, |b| words(b, &known), picture);
        if let Some(file) = looked_at(call, tool).filter(|_| !failed) {
            tool.note = "image".into();
            if parts.iter().all(|part| part.picture.is_none()) {
                add_picture(&mut parts, NewPicture::Named(paths.cwd.join(file)));
            }
        }
    }
    if failed {
        tool.note = "failed".into();
        return (Status::Failed, parts);
    }
    (Status::Done, parts)
}

fn edited(call: &Value, tool: &mut Tool, agent: &Agent, paths: &Paths, parts: &mut Vec<NewPart>) {
    let changes = changes(call);
    let source = match &changes[..] {
        [] => field(call, &["content"]),
        [(path, diffs)] => match diffs[..] {
            [only] if string(only, "oldText").is_empty() => {
                tool.label = file_label("Create", path);
                string(only, "newText")
            }
            _ => "",
        },
        _ => "",
    };
    if !source.is_empty() {
        tool.note = line_count(source.lines().count());
        add(parts, Format::Source { from: 1 }, source.into());
        return;
    }
    let mut changed = Changed {
        added: 0,
        removed: 0,
    };
    for (file, diffs) in &changes {
        let mut text = String::new();
        for diff in diffs {
            let (old, new) = (string(diff, "oldText"), string(diff, "newText"));
            let (lines, hunks) = diff::unified(old, new, skipped(diff, agent));
            changed.added += lines.added;
            changed.removed += lines.removed;
            text.push_str(&hunks);
        }
        if changes.len() > 1 && !text.is_empty() {
            add(parts, Format::Plain, paths.display(Path::new(file)));
        }
        add(parts, Format::Diff, text);
    }
    if changed.added + changed.removed > 0 {
        tool.changed = Some(changed);
    } else {
        add(parts, Format::Plain, said(call, &[]));
    }
}

/// The protocol has no place for the line where a part of a file begins. Grok adds it.
fn skipped(diff: &Value, agent: &Agent) -> Option<usize> {
    let line = diff["_meta"]["details"][0]["old_line"].as_u64();
    line.map(|line| line.saturating_sub(1).min(u32::MAX.into()) as usize)
        .or((!agent.excerpts).then_some(0))
}

/// The picture that a call read. Most agents say nothing about it but the name of the file.
fn looked_at<'a>(call: &'a Value, tool: &Tool) -> Option<&'a str> {
    let files = files(call);
    let ([file], ToolKind::Read) = (&files[..], tool.kind) else {
        return None;
    };
    let end = Path::new(file).extension()?.to_str()?.to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp"]
        .contains(&end.as_str())
        .then_some(*file)
}

fn add_pictures(parts: &mut Vec<NewPart>, blocks: &[Value]) {
    for picture in blocks.iter().filter_map(picture) {
        add_picture(parts, picture);
    }
}

fn picture(block: &Value) -> Option<NewPicture> {
    let content = &block["content"];
    let (source, data) = match string(content, "type") {
        "image" => (content, "data"),
        "resource" if string(&content["resource"], "mimeType").starts_with("image/") => {
            (&content["resource"], "blob")
        }
        _ => return None,
    };
    Some(NewPicture::Sent {
        base64: source[data].as_str()?.into(),
        media_type: string(source, "mimeType").into(),
        file: nonempty(&source["uri"]).map(str::to_owned),
        original: None,
    })
}

/// The text of a call, without the blocks that only say again what is `known`.
pub(crate) fn said(call: &Value, known: &[&str]) -> String {
    words(list(&call["content"]), known)
}

fn words(blocks: &[Value], known: &[&str]) -> String {
    let bare = |text: &str| text.trim_matches(['`', '\n']).to_owned();
    let known: Vec<_> = known.iter().map(|text| bare(text)).collect();
    let mut text = String::new();
    for block in blocks {
        let block = &block["content"];
        if block["type"] == "image" {
            continue;
        }
        let words = nonempty(&block["text"])
            .or_else(|| nonempty(&block["resource"]["text"]))
            .or_else(|| nonempty(&block["uri"]))
            .unwrap_or_default();
        let inner = words.trim_matches(['`', '\n']);
        if inner.is_empty() || known.iter().any(|text| text == inner) {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(words);
    }
    text
}

/// The protocol has no place for it. Some agents say it in what they add.
pub(crate) fn exit_code(output: &Value) -> Option<i64> {
    [&output["exit_code"], &output["metadata"]["exit"]]
        .into_iter()
        .find_map(Value::as_i64)
}

/// Others say it in words.
fn code_in(text: &str) -> Option<i64> {
    let text = text.to_lowercase();
    let (_, rest) = text.rsplit_once("exit code")?;
    let digits: String = rest
        .trim_start_matches([':', ' '])
        .chars()
        .take(9)
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

pub(crate) fn ask(call: &Value, asked: &Value, paths: &Paths) -> Ask {
    let tool = row(call, paths);
    let (title, subject) = match tool.kind {
        ToolKind::Command => ("Run a command".into(), command(call).into()),
        ToolKind::Edit | ToolKind::Read if !files(call).is_empty() => {
            (tool.label, files(call).join("\n"))
        }
        ToolKind::Other | ToolKind::Agent => (format!("Use {}", tool.label), input(call)),
        _ => (tool.label, tool.detail),
    };
    let reason = said(asked, &[&subject]);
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
