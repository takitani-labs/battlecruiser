use crate::{list, string, tools::Shown};
use bc_engine::rows::*;
use bc_proto::{Changed, Format, ToolKind};
use serde_json::Value;
use std::fmt::Write;
use std::path::Path;

pub(crate) fn show(item: &Value, done: bool, paths: &Paths, shown: &mut Shown) {
    let Shown { tool, parts, .. } = shown;
    tool.kind = ToolKind::Edit;
    let changes = list(&item["changes"]);
    let mut changed = Changed {
        added: 0,
        removed: 0,
    };
    for change in changes {
        let (added, removed) = match string(&change["kind"], "type") {
            "add" => (lines(change), 0),
            "delete" => (0, lines(change)),
            _ => (signed(change, '+'), signed(change, '-')),
        };
        changed.added = changed.added.saturating_add(added);
        changed.removed = changed.removed.saturating_add(removed);
    }
    if let [change] = changes {
        let path = Path::new(string(change, "path"));
        let folder = path.parent().map(|p| paths.display(p)).unwrap_or_default();
        let action = match (string(&change["kind"], "type"), moved(change)) {
            ("add", _) => "Create",
            ("delete", _) => "Delete",
            (_, Some(_)) => "Move",
            _ => "Edit",
        };
        tool.label = file_label(action, string(change, "path"));
        tool.detail = match moved(change) {
            Some(to) => format!("to {}", paths.display(Path::new(to))),
            None => folder,
        };
        if action == "Create" {
            tool.note = line_count(changed.added as usize);
        }
        if !done {
            return;
        }
        if action == "Create" {
            let source = string(change, "diff").into();
            add(parts, Format::Source { from: 1 }, source);
            return;
        }
        if action != "Delete" {
            add(parts, Format::Diff, hunks(change).into());
        }
    } else {
        tool.label = format!("Edit {} files", changes.len());
        let names = changes.iter().map(|c| name(c, paths)).collect::<Vec<_>>();
        tool.detail = names.join(", ");
        if !done {
            return;
        }
        // A part has no name of its own. What stands before the first hunk is not taken for a line of the file.
        for (change, name) in changes.iter().zip(names) {
            let text = match string(&change["kind"], "type") {
                "add" => {
                    let mut text = format!("{name} (new)\n@@ -0,0 +1,{} @@\n", lines(change));
                    for line in string(change, "diff").lines() {
                        let _ = writeln!(text, "+{line}");
                    }
                    text
                }
                "delete" => format!("{name} (deleted)"),
                _ => format!("{name}\n{}", hunks(change)),
            };
            add(parts, Format::Diff, text);
        }
    }
    tool.changed = Some(changed);
}

fn moved(change: &Value) -> Option<&str> {
    change["kind"]["move_path"].as_str()
}

fn name(change: &Value, paths: &Paths) -> String {
    let path = paths.display(Path::new(string(change, "path")));
    match moved(change) {
        Some(to) => format!("{path} to {}", paths.display(Path::new(to))),
        None => path,
    }
}

/// Codex writes the new place of a file below its hunks.
fn hunks(change: &Value) -> &str {
    let diff = string(change, "diff");
    let place = diff.rfind("\n\nMoved to: ");
    let end = place.filter(|_| moved(change).is_some());
    end.and_then(|at| diff.get(..at)).unwrap_or(diff)
}

fn lines(change: &Value) -> u32 {
    let count = string(change, "diff").lines().count();
    count.try_into().unwrap_or(u32::MAX)
}

fn signed(change: &Value, sign: char) -> u32 {
    let lines = hunks(change).lines();
    let count = lines.filter(|line| line.starts_with(sign)).count();
    count.try_into().unwrap_or(u32::MAX)
}
