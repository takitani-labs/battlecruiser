//! What the person typed, without what Claude Code wrote around it.

use bc_engine::{nonempty, plain_output};
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub(crate) enum Words {
    Typed(String),
    /// Claude Code ran it by itself.
    Ran(String),
    /// What such a command wrote.
    Printed(String),
    Interrupted,
    /// Something in the background has news.
    News(String),
    /// Another session wrote it, or Claude Code did to go on by itself.
    Foreign,
}

impl Words {
    /// The origin is what the file says of it.
    pub fn read(text: &str, origin: &Value) -> Self {
        let trimmed = text.trim();
        if matches!(
            trimmed,
            "[Request interrupted by user]" | "[Request interrupted by user for tool use]"
        ) {
            return Self::Interrupted;
        }
        if trimmed.starts_with("<task-notification>") {
            return Self::News(trimmed.into());
        }
        let foreign = match nonempty(&origin["kind"]) {
            Some(kind) => kind != "human",
            // Files of older versions say it only in words.
            None => trimmed.starts_with("Another Claude session sent a message:"),
        };
        if foreign {
            return Self::Foreign;
        }
        let printed = [
            ("local-command-stdout", false),
            ("local-command-stderr", false),
            ("bash-stdout", true),
            ("bash-stderr", true),
        ];
        if printed.iter().any(|(tag, _)| opens(trimmed, tag)) {
            let output = printed.iter().filter_map(|(tag, escaped)| {
                let text = plain_output(inside(trimmed, tag)?);
                Some(if *escaped { unescape(&text) } else { text })
            });
            let output: Vec<_> = output.filter(|s| !s.trim().is_empty()).collect();
            return Self::Printed(output.join("\n"));
        }
        if opens(trimmed, "bash-input")
            && let Some(command) = inside(trimmed, "bash-input")
        {
            return Self::Ran(format!("! {}", command.trim()));
        }
        let prompt = opens(trimmed, "command-message");
        if (prompt || opens(trimmed, "command-name"))
            && let Some(name) = inside(trimmed, "command-name")
        {
            let name = name.trim().trim_start_matches('/');
            let args = inside(trimmed, "command-args").unwrap_or_default();
            let typed = format!("/{name} {}", args.trim()).trim_end().into();
            return if prompt {
                Self::Typed(typed)
            } else {
                Self::Ran(typed)
            };
        }
        Self::Typed(typed(text))
    }
}

fn opens(text: &str, tag: &str) -> bool {
    let rest = text.strip_prefix('<').and_then(|s| s.strip_prefix(tag));
    rest.is_some_and(|s| s.starts_with('>'))
}

/// From the first of these tags to the last that closes it.
fn inside<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(&format!("<{tag}>"))?;
    Some(
        rest.rsplit_once(&format!("</{tag}>"))
            .map_or(rest, |(s, _)| s),
    )
}

fn unescape(text: &str) -> String {
    let text = text.replace("&lt;", "<").replace("&gt;", ">");
    text.replace("&amp;", "&")
}

/// Claude Code puts what it has to add before or after the person's own words.
fn typed(text: &str) -> String {
    let added = [
        "system-reminder",
        "user-prompt-submit-hook",
        "ide_opened_file",
        "ide_selection",
        "local-command-caveat",
    ];
    let added = added.map(|tag| (format!("<{tag}>"), format!("</{tag}>")));
    let mut text = text;
    while let Some(rest) = added.iter().find_map(|(open, close)| {
        let rest = text.trim_start().strip_prefix(open)?;
        Some(rest.split_once(close)?.1)
    }) {
        text = rest;
    }
    while let Some(rest) = added.iter().find_map(|(open, close)| {
        let rest = text.trim_end().strip_suffix(close)?;
        let rest = rest.rsplit_once(open)?.0;
        rest.ends_with('\n').then_some(rest)
    }) {
        text = rest;
    }
    unwrap_pasted(text)
}

/// Pasted text stands between two lines that only say so.
fn unwrap_pasted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, tag)) = rest.split_once('<') {
        let (close, name) = match tag.strip_prefix('/') {
            Some(name) => (true, name),
            None => (false, tag),
        };
        let id = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let after = name
            .strip_prefix("pasted_content id=\"")
            .and_then(|s| s.trim_start_matches(id).strip_prefix("\">"));
        let Some(after) = after else {
            out.push_str(before);
            out.push('<');
            rest = tag;
            continue;
        };
        if close {
            out.push_str(before.strip_suffix('\n').unwrap_or(before));
            rest = after;
        } else {
            out.push_str(before);
            rest = after.strip_prefix('\n').unwrap_or(after);
        }
    }
    out.push_str(rest);
    out
}

/// How something in the background ended, in the words of the stream, and the calls that it made.
pub(crate) fn news(text: &str) -> Option<(Value, Option<u32>)> {
    let (head, tail) = text.split_once("<result>").unwrap_or((text, text));
    let report = inside(text, "result");
    let tail = tail.rsplit_once("</result>").map_or(tail, |(_, s)| s);
    let field = |name| inside(head, name).map(str::trim);
    let (task, status) = (field("task-id")?, field("status")?);
    let calls = inside(tail, "tool_uses").and_then(|s| s.trim().parse().ok());
    // A workflow has a result as well, of which the stream says nothing.
    let report = report.filter(|_| status == "completed" && inside(tail, "agent_count").is_none());
    let summary = field("summary").unwrap_or_default();
    let why = summary
        .strip_prefix("Agent \"")
        .and_then(|s| s.split_once("\" failed: "));
    let frame = json!({
        "type": "system",
        "subtype": "task_notification",
        "task_id": task,
        "tool_use_id": field("tool-use-id"),
        "status": status,
        "summary": unescape(report.unwrap_or(why.map_or(summary, |(_, why)| why))),
        "summary_is_report": report.is_some(),
    });
    Some((frame, calls))
}
