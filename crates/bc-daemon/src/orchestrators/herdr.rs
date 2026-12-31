//! Read-only reader for Herdr workspaces, tabs and panes.
//!
//! Queries `herdr.sock` with a short timeout when Herdr is running so live terminal titles, agent
//! statuses and panes without a saved `agent_session` are included, and falls back to `session.json`
//! when Herdr is stopped.

use super::{Catalog, Resolved, finish_source, folder_name, normalize_path};
use bc_proto::{Source, SourceGroup};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
const SOCKET_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
#[cfg(unix)]
const MAX_SNAPSHOT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SESSION_FILE_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn has_state(dir: &Path) -> bool {
    if has_dir_state(dir) {
        return true;
    }
    let sessions = dir.join("sessions");
    let Ok(entries) = fs::read_dir(sessions) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| entry.path().is_dir() && has_dir_state(&entry.path()))
}

fn has_dir_state(dir: &Path) -> bool {
    dir.join("session.json").is_file() || dir.join("herdr.sock").exists()
}

pub(crate) fn read(dir: &Path, catalog: &Catalog<'_>) -> Result<Option<Source>, String> {
    let mut dirs: Vec<(Option<String>, PathBuf)> = Vec::new();
    if has_dir_state(dir) {
        dirs.push((None, dir.to_path_buf()));
    }
    if let Ok(entries) = fs::read_dir(dir.join("sessions")) {
        let mut named: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_dir() || !has_dir_state(&path) {
                    return None;
                }
                let name = entry.file_name().to_str()?.to_owned();
                Some((Some(name), path))
            })
            .collect();
        named.sort_by(|a, b| a.0.cmp(&b.0));
        dirs.extend(named);
    }

    let mut groups = Vec::new();
    let mut imported = 0usize;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut errors = Vec::new();

    for (session_name, sub) in dirs {
        match read_one(&sub, session_name.as_deref(), catalog, &mut seen) {
            Ok((sub_groups, sub_imported)) => {
                groups.extend(sub_groups);
                imported += sub_imported;
            }
            Err(why) => errors.push(why),
        }
    }

    if groups.is_empty() && imported == 0 && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    Ok(finish_source("herdr", "Herdr", groups, imported))
}

fn read_one(
    dir: &Path,
    session_name: Option<&str>,
    catalog: &Catalog<'_>,
    seen: &mut HashSet<(String, String)>,
) -> Result<(Vec<SourceGroup>, usize), String> {
    let saved = read_saved(&dir.join("session.json"));
    #[cfg(unix)]
    if let Some(snapshot) = read_live_snapshot(&dir.join("herdr.sock")) {
        let ws_cwds = saved
            .as_ref()
            .ok()
            .and_then(|s| s.as_ref())
            .map(saved_workspace_cwds)
            .unwrap_or_default();
        return Ok(from_live_snapshot(
            snapshot,
            &ws_cwds,
            session_name,
            catalog,
            seen,
        ));
    }
    match saved {
        Ok(Some(saved)) => Ok(from_saved(saved, session_name, catalog, seen)),
        Ok(None) => Ok((Vec::new(), 0)),
        Err(why) => Err(why),
    }
}

fn read_saved(path: &Path) -> Result<Option<SavedSession>, String> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    if meta.len() > MAX_SESSION_FILE_BYTES {
        return Err(format!("{}: session file is too large", path.display()));
    }
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(unix)]
fn read_live_snapshot(socket_path: &Path) -> Option<LiveSnapshot> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixStream;

    if !socket_path.exists() {
        return None;
    }
    let mut stream = UnixStream::connect(socket_path).ok()?;
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));
    stream
        .write_all(b"{\"id\":\"battlecruiser\",\"method\":\"session.snapshot\",\"params\":{}}\n")
        .ok()?;
    let mut line = Vec::new();
    let mut reader = BufReader::new(stream.take(MAX_SNAPSHOT_BYTES));
    let n = reader.read_until(b'\n', &mut line).ok()?;
    if n == 0 {
        return None;
    }
    let reply: LiveReply = serde_json::from_slice(&line).ok()?;
    reply.result?.snapshot
}

fn saved_workspace_cwds(saved: &SavedSession) -> HashMap<String, String> {
    saved
        .workspaces
        .iter()
        .filter_map(|w| {
            let cwd = w.identity_cwd.as_deref().map(normalize_path)?;
            (!cwd.is_empty()).then(|| (w.id.clone(), cwd))
        })
        .collect()
}

fn from_live_snapshot(
    snapshot: LiveSnapshot,
    ws_cwds: &HashMap<String, String>,
    session_name: Option<&str>,
    catalog: &Catalog<'_>,
    seen: &mut HashSet<(String, String)>,
) -> (Vec<SourceGroup>, usize) {
    let mut tabs_by_id: HashMap<&str, &LiveTab> = HashMap::new();
    for tab in &snapshot.tabs {
        tabs_by_id.insert(tab.tab_id.as_str(), tab);
    }

    let mut panes_by_ws: HashMap<&str, Vec<&LivePane>> = HashMap::new();
    for pane in &snapshot.panes {
        panes_by_ws
            .entry(pane.workspace_id.as_str())
            .or_default()
            .push(pane);
    }

    let mut workspaces = snapshot.workspaces;
    workspaces.sort_by_key(|w| w.number);

    let mut groups = Vec::new();
    let mut imported = 0usize;

    for ws in workspaces {
        let Some(mut panes) = panes_by_ws.remove(ws.workspace_id.as_str()) else {
            continue;
        };
        panes.sort_by_key(|p| {
            tabs_by_id
                .get(p.tab_id.as_str())
                .map_or(u64::MAX, |t| t.number)
        });

        let ws_folder = ws_cwds
            .get(&ws.workspace_id)
            .cloned()
            .or_else(|| {
                panes
                    .iter()
                    .find_map(|p| best_cwd(p).map(normalize_path))
                    .filter(|p| !p.is_empty())
            })
            .unwrap_or_default();

        let mut sessions = Vec::new();
        for pane in panes {
            let tab_label = tabs_by_id
                .get(pane.tab_id.as_str())
                .and_then(|t| non_empty(t.label.as_deref()))
                .or_else(|| non_empty(pane.label.as_deref()));
            let terminal_title = non_empty(pane.terminal_title_stripped.as_deref())
                .or_else(|| non_empty(pane.terminal_title.as_deref()));
            let cwd = best_cwd(pane).unwrap_or(ws_folder.as_str());
            let (status, running) = parse_status(pane.agent_status.as_deref());

            if let Some(agent_session) = pane.agent_session.as_ref().and_then(valid_agent_session) {
                let Some(engine) = normalize_agent(&agent_session.agent) else {
                    continue;
                };
                if !seen.insert((engine.to_owned(), agent_session.value.clone())) {
                    continue;
                }
                let topic = terminal_title.map(|t| super::extract_topic(engine, t));
                let title = tab_label.or(topic);
                match catalog.resolve_explicit(
                    engine,
                    &agent_session.value,
                    title,
                    topic.map(str::to_owned),
                    cwd,
                    0,
                    status,
                    running,
                ) {
                    Resolved::AlreadyImported => imported += 1,
                    Resolved::Session(item) => sessions.push(*item),
                }
            } else if let Some(raw_agent) = non_empty(pane.agent.as_deref())
                && let Some(engine) = normalize_agent(raw_agent)
            {
                match catalog.resolve_by_title(
                    engine,
                    tab_label,
                    terminal_title,
                    cwd,
                    status,
                    running,
                ) {
                    Resolved::AlreadyImported => imported += 1,
                    Resolved::Session(item) => {
                        if !item.session.id.is_empty()
                            && !seen.insert((item.session.engine.clone(), item.session.id.clone()))
                        {
                            continue;
                        }
                        sessions.push(*item);
                    }
                }
            }
        }

        if !sessions.is_empty() {
            let base = non_empty(ws.label.as_deref())
                .map(str::to_owned)
                .unwrap_or_else(|| folder_name(&ws_folder));
            let name = match session_name {
                Some(prefix) => format!("{prefix} / {base}"),
                None => base,
            };
            groups.push(SourceGroup {
                name,
                folder: ws_folder,
                sessions,
            });
        }
    }

    (groups, imported)
}

fn from_saved(
    saved: SavedSession,
    session_name: Option<&str>,
    catalog: &Catalog<'_>,
    seen: &mut HashSet<(String, String)>,
) -> (Vec<SourceGroup>, usize) {
    let mut groups = Vec::new();
    let mut imported = 0usize;

    for ws in saved.workspaces {
        let ws_folder = ws
            .identity_cwd
            .as_deref()
            .map(normalize_path)
            .unwrap_or_default();
        let mut sessions = Vec::new();

        for tab in ws.tabs {
            let tab_name = non_empty(tab.custom_name.as_deref());
            let mut panes: Vec<_> = tab.panes.into_iter().collect();
            panes.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (_, pane) in panes {
                let Some(agent_session) = pane.agent_session.as_ref().and_then(valid_agent_session)
                else {
                    continue;
                };
                let Some(engine) = normalize_agent(&agent_session.agent) else {
                    continue;
                };
                if !seen.insert((engine.to_owned(), agent_session.value.clone())) {
                    continue;
                }
                let cwd = non_empty(pane.cwd.as_deref()).unwrap_or(ws_folder.as_str());
                let title = tab_name.or_else(|| non_empty(pane.label.as_deref()));
                match catalog.resolve_explicit(
                    engine,
                    &agent_session.value,
                    title,
                    None,
                    cwd,
                    0,
                    None,
                    false,
                ) {
                    Resolved::AlreadyImported => imported += 1,
                    Resolved::Session(item) => sessions.push(*item),
                }
            }
        }

        if !sessions.is_empty() {
            let base = non_empty(ws.custom_name.as_deref())
                .map(str::to_owned)
                .unwrap_or_else(|| folder_name(&ws_folder));
            let name = match session_name {
                Some(prefix) => format!("{prefix} / {base}"),
                None => base,
            };
            groups.push(SourceGroup {
                name,
                folder: ws_folder,
                sessions,
            });
        }
    }

    (groups, imported)
}

fn best_cwd(pane: &LivePane) -> Option<&str> {
    non_empty(pane.foreground_cwd.as_deref()).or_else(|| non_empty(pane.cwd.as_deref()))
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

fn valid_agent_session(s: &AgentSession) -> Option<&AgentSession> {
    let kind_ok = s.kind.as_deref().is_none_or(|k| k == "id");
    (kind_ok && !s.agent.trim().is_empty() && !s.value.trim().is_empty()).then_some(s)
}

fn parse_status(raw: Option<&str>) -> (Option<String>, bool) {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("working" | "running" | "active") => (Some("working".into()), true),
        Some("done" | "completed") => (Some("done".into()), false),
        Some("blocked" | "waiting" | "needs_input") => (Some("waiting".into()), false),
        Some("error" | "failed") => (Some("error".into()), false),
        _ => (None, false),
    }
}

pub(crate) fn normalize_agent(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claude_code" => Some("claude"),
        "codex" => Some("codex"),
        "agy" | "antigravity" | "antigravity_cli" | "antigravity-cli" => Some("antigravity"),
        "kimi" | "kimi-code" | "kimi_code" => Some("kimi"),
        "grok" | "grok-cli" | "grok_cli" => Some("grok"),
        "gemini" | "gemini-cli" | "gemini_cli" => Some("gemini"),
        "opencode" => Some("opencode"),
        "muse" => Some("muse"),
        _ => None,
    }
}

#[derive(Deserialize)]
struct LiveReply {
    result: Option<LiveResult>,
}

#[derive(Deserialize)]
struct LiveResult {
    snapshot: Option<LiveSnapshot>,
}

#[derive(Deserialize)]
struct LiveSnapshot {
    #[serde(default)]
    workspaces: Vec<LiveWorkspace>,
    #[serde(default)]
    tabs: Vec<LiveTab>,
    #[serde(default)]
    panes: Vec<LivePane>,
}

#[derive(Deserialize)]
struct LiveWorkspace {
    workspace_id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    number: u64,
}

#[derive(Deserialize)]
struct LiveTab {
    tab_id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    number: u64,
}

#[derive(Deserialize)]
struct LivePane {
    workspace_id: String,
    tab_id: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    foreground_cwd: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    agent_status: Option<String>,
    #[serde(default)]
    agent_session: Option<AgentSession>,
    #[serde(default)]
    terminal_title: Option<String>,
    #[serde(default)]
    terminal_title_stripped: Option<String>,
}

#[derive(Deserialize)]
struct SavedSession {
    #[serde(default)]
    workspaces: Vec<SavedWorkspace>,
}

#[derive(Deserialize)]
struct SavedWorkspace {
    #[serde(default)]
    id: String,
    #[serde(default)]
    custom_name: Option<String>,
    #[serde(default)]
    identity_cwd: Option<String>,
    #[serde(default)]
    tabs: Vec<SavedTab>,
}

#[derive(Deserialize)]
struct SavedTab {
    #[serde(default)]
    custom_name: Option<String>,
    #[serde(default)]
    panes: HashMap<String, SavedPane>,
}

#[derive(Deserialize)]
struct SavedPane {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    agent_session: Option<AgentSession>,
}

#[derive(Deserialize)]
struct AgentSession {
    #[serde(default)]
    agent: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    value: String,
}
