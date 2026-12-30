use super::json;
use bc_proto::{LinkId, LinkSource, LinkSyncConfig, Millis, ProjectId, SavedLink, ThreadId};
use rusqlite::{Connection, OptionalExtension, Result, Row, params};
use std::collections::HashMap;

pub(crate) struct NewLink<'a> {
    pub url: &'a str,
    pub canonical: &'a str,
    pub source: LinkSource,
    pub title: &'a str,
    pub author: &'a str,
    pub body: &'a str,
    pub expanded_urls: &'a [String],
    pub note: &'a str,
    pub project: Option<ProjectId>,
    pub enriched: bool,
    pub at: Millis,
}

#[derive(Default)]
pub(crate) struct LinkPatch<'a> {
    pub note: Option<&'a str>,
    pub archived: Option<bool>,
    pub project: Option<ProjectId>,
    pub clear_project: bool,
    pub noise: Option<bool>,
}

const SELECT_COLS: &str = "id,url,canonical,source,title,author,body,expanded_urls,note,archived,enriched,created_at,updated_at,project,summary,noise,noise_reason,content_saved,triaged";

fn read_row(row: &Row<'_>, used_in: Vec<ThreadId>) -> Result<SavedLink> {
    let source: String = row.get(3)?;
    let expanded: String = row.get(7)?;
    let project: Option<i64> = row.get(13)?;
    Ok(SavedLink {
        id: LinkId(row.get(0)?),
        url: row.get(1)?,
        canonical: row.get(2)?,
        source: serde_json::from_str(&source).unwrap_or(LinkSource::Manual),
        title: row.get(4)?,
        author: row.get(5)?,
        body: row.get(6)?,
        expanded_urls: serde_json::from_str(&expanded).unwrap_or_default(),
        note: row.get(8)?,
        archived: row.get::<_, i64>(9)? != 0,
        enriched: row.get::<_, i64>(10)? != 0,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        project: project.map(ProjectId),
        summary: row.get(14)?,
        noise: row.get::<_, i64>(15)? != 0,
        noise_reason: row.get(16)?,
        content_saved: row.get::<_, i64>(17)? != 0,
        triaged: row.get::<_, i64>(18)? != 0,
        used_in,
    })
}

fn valid_project(db: &Connection, project: Option<ProjectId>) -> Result<Option<ProjectId>> {
    let Some(id) = project else {
        return Ok(None);
    };
    let exists: Option<i64> = db
        .prepare_cached("SELECT 1 FROM projects WHERE id=?")?
        .query_row([id.0], |r| r.get(0))
        .optional()?;
    Ok(exists.map(|_| id))
}

fn used_map(db: &Connection) -> Result<HashMap<LinkId, Vec<ThreadId>>> {
    let mut stmt =
        db.prepare_cached("SELECT link, thread FROM link_threads ORDER BY used_at DESC")?;
    let mut map: HashMap<LinkId, Vec<ThreadId>> = HashMap::new();
    let rows = stmt.query_map([], |r| Ok((LinkId(r.get(0)?), ThreadId(r.get(1)?))))?;
    for row in rows {
        let (link, thread) = row?;
        map.entry(link).or_default().push(thread);
    }
    Ok(map)
}

fn used_for(db: &Connection, id: LinkId) -> Result<Vec<ThreadId>> {
    let mut stmt =
        db.prepare_cached("SELECT thread FROM link_threads WHERE link=? ORDER BY used_at DESC")?;
    let rows = stmt.query_map([id.0], |r| Ok(ThreadId(r.get(0)?)))?;
    rows.collect()
}

pub(crate) fn links(db: &Connection) -> Result<Vec<SavedLink>> {
    let mut used = used_map(db)?;
    let sql =
        format!("SELECT {SELECT_COLS} FROM links ORDER BY archived ASC, updated_at DESC, id DESC");
    let mut stmt = db.prepare_cached(&sql)?;
    let rows = stmt.query_map([], |r| {
        let id = LinkId(r.get(0)?);
        let threads = used.remove(&id).unwrap_or_default();
        read_row(r, threads)
    })?;
    rows.collect()
}

pub(crate) fn links_for_project(db: &Connection, project: ProjectId) -> Result<Vec<SavedLink>> {
    let mut used = used_map(db)?;
    let sql = format!(
        "SELECT {SELECT_COLS} FROM links WHERE project=? AND archived=0 ORDER BY updated_at DESC, id DESC"
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let rows = stmt.query_map([project.0], |r| {
        let id = LinkId(r.get(0)?);
        let threads = used.remove(&id).unwrap_or_default();
        read_row(r, threads)
    })?;
    rows.collect()
}

pub(crate) fn link(db: &Connection, id: LinkId) -> Result<Option<SavedLink>> {
    let threads = used_for(db, id)?;
    let sql = format!("SELECT {SELECT_COLS} FROM links WHERE id=?");
    db.prepare_cached(&sql)?
        .query_row([id.0], |r| read_row(r, threads.clone()))
        .optional()
}

pub(crate) fn link_by_canonical(db: &Connection, canonical: &str) -> Result<Option<SavedLink>> {
    let id: Option<i64> = db
        .prepare_cached("SELECT id FROM links WHERE canonical=?")?
        .query_row([canonical], |r| r.get(0))
        .optional()?;
    match id {
        Some(id) => link(db, LinkId(id)),
        None => Ok(None),
    }
}

pub(crate) fn links_inbox_count(db: &Connection) -> Result<u64> {
    let n: i64 = db
        .prepare_cached("SELECT COUNT(*) FROM links WHERE archived=0")?
        .query_row([], |r| r.get(0))?;
    Ok(n.max(0) as u64)
}

/// Inserts a new link or merges with an existing canonical URL.
/// Returns `(saved, inserted)`. Syncing bookmarks never unarchives an archived item.
pub(crate) fn upsert_link(db: &Connection, item: &NewLink<'_>) -> Result<(SavedLink, bool)> {
    let requested_project = valid_project(db, item.project)?;
    if let Some(existing) = link_by_canonical(db, item.canonical)? {
        let title = if existing.title.trim().is_empty() {
            item.title
        } else {
            &existing.title
        };
        let author = if existing.author.trim().is_empty() {
            item.author
        } else {
            &existing.author
        };
        let body = if existing.body.trim().is_empty() {
            item.body
        } else {
            &existing.body
        };
        let expanded: Vec<String> = if existing.expanded_urls.is_empty() {
            item.expanded_urls.to_vec()
        } else {
            existing.expanded_urls.clone()
        };
        let enriched = existing.enriched || item.enriched;
        let is_bookmark_sync = item.source == LinkSource::Bookmarks;
        let archived = if is_bookmark_sync {
            existing.archived
        } else {
            false
        };
        let project = if !is_bookmark_sync && requested_project.is_some() {
            requested_project
        } else {
            existing.project.or(requested_project)
        };
        let note = if item.note.trim().is_empty() {
            existing.note.clone()
        } else if existing.note.trim().is_empty() {
            item.note.trim().to_owned()
        } else if existing.note.contains(item.note.trim()) {
            existing.note.clone()
        } else {
            format!("{}\n{}", existing.note.trim(), item.note.trim())
        };
        let updated_at = if is_bookmark_sync {
            existing.updated_at
        } else {
            item.at.max(existing.updated_at)
        };
        let changed = title != existing.title
            || author != existing.author
            || body != existing.body
            || expanded != existing.expanded_urls
            || enriched != existing.enriched
            || archived != existing.archived
            || project != existing.project
            || note != existing.note
            || updated_at != existing.updated_at;
        if changed {
            db.prepare_cached(
                "UPDATE links SET title=?,author=?,body=?,expanded_urls=?,note=?,archived=?,enriched=?,project=?,updated_at=?
                 WHERE id=?",
            )?
            .execute(params![
                title,
                author,
                body,
                json(&expanded)?,
                note,
                i64::from(archived),
                i64::from(enriched),
                project.map(|p| p.0),
                updated_at,
                existing.id.0
            ])?;
        }
        let saved = link(db, existing.id)?.unwrap_or(existing);
        return Ok((saved, false));
    }

    db.prepare_cached(
        "INSERT INTO links(url,canonical,source,title,author,body,expanded_urls,note,archived,enriched,created_at,updated_at,project)
         VALUES(?,?,?,?,?,?,?,?,0,?,?,?,?)",
    )?
    .execute(params![
        item.url,
        item.canonical,
        json(&item.source)?,
        item.title,
        item.author,
        item.body,
        json(&item.expanded_urls)?,
        item.note.trim(),
        i64::from(item.enriched),
        item.at,
        item.at,
        requested_project.map(|p| p.0)
    ])?;
    let id = LinkId(db.last_insert_rowid());
    let saved = link(db, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    Ok((saved, true))
}

pub(crate) fn apply_link_enrichment(
    db: &Connection,
    id: LinkId,
    title: &str,
    author: &str,
    body: &str,
    expanded_urls: &[String],
    content_saved: bool,
) -> Result<Option<SavedLink>> {
    let Some(existing) = link(db, id)? else {
        return Ok(None);
    };
    let title =
        if !title.trim().is_empty() && (existing.title.trim().is_empty() || !existing.enriched) {
            title.trim()
        } else {
            &existing.title
        };
    let author = if !author.trim().is_empty() && existing.author.trim().is_empty() {
        author.trim()
    } else {
        &existing.author
    };
    let body = if !body.trim().is_empty()
        && (existing.body.trim().is_empty() || body.len() > existing.body.len())
    {
        body.trim()
    } else {
        &existing.body
    };
    let mut urls = existing.expanded_urls.clone();
    for url in expanded_urls {
        if !urls.contains(url) {
            urls.push(url.clone());
        }
    }
    let next_saved = existing.content_saved || content_saved;
    db.prepare_cached(
        "UPDATE links SET title=?,author=?,body=?,expanded_urls=?,enriched=1,content_saved=? WHERE id=?",
    )?
    .execute(params![
        title,
        author,
        body,
        json(&urls)?,
        i64::from(next_saved),
        id.0
    ])?;
    link(db, id)
}

pub(crate) fn apply_link_triage(
    db: &Connection,
    id: LinkId,
    summary: &str,
    suggested_project: Option<ProjectId>,
    noise: bool,
    noise_reason: &str,
) -> Result<Option<SavedLink>> {
    let Some(existing) = link(db, id)? else {
        return Ok(None);
    };
    let summary = if summary.trim().is_empty() {
        existing.summary.as_str()
    } else {
        summary.trim()
    };
    let valid_suggested = valid_project(db, suggested_project)?;
    let project = existing.project.or(valid_suggested);
    let reason = if noise { noise_reason.trim() } else { "" };
    db.prepare_cached(
        "UPDATE links SET summary=?,project=?,noise=?,noise_reason=?,triaged=1 WHERE id=?",
    )?
    .execute(params![
        summary,
        project.map(|p| p.0),
        i64::from(noise),
        reason,
        id.0
    ])?;
    link(db, id)
}

pub(crate) fn update_link(
    db: &Connection,
    id: LinkId,
    patch: LinkPatch<'_>,
    now: Millis,
) -> Result<Option<SavedLink>> {
    let Some(existing) = link(db, id)? else {
        return Ok(None);
    };
    let next_note = patch.note.map(|n| n.trim()).unwrap_or(&existing.note);
    let next_archived = patch.archived.unwrap_or(existing.archived);
    let next_project = if patch.clear_project {
        None
    } else if patch.project.is_some() {
        valid_project(db, patch.project)?
    } else {
        existing.project
    };
    let next_noise = patch.noise.unwrap_or(existing.noise);
    let next_noise_reason = if patch.noise == Some(false) {
        ""
    } else {
        existing.noise_reason.as_str()
    };
    let updated_at = if patch.archived == Some(false) && existing.archived {
        now.max(existing.updated_at)
    } else {
        existing.updated_at
    };
    db.prepare_cached(
        "UPDATE links SET note=?,archived=?,project=?,noise=?,noise_reason=?,updated_at=? WHERE id=?",
    )?
    .execute(params![
        next_note,
        i64::from(next_archived),
        next_project.map(|p| p.0),
        i64::from(next_noise),
        next_noise_reason,
        updated_at,
        id.0
    ])?;
    link(db, id)
}

pub(crate) fn delete_link(db: &Connection, id: LinkId) -> Result<bool> {
    Ok(db
        .prepare_cached("DELETE FROM links WHERE id=?")?
        .execute([id.0])?
        != 0)
}

pub(crate) fn record_link_thread(
    db: &Connection,
    id: LinkId,
    thread: ThreadId,
    at: Millis,
) -> Result<bool> {
    let exists: Option<i64> = db
        .prepare_cached("SELECT 1 FROM links WHERE id=?")?
        .query_row([id.0], |r| r.get(0))
        .optional()?;
    if exists.is_none() {
        return Ok(false);
    }
    let thread_exists: Option<i64> = db
        .prepare_cached("SELECT 1 FROM threads WHERE id=?")?
        .query_row([thread.0], |r| r.get(0))
        .optional()?;
    if thread_exists.is_none() {
        return Ok(false);
    }
    db.prepare_cached(
        "INSERT INTO link_threads(link,thread,used_at) VALUES(?,?,?)
         ON CONFLICT(link,thread) DO UPDATE SET used_at=excluded.used_at",
    )?
    .execute(params![id.0, thread.0, at])?;
    Ok(true)
}

pub(crate) fn link_sync(db: &Connection) -> Result<LinkSyncConfig> {
    let raw: Option<String> = db
        .prepare_cached("SELECT link_sync FROM setup")?
        .query_row([], |r| r.get(0))
        .optional()?;
    Ok(raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default())
}

pub(crate) fn set_link_sync(db: &Connection, config: &LinkSyncConfig) -> Result<()> {
    db.prepare_cached("UPDATE setup SET link_sync=?")?
        .execute([json(config)?])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open;
    use bc_proto::{AccountId, LinkSyncSource};

    #[test]
    fn upsert_deduplicates_and_preserves_archived_on_bookmark_sync() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir.path().join("state.db")).unwrap();
        db.execute(
            "INSERT INTO projects(id,path,name) VALUES(1,'/tmp/bc','battlecruiser')",
            [],
        )
        .unwrap();
        let proj_id = ProjectId(1);

        let (first, inserted) = upsert_link(
            &db,
            &NewLink {
                url: "https://x.com/alice/status/12345",
                canonical: "x:status:12345",
                source: LinkSource::Bookmarks,
                title: "",
                author: "@alice",
                body: "Cool rust trick",
                expanded_urls: &["https://github.com/org/repo".into()],
                note: "",
                project: None,
                enriched: true,
                at: 100,
            },
        )
        .unwrap();
        assert!(inserted);
        assert_eq!(links_inbox_count(&db).unwrap(), 1);

        let archived = update_link(
            &db,
            first.id,
            LinkPatch {
                note: Some("check later"),
                archived: Some(true),
                project: Some(proj_id),
                ..LinkPatch::default()
            },
            150,
        )
        .unwrap()
        .unwrap();
        assert!(archived.archived);
        assert_eq!(archived.note, "check later");
        assert_eq!(archived.project, Some(proj_id));
        assert_eq!(links_inbox_count(&db).unwrap(), 0);

        // Bookmark re-sync does not unarchive or clobber user's note or project.
        let (again, inserted) = upsert_link(
            &db,
            &NewLink {
                url: "https://x.com/alice/status/12345",
                canonical: "x:status:12345",
                source: LinkSource::Bookmarks,
                title: "",
                author: "@alice",
                body: "Cool rust trick",
                expanded_urls: &[],
                note: "",
                project: None,
                enriched: true,
                at: 200,
            },
        )
        .unwrap();
        assert!(!inserted);
        assert!(again.archived);
        assert_eq!(again.note, "check later");
        assert_eq!(again.project, Some(proj_id));

        // Triage populates summary and noise without overriding manual project.
        let triaged = apply_link_triage(&db, first.id, "Resumo curto", None, true, "promocao")
            .unwrap()
            .unwrap();
        assert!(triaged.triaged);
        assert_eq!(triaged.summary, "Resumo curto");
        assert!(triaged.noise);
        assert_eq!(triaged.noise_reason, "promocao");
        assert_eq!(triaged.project, Some(proj_id));

        // Re-sharing from the phone explicitly brings it back to inbox and appends note.
        let (reshared, inserted) = upsert_link(
            &db,
            &NewLink {
                url: "https://x.com/alice/status/12345",
                canonical: "x:status:12345",
                source: LinkSource::Phone,
                title: "",
                author: "",
                body: "",
                expanded_urls: &[],
                note: "for battlecruiser",
                project: None,
                enriched: false,
                at: 300,
            },
        )
        .unwrap();
        assert!(!inserted);
        assert!(!reshared.archived);
        assert_eq!(reshared.note, "check later\nfor battlecruiser");
        assert_eq!(links_inbox_count(&db).unwrap(), 1);
    }

    #[test]
    fn link_sync_defaults_to_browser_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir.path().join("state.db")).unwrap();

        let default = link_sync(&db).unwrap();
        assert_eq!(default.source, LinkSyncSource::Browser);
        assert_eq!(default.interval_minutes, 0);
        assert!(!default.save_content);
        assert!(!default.mirror_to_project);
        assert_eq!(default.triage_account, None);
        assert!(default.triage_auto);

        let custom = LinkSyncConfig {
            source: LinkSyncSource::Command,
            command: "my-sync --x".into(),
            interval_minutes: 30,
            max_items: 80,
            save_content: true,
            mirror_to_project: true,
            triage_account: Some(AccountId(3)),
            triage_model: "haiku".into(),
            triage_auto: false,
        };
        set_link_sync(&db, &custom).unwrap();
        assert_eq!(link_sync(&db).unwrap(), custom);
    }
}
