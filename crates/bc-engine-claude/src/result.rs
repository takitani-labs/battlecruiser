use crate::{blocks, nonempty, picture, questions, string, texts, words};
use bc_engine::{NewPart, plain_output, rows::*};
use bc_proto::{Changed, Format, Status, Tool, ToolKind};
use serde_json::Value;
use std::fmt::Write;

pub(crate) fn exit_code(text: &str) -> Option<u32> {
    let digits: String = text
        .chars()
        .take(9)
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Such as "failed with exit code 3" and "script failed (exit 3)".
pub(crate) fn exit_in(summary: &str) -> Option<u32> {
    let summary = summary.strip_suffix(')').unwrap_or(summary);
    let (_, code) = summary.rsplit_once("exit ")?;
    let code = code.strip_prefix("code ").unwrap_or(code);
    let only = code.bytes().all(|b| b.is_ascii_digit());
    only.then(|| exit_code(code)).flatten()
}

pub(crate) fn finish(
    tool: &mut Tool,
    parts: &mut Vec<NewPart>,
    block: &Value,
    data: &Value,
    meta: &Value,
    file: &str,
) -> Status {
    if string(meta, "call_ended").starts_with("stopped_") {
        tool.note.clear();
        return Status::Stopped;
    }
    let content = &block["content"];
    if block["is_error"] == true {
        let denied = meta["permission_decision"]["decision"] == "reject";
        if denied && tool.kind == ToolKind::Question {
            tool.note = "declined".into();
            return Status::Done;
        }
        let text = texts(content);
        let exit = text
            .strip_prefix("Error: ")
            .unwrap_or(&text)
            .strip_prefix("Exit code ")
            .and_then(exit_code);
        let tagged = text.starts_with("<tool_use_error>");
        tool.note = if let Some(code) = exit {
            format!("exit {code}")
        } else if tagged {
            "not run".into()
        } else if denied {
            "denied".into()
        } else {
            "failed".into()
        };
        if tool.kind == ToolKind::Command && !tagged && !denied {
            let output = if exit.is_some() {
                text.split_once('\n').map_or("", |(_, rest)| rest)
            } else {
                &text
            };
            add(parts, Format::Output, plain_output(output));
        } else {
            add(
                parts,
                Format::Plain,
                text.trim_start_matches("<tool_use_error>")
                    .trim_end_matches("</tool_use_error>")
                    .into(),
            );
        }
        for picture in picture::pictures(content, file, data) {
            add_picture(parts, picture);
        }
        return Status::Failed;
    }
    let asked = parts.len();
    if structured(tool, parts, data).is_some() {
        // The last part of a subagent is its report.
        let last = match tool.kind {
            ToolKind::Agent => parts.split_off(asked.min(parts.len())),
            _ => vec![],
        };
        for picture in picture::pictures(content, file, data) {
            add_picture(parts, picture);
        }
        parts.extend(last);
        return Status::Done;
    }
    let format = match tool.kind {
        ToolKind::Command => Format::Output,
        ToolKind::Agent => Format::Markdown,
        ToolKind::Fetch if tool.name == "WebFetch" => Format::Markdown,
        _ => Format::Plain,
    };
    let words = |blocks: &[Value]| match format {
        Format::Output => plain_output(&words(blocks)),
        _ => words(blocks),
    };
    let picture = |block: &Value| picture::picture(block, file, data);
    add_blocks(parts, format, blocks(content), words, picture);
    Status::Done
}

fn structured(tool: &mut Tool, parts: &mut Vec<NewPart>, data: &Value) -> Option<()> {
    match tool.name.as_str() {
        "Bash" => {
            let stdout = if data["isImage"] == true {
                ""
            } else {
                data["stdout"].as_str()?
            };
            let stderr = string(data, "stderr");
            let mut text = plain_output(stdout);
            if !stderr.is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&plain_output(stderr));
            }
            tool.note = line(&string(data, "returnCodeInterpretation").to_lowercase());
            let file = nonempty(&data["backgroundOutputPath"])
                .or_else(|| nonempty(&data["persistedOutputPath"]));
            if !text.is_empty() || file.is_some() {
                parts.push(NewPart {
                    format: Format::Output,
                    text,
                    total: data["persistedOutputSize"].as_u64(),
                    file: file.map(str::to_owned),
                    picture: None,
                });
            }
        }
        "Read" => read(tool, parts, data)?,
        "Edit" => {
            let (changed, text) = diff(&data["structuredPatch"])?;
            tool.changed = Some(changed);
            add(parts, Format::Diff, text);
        }
        "NotebookEdit" => {
            let source = data["new_source"].as_str()?;
            parts.clear();
            add(parts, Format::Source { from: 1 }, source.into());
        }
        "Write" => {
            let label = match string(data, "type") {
                "create" => "Create",
                "update" => "Rewrite",
                _ => return None,
            };
            let patch = diff(&data["structuredPatch"]);
            if label == "Rewrite"
                && let Some((changed, text)) = patch
            {
                tool.changed = Some(changed);
                add(parts, Format::Diff, text);
            } else {
                let source = data["content"].as_str()?;
                if label == "Create" {
                    tool.note = line_count(source.lines().count());
                }
                add(parts, Format::Source { from: 1 }, source.into());
            }
            tool.label = line(&tool.label.replacen("Write", label, 1));
        }
        "WebFetch" => {
            let result = data["result"].as_str()?;
            if let (Some(code), Some(bytes)) = (data["code"].as_u64(), data["bytes"].as_u64()) {
                tool.note = format!("{code}, {} KB", bytes.saturating_add(512) / 1024);
            }
            add(parts, Format::Markdown, result.into());
        }
        "Agent" | "Task" => {
            if data["status"] != "async_launched" {
                data["content"].as_array()?;
                add(parts, Format::Markdown, texts(&data["content"]));
            }
        }
        "Workflow" if data["status"] == "async_launched" => {}
        "Skill" if tool.kind == ToolKind::Agent => {
            add(parts, Format::Markdown, data["result"].as_str()?.into());
        }
        "AskUserQuestion" => {
            data["questions"].as_array()?;
            data["answers"].as_object()?;
            let (detail, body) = questions::body(data, &data["answers"]);
            tool.detail = line(&detail);
            parts.clear();
            add(parts, Format::Markdown, body);
        }
        "ToolSearch" => {
            let names: Option<Vec<_>> = data["matches"]
                .as_array()?
                .iter()
                .map(Value::as_str)
                .collect();
            add(parts, Format::Plain, names?.join("\n"));
        }
        "TaskStop" => {
            if let Some(command) = nonempty(&data["command"]) {
                tool.detail = line(command);
            }
            return None;
        }
        _ => return None,
    }
    Some(())
}

fn read(tool: &mut Tool, parts: &mut Vec<NewPart>, data: &Value) -> Option<()> {
    tool.note = match string(data, "type") {
        "pdf" | "parts" => "PDF".into(),
        "notebook" => "notebook".into(),
        "text" => {
            let file = &data["file"];
            let text = file["content"].as_str()?;
            let from = u32::try_from(file["startLine"].as_u64()?).ok()?;
            let count = text.lines().count();
            let last = u64::from(from)
                .saturating_add(count as u64)
                .saturating_sub(1);
            let total = file["totalLines"].as_u64()?;
            let mut note = if count == 0
                || (from <= 1
                    && (total <= last || (text.ends_with('\n') && total == last.saturating_add(1))))
            {
                line_count(count)
            } else {
                format!("lines {from}-{last} of {total}")
            };
            if file["truncatedByTokenCap"] == true {
                note.push_str(", cut at the token limit");
            }
            add(parts, Format::Source { from }, text.into());
            note
        }
        _ => return None,
    };
    Some(())
}

fn diff(patch: &Value) -> Option<(Changed, String)> {
    let mut text = String::new();
    let mut changed = Changed {
        added: 0,
        removed: 0,
    };
    for hunk in patch.as_array()? {
        let _ = writeln!(
            text,
            "@@ -{},{} +{},{} @@",
            hunk["oldStart"].as_u64()?,
            hunk["oldLines"].as_u64()?,
            hunk["newStart"].as_u64()?,
            hunk["newLines"].as_u64()?
        );
        for value in hunk["lines"].as_array()? {
            let line = value.as_str()?;
            if line.starts_with('+') {
                changed.added = changed.added.saturating_add(1);
            } else if line.starts_with('-') {
                changed.removed = changed.removed.saturating_add(1);
            }
            text.push_str(line);
            text.push('\n');
        }
    }
    (!text.is_empty()).then_some((changed, text))
}
