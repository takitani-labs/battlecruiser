use super::json;
use bc_proto::{LinkId, LinkSource, LinkSyncConfig, Millis, SavedLink, ThreadId};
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
    pub enriched: bool,
    pub at: Millis,
}

fn read_row(row: &Row<'_>, used_in: Vec<ThreadId>) -> Result<SavedLink> {
    let source: String = row.get(3)?;
    let expanded: String = row.get(7)?;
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
        used_in,
    })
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
    let mut stmt = db.prepare_cached(
        "SELECT id,url,canonical,source,title,author,body,expanded_urls,note,archived,enriched,created_at,updated_at
         FROM links ORDER BY archived ASC, updated_at DESC, id DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let id = LinkId(r.get(0)?);
        let threads = used.remove(&id).unwrap_or_default();
        read_row(r, threads)
    })?;
    rows.collect()
}

pub(crate) fn link(db: &Connection, id: LinkId) -> Result<Option<SavedLink>> {
    let threads = used_for(db, id)?;
    db.prepare_cached(
        "SELECT id,url,canonical,source,title,author,body,expanded_urls,note,archived,enriched,created_at,updated_at
         FROM links WHERE id=?",
    )?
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
            || note != existing.note
            || updated_at != existing.updated_at;
        if changed {
            db.prepare_cached(
                "UPDATE links SET title=?,author=?,body=?,expanded_urls=?,note=?,archived=?,enriched=?,updated_at=?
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
                updated_at,
                existing.id.0
            ])?;
        }
        let saved = link(db, existing.id)?.unwrap_or(existing);
        return Ok((saved, false));
    }

    db.prepare_cached(
        "INSERT INTO links(url,canonical,source,title,author,body,expanded_urls,note,archived,enriched,created_at,updated_at)
         VALUES(?,?,?,?,?,?,?,?,0,?,?,?)",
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
        item.at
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
    db.prepare_cached(
        "UPDATE links SET title=?,author=?,body=?,expanded_urls=?,enriched=1 WHERE id=?",
    )?
    .execute(params![title, author, body, json(&urls)?, id.0])?;
    link(db, id)
}

pub(crate) fn update_link(
    db: &Connection,
    id: LinkId,
    note: Option<&str>,
    archived: Option<bool>,
    now: Millis,
) -> Result<Option<SavedLink>> {
    let Some(existing) = link(db, id)? else {
        return Ok(None);
    };
    let next_note = note.map(|n| n.trim()).unwrap_or(&existing.note);
    let next_archived = archived.unwrap_or(existing.archived);
    let updated_at = if archived == Some(false) && existing.archived {
        now.max(existing.updated_at)
    } else {
        existing.updated_at
    };
    db.prepare_cached("UPDATE links SET note=?,archived=?,updated_at=? WHERE id=?")?
        .execute(params![
            next_note,
            i64::from(next_archived),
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
    use bc_proto::LinkSyncSource;

    #[test]
    fn upsert_deduplicates_and_preserves_archived_on_bookmark_sync() {
        let dir = tempfile::tempdir().unwrap();
        let db = open(&dir.path().join("state.db")).unwrap();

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
                enriched: true,
                at: 100,
            },
        )
        .unwrap();
        assert!(inserted);
        assert_eq!(links_inbox_count(&db).unwrap(), 1);

        let archived = update_link(&db, first.id, Some("check later"), Some(true), 150)
            .unwrap()
            .unwrap();
        assert!(archived.archived);
        assert_eq!(archived.note, "check later");
        assert_eq!(links_inbox_count(&db).unwrap(), 0);

        // Bookmark re-sync does not unarchive or clobber user's note.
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
                enriched: true,
                at: 200,
            },
        )
        .unwrap();
        assert!(!inserted);
        assert!(again.archived);
        assert_eq!(again.note, "check later");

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

        let custom = LinkSyncConfig {
            source: LinkSyncSource::Command,
            command: "my-sync --x".into(),
            interval_minutes: 30,
            max_items: 80,
        };
        set_link_sync(&db, &custom).unwrap();
        assert_eq!(link_sync(&db).unwrap(), custom);
    }
}
