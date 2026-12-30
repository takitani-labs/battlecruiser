//! Bookmark synchronization via Chrome CDP (default) or a configured external shell command.

use super::url;
use crate::sign_in::last_line;
use bc_engine::{Env, find_program};
use bc_proto::{CallError, ErrorCode, Millis};
use serde_json::Value;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;

const SLOWEST: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedLink {
    pub url: String,
    pub title: String,
    pub author: String,
    pub body: String,
    pub expanded_urls: Vec<String>,
    pub note: String,
    pub created_at: Option<Millis>,
    pub needs_enrich: bool,
}

fn fault(message: impl Into<String>) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: message.into(),
    }
}

pub async fn run_command(
    env: &Env,
    command: &str,
    max_items: u32,
) -> Result<Vec<ImportedLink>, CallError> {
    let command = command.trim();
    if command.is_empty() {
        return Err(CallError {
            code: ErrorCode::NotFound,
            message: "No sync command is set. Configure Links in Settings.".into(),
        });
    }
    #[cfg(windows)]
    let (prog, flag) = ("cmd", "/C");
    #[cfg(not(windows))]
    let (prog, flag) = ("sh", "-c");

    let shell =
        find_program(prog, "", &[], env).map_err(|_| fault(format!("{prog} is not installed.")))?;
    let child = Command::new(shell)
        .args([flag, command])
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env("BATTLECRUISER_LINKS_MAX", max_items.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| fault(e.to_string()))?;

    let out = timeout(SLOWEST, child.wait_with_output())
        .await
        .map_err(|_| fault("The bookmark sync command took too long."))?
        .map_err(|e| fault(e.to_string()))?;
    if !out.status.success() {
        let why = last_line(&out.stderr)
            .or_else(|| last_line(&out.stdout))
            .unwrap_or_else(|| format!("The bookmark sync command ended with {}.", out.status));
        return Err(fault(why));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_output(&stdout, max_items as usize)
}

pub fn parse_output(stdout: &str, max_items: usize) -> Result<Vec<ImportedLink>, CallError> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(vec![]);
    }
    let mut items = Vec::new();
    if trimmed.starts_with('[') {
        let array: Vec<Value> = serde_json::from_str(trimmed)
            .map_err(|e| fault(format!("Sync command returned invalid JSON array: {e}")))?;
        for value in array {
            if let Some(item) = parse_value(&value) {
                items.push(item);
                if items.len() >= max_items {
                    break;
                }
            }
        }
        return Ok(items);
    }
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('{') {
            let value: Value = serde_json::from_str(line)
                .map_err(|e| fault(format!("Sync command returned invalid JSON line: {e}")))?;
            if let Some(item) = parse_value(&value) {
                items.push(item);
            }
        } else if let Some(norm) = url::normalize(line) {
            items.push(ImportedLink {
                url: norm.url,
                title: String::new(),
                author: String::new(),
                body: String::new(),
                expanded_urls: vec![],
                note: String::new(),
                created_at: None,
                needs_enrich: true,
            });
        }
        if items.len() >= max_items {
            break;
        }
    }
    Ok(items)
}

fn parse_value(value: &Value) -> Option<ImportedLink> {
    if let Some(raw) = value.as_str() {
        let norm = url::normalize(raw)?;
        return Some(ImportedLink {
            url: norm.url,
            title: String::new(),
            author: String::new(),
            body: String::new(),
            expanded_urls: vec![],
            note: String::new(),
            created_at: None,
            needs_enrich: true,
        });
    }
    let obj = value.as_object()?;
    let raw_url = obj
        .get("url")
        .or_else(|| obj.get("link"))
        .and_then(Value::as_str)?;
    let norm = url::normalize(raw_url)?;
    let title = str_field(obj, &["title"]);
    let author = str_field(obj, &["author", "handle", "username"]);
    let body = str_field(obj, &["body", "text", "content"]);
    let note = str_field(obj, &["note"]);
    let expanded_urls = obj
        .get("expanded_urls")
        .or_else(|| obj.get("links"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let created_at = obj.get("created_at").and_then(|v| {
        v.as_i64()
            .map(|n| if n < 10_000_000_000 { n * 1000 } else { n })
    });
    let needs_enrich = body.is_empty() && title.is_empty();
    Some(ImportedLink {
        url: norm.url,
        title,
        author,
        body,
        expanded_urls,
        note,
        created_at,
        needs_enrich,
    })
}

fn str_field(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> String {
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jsonl_json_array_and_plain_urls() {
        let jsonl = r#"
{"url":"https://x.com/a/status/1","author":"@a","text":"hello world","links":["https://github.com/a/b"]}
https://example.com/article?utm_source=x
"#;
        let items = parse_output(jsonl, 50).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].url, "https://x.com/a/status/1");
        assert_eq!(items[0].author, "@a");
        assert_eq!(items[0].body, "hello world");
        assert_eq!(items[0].expanded_urls, vec!["https://github.com/a/b"]);
        assert!(!items[0].needs_enrich);
        assert_eq!(items[1].url, "https://example.com/article");
        assert!(items[1].needs_enrich);

        let arr = r#"[{"url":"https://x.com/b/status/2","title":"Post B"}]"#;
        let items = parse_output(arr, 50).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Post B");
    }
}
