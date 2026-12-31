//! Read-only reader for T3 Code's `statev2.sqlite` database.
//!
//! Opens the database with `bc_engine::database::open` (no side files written), skips deleted,
//! archived and subagent threads, deduplicates mirrored imports by native session id and groups
//! threads by T3 project.

use super::{Catalog, Resolved, finish_source, folder_name, normalize_path};
use bc_engine::{database, millis};
use bc_proto::{Millis, Source, SourceGroup, SourceSession};
use rusqlite::Connection;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const MAX_SETTINGS_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) fn read(dir: &Path, catalog: &Catalog<'_>) -> Result<Option<Source>, String> {
    let db_path = dir.join("statev2.sqlite");
    if !db_path.is_file() {
        return Ok(None);
    }
    let db = database::open(&db_path).map_err(|e| format!("{}: {e}", db_path.display()))?;
    let instance_engines = load_instance_engines(&dir.join("settings.json"));

    let mut raw = if has_table(&db, "orchestration_v2_projection_threads") {
        read_v2(&db, &instance_engines).map_err(|e| format!("{}: {e}", db_path.display()))?
    } else if has_table(&db, "projection_threads") {
        read_v1(&db, &instance_engines).map_err(|e| format!("{}: {e}", db_path.display()))?
    } else {
        return Ok(None);
    };

    // Prefer native T3 threads over T3's `import:*` duplicates, then newest first.
    raw.sort_by_key(|row| (row.imported_mirror, Reverse(row.updated_at)));

    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut by_project: HashMap<(String, String), Vec<SourceSession>> = HashMap::new();
    let mut imported = 0usize;

    for row in raw {
        if !seen.insert((row.engine.clone(), row.native_id.clone())) {
            continue;
        }
        let folder = row
            .worktree_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(&row.workspace_root);
        let detail = thread_detail(
            &row.workspace_root,
            row.worktree_path.as_deref(),
            row.branch.as_deref(),
        );
        match catalog.resolve_explicit(
            &row.engine,
            &row.native_id,
            Some(&row.title),
            detail,
            folder,
            row.updated_at,
            None,
            false,
        ) {
            Resolved::AlreadyImported => imported += 1,
            Resolved::Session(item) => {
                let project_folder = normalize_path(&row.workspace_root);
                let project_name = if row.project_title.trim().is_empty() {
                    folder_name(&project_folder)
                } else {
                    row.project_title.trim().to_owned()
                };
                by_project
                    .entry((project_name, project_folder))
                    .or_default()
                    .push(*item);
            }
        }
    }

    let mut groups: Vec<SourceGroup> = by_project
        .into_iter()
        .map(|((name, folder), mut sessions)| {
            sessions.sort_by_key(|s| Reverse(s.session.last));
            SourceGroup {
                name,
                folder,
                sessions,
            }
        })
        .collect();
    groups.sort_by_key(|g| Reverse(g.sessions.iter().map(|s| s.session.last).max().unwrap_or(0)));

    Ok(finish_source("t3", "T3 Code", groups, imported))
}

struct RawThread {
    project_title: String,
    workspace_root: String,
    title: String,
    engine: String,
    native_id: String,
    worktree_path: Option<String>,
    branch: Option<String>,
    updated_at: Millis,
    imported_mirror: bool,
}

fn has_table(db: &Connection, name: &str) -> bool {
    db.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
        [name],
        |_| Ok(()),
    )
    .is_ok()
}

fn read_v2(
    db: &Connection,
    instance_engines: &HashMap<String, &'static str>,
) -> rusqlite::Result<Vec<RawThread>> {
    const SQL: &str = "
        SELECT
            coalesce(p.title, ''),
            coalesce(p.workspace_root, ''),
            t.thread_id,
            t.title,
            t.default_provider,
            t.updated_at,
            t.payload_json,
            pt.provider,
            pt.driver,
            pt.provider_instance_id,
            pt.payload_json
        FROM orchestration_v2_projection_threads t
        LEFT JOIN projection_projects p ON p.project_id = t.project_id
        LEFT JOIN orchestration_v2_projection_provider_threads pt
            ON pt.provider_thread_id = t.active_provider_thread_id
        WHERE t.deleted_at IS NULL
          AND t.archived_at IS NULL
    ";
    let mut stmt = db.prepare(SQL)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, Option<String>>(10)?,
        ))
    })?;

    let mut out = Vec::new();
    for row in rows {
        let (
            project_title,
            workspace_root,
            thread_id,
            title,
            default_provider,
            updated_at,
            thread_payload,
            pt_provider,
            pt_driver,
            pt_instance,
            pt_payload,
        ) = row?;

        if thread_id.starts_with("thread:subagent:")
            || thread_id.starts_with("thread:delegated-task:")
        {
            continue;
        }
        let tp: Value = serde_json::from_str(&thread_payload).unwrap_or(Value::Null);
        if is_excluded_v2(&tp) {
            continue;
        }
        let ptp: Value = pt_payload
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);
        let Some(native_id) = extract_v2_native_id(&ptp) else {
            continue;
        };
        let Some(engine) = resolve_engine(
            pt_driver.as_deref(),
            pt_provider.as_deref(),
            pt_instance.as_deref(),
            Some(&default_provider),
            instance_engines,
        ) else {
            continue;
        };
        let worktree_path = tp["worktreePath"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let branch = tp["branch"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        out.push(RawThread {
            project_title,
            workspace_root,
            title,
            engine: engine.into(),
            native_id,
            worktree_path,
            branch,
            updated_at: millis(&updated_at).unwrap_or(0),
            imported_mirror: thread_id.starts_with("import:"),
        });
    }
    Ok(out)
}

fn read_v1(
    db: &Connection,
    instance_engines: &HashMap<String, &'static str>,
) -> rusqlite::Result<Vec<RawThread>> {
    const SQL: &str = "
        SELECT
            coalesce(p.title, ''),
            coalesce(p.workspace_root, ''),
            t.thread_id,
            t.title,
            t.branch,
            t.worktree_path,
            t.updated_at,
            s.provider_name,
            s.provider_session_id,
            s.provider_thread_id,
            r.adapter_key,
            r.resume_cursor_json
        FROM projection_threads t
        LEFT JOIN projection_projects p ON p.project_id = t.project_id
        LEFT JOIN projection_thread_sessions s ON s.thread_id = t.thread_id
        LEFT JOIN provider_session_runtime r ON r.thread_id = t.thread_id
        WHERE t.deleted_at IS NULL
          AND t.archived_at IS NULL
    ";
    let mut stmt = db.prepare(SQL)?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, Option<String>>(10)?,
            r.get::<_, Option<String>>(11)?,
        ))
    })?;

    let mut out = Vec::new();
    for row in rows {
        let (
            project_title,
            workspace_root,
            thread_id,
            title,
            branch,
            worktree_path,
            updated_at,
            provider_name,
            provider_session_id,
            provider_thread_id,
            adapter_key,
            resume_cursor,
        ) = row?;

        let cursor_id = resume_cursor
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .and_then(|v| {
                v["resume"]
                    .as_str()
                    .or_else(|| v["threadId"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.starts_with("import:"))
                    .map(str::to_owned)
            });
        let Some(native_id) = cursor_id
            .or_else(|| provider_thread_id.filter(|s| !s.trim().is_empty()))
            .or_else(|| provider_session_id.filter(|s| !s.trim().is_empty()))
        else {
            continue;
        };
        let Some(engine) = resolve_engine(
            adapter_key.as_deref(),
            provider_name.as_deref(),
            None,
            None,
            instance_engines,
        ) else {
            continue;
        };
        out.push(RawThread {
            project_title,
            workspace_root,
            title,
            engine: engine.into(),
            native_id,
            worktree_path: worktree_path.filter(|s| !s.trim().is_empty()),
            branch: branch.filter(|s| !s.trim().is_empty()),
            updated_at: millis(&updated_at).unwrap_or(0),
            imported_mirror: thread_id.starts_with("import:"),
        });
    }
    Ok(out)
}

fn is_excluded_v2(tp: &Value) -> bool {
    let lineage = &tp["lineage"];
    if lineage["relationshipToParent"].as_str() == Some("subagent") {
        return true;
    }
    if lineage["sideChat"].as_bool() == Some(true)
        || lineage["workflowStep"].as_bool() == Some(true)
    {
        return true;
    }
    if tp["delegatedFrom"].is_object() {
        return true;
    }
    if tp["handoff"]["state"].as_str() == Some("departed") {
        return true;
    }
    false
}

fn extract_v2_native_id(ptp: &Value) -> Option<String> {
    if let Some(id) = ptp["nativeThreadRef"]["nativeId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_owned());
    }
    let cursor = &ptp["resumeCursor"];
    cursor["resume"]
        .as_str()
        .or_else(|| cursor["threadId"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with("import:"))
        .map(str::to_owned)
}

/// Reads T3 Code's `settings.json` only for provider instance command paths (ignoring any secrets or
/// environment variables).
fn load_instance_engines(path: &Path) -> HashMap<String, &'static str> {
    let Ok(meta) = fs::metadata(path) else {
        return HashMap::new();
    };
    if meta.len() > MAX_SETTINGS_BYTES {
        return HashMap::new();
    }
    let Ok(bytes) = fs::read(path) else {
        return HashMap::new();
    };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else {
        return HashMap::new();
    };
    let Some(instances) = root["providerInstances"].as_object() else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for (id, entry) in instances {
        let driver = entry["driver"].as_str();
        let command = entry["config"]["commandPath"]
            .as_str()
            .or_else(|| entry["config"]["binaryPath"].as_str());
        if let Some(engine) = map_driver(driver)
            .or_else(|| command.and_then(engine_from_name))
            .or_else(|| engine_from_name(id))
        {
            map.insert(id.clone(), engine);
        }
    }
    map
}

fn resolve_engine(
    driver: Option<&str>,
    provider: Option<&str>,
    instance: Option<&str>,
    default_provider: Option<&str>,
    instance_engines: &HashMap<String, &'static str>,
) -> Option<&'static str> {
    if let Some(engine) = map_driver(driver) {
        return Some(engine);
    }
    for key in [instance, provider, default_provider].into_iter().flatten() {
        if let Some(&engine) = instance_engines.get(key) {
            return Some(engine);
        }
        if let Some(engine) = engine_from_name(key) {
            return Some(engine);
        }
    }
    None
}

fn map_driver(driver: Option<&str>) -> Option<&'static str> {
    match driver?.trim() {
        "claudeAgent" | "claude" => Some("claude"),
        "codex" => Some("codex"),
        "antigravity" => Some("antigravity"),
        "opencode" => Some("opencode"),
        "muse" => Some("muse"),
        "kimi" => Some("kimi"),
        "grok" => Some("grok"),
        "gemini" => Some("gemini"),
        _ => None,
    }
}

fn engine_from_name(raw: &str) -> Option<&'static str> {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("claude") {
        Some("claude")
    } else if lower.contains("codex") {
        Some("codex")
    } else if lower.contains("antigravity") || lower.contains("agy") {
        Some("antigravity")
    } else if lower.contains("kimi") {
        Some("kimi")
    } else if lower.contains("grok") {
        Some("grok")
    } else if lower.contains("gemini") {
        Some("gemini")
    } else if lower.contains("opencode") {
        Some("opencode")
    } else if lower.contains("muse") {
        Some("muse")
    } else {
        None
    }
}

fn thread_detail(
    workspace_root: &str,
    worktree_path: Option<&str>,
    branch: Option<&str>,
) -> Option<String> {
    let branch = branch
        .map(str::trim)
        .filter(|b| !b.is_empty() && !matches!(*b, "master" | "main"));
    let wt = worktree_path
        .map(normalize_path)
        .filter(|p| !p.is_empty() && p != &normalize_path(workspace_root));
    match (branch, wt) {
        (Some(b), Some(_)) => Some(format!("worktree: {b}")),
        (None, Some(path)) => Some(format!("worktree: {}", folder_name(&path))),
        (Some(b), None) => Some(b.to_owned()),
        (None, None) => None,
    }
}
