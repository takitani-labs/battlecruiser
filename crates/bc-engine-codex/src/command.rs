use crate::{list, nonempty, string, tools::Shown};
use bc_engine::{plain_output, rows::*};
use bc_proto::{Format, Status, ToolKind};
use serde_json::Value;
use std::path::Path;

/// What the agent wrote. Codex reports it quoted, as an argument of the shell that runs it.
pub(crate) fn script(command: &str) -> String {
    if let Some(words) = shlex::split(command)
        && let Ok([shell, flag, script]) = <[String; 3]>::try_from(words)
        && matches!(flag.as_str(), "-lc" | "-c")
        && shell.ends_with("sh")
    {
        return script;
    }
    command.into()
}

/// The number of the first line that is printed, for a command that prints lines of one file and nothing else.
fn first_line(script: &str) -> Option<u32> {
    let words = shlex::split(script)?;
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["cat" | "head", _] | ["head", "-n", _, _] => Some(1),
        ["sed", "-n", range, _] => range.strip_suffix('p')?.split(',').next()?.parse().ok(),
        _ => None,
    }
}

/// Of more, Codex takes out the middle and says how much in its place.
const WHOLE: usize = 1 << 20;

fn taken_out(output: &str) -> Option<u64> {
    let (before, _) = output.split_once(" bytes omitted ...")?;
    before.rsplit_once(' ')?.1.parse().ok()
}

pub(crate) fn show(item: &Value, done: bool, paths: &Paths, shown: &mut Shown) {
    let Shown {
        tool,
        parts,
        status,
    } = shown;
    let script = script(string(item, "command"));
    (tool.kind, tool.label) = (ToolKind::Command, "Run".into());
    tool.detail.clone_from(&script);
    // Of a command that does several things only the whole says enough.
    if let [action] = list(&item["commandActions"]) {
        let path = nonempty(&action["path"]);
        let place = |path: Option<&str>| paths.display(Path::new(path.unwrap_or(".")));
        let row = match string(action, "type") {
            "read" => path.or(nonempty(&action["name"])).map(|path| {
                let folder = Path::new(path).parent().and_then(Path::to_str);
                let folder = place(folder.filter(|f| !f.is_empty()));
                (ToolKind::Read, file_label("Read", path), folder)
            }),
            "search" => nonempty(&action["query"]).map(|query| {
                let detail = with_detail(query, &place(path), " in ");
                (ToolKind::Search, "Search".into(), detail)
            }),
            "listFiles" => Some((ToolKind::Search, "List files".into(), place(path))),
            _ => None,
        };
        if let Some(row) = row {
            (tool.kind, tool.label, tool.detail) = row;
        }
    }
    let output = string(item, "aggregatedOutput");
    let cut = output.len() > WHOLE;
    let from = first_line(&script).filter(|_| tool.kind == ToolKind::Read && !cut);
    let whole = script.starts_with("cat ");
    if from.is_none() || *status == Status::Failed {
        add(parts, Format::Command, script);
    }
    if !done {
        return;
    }
    let output = plain_output(output);
    let code = item["exitCode"].as_i64().filter(|code| *code > 0);
    if tool.kind == ToolKind::Search && code == Some(1) && output.trim().is_empty() {
        tool.note = "no matches found".into();
        *status = Status::Done;
        return;
    }
    if let Some(code) = code {
        tool.note = format!("exit {code}");
    }
    let format = match from.filter(|_| *status == Status::Done) {
        Some(from) => {
            let count = output.lines().count();
            tool.note = if whole || count == 0 {
                line_count(count)
            } else {
                let last = u64::from(from).saturating_add(count as u64);
                format!("lines {from}-{}", last.saturating_sub(1))
            };
            Format::Source { from }
        }
        None => Format::Output,
    };
    let out = taken_out(&output).filter(|_| cut);
    let total = out.map(|out| out.saturating_add(output.len() as u64));
    add(parts, format, output);
    if let Some(part) = parts.last_mut() {
        part.total = total;
    }
}
