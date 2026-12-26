//! What the person typed, without what Claude Code wrote around it.

use bc_engine::plain_output;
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
}

impl Words {
    pub fn read(text: &str) -> Self {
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
    let mut text = text;
    loop {
        let trimmed = text.trim();
        let rest = added.iter().find_map(|tag| {
            let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
            if let Some(rest) = trimmed.strip_prefix(&open) {
                return rest.split_once(&close).map(|(_, rest)| rest);
            }
            let rest = trimmed.strip_suffix(&close)?.rsplit_once(&open)?.0;
            rest.ends_with('\n').then_some(rest)
        });
        match rest {
            Some(rest) => text = rest,
            None => break,
        }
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
        let after = name
            .strip_prefix("pasted_content id=\"")
            .and_then(|s| s.split_once("\">"))
            .filter(|(id, _)| id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        let Some((_, after)) = after else {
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
