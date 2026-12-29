use super::*;

#[cfg(test)]
mod tests;

const PAGE: usize = 50;
const PAGE_BYTES: usize = 1024 * 1024;

/// First this place, and in each part first what no agent has read yet.
const LIST: &str =
    "WITH project(p) AS (SELECT coalesce(?1,(SELECT project FROM threads WHERE id=?2))),
    places AS (SELECT id FROM threads WHERE NOT arriving AND project=(SELECT p FROM project))
    SELECT 2*(thread IS ?2)+waits AS rank,id,unsent FROM (
        SELECT thread,id,0 AS waits,0 AS unsent FROM items INDEXED BY items_sent
            WHERE parent IS NULL AND content LIKE '{\"user\":%' AND thread IN places
        UNION ALL SELECT thread,id,1,0 FROM pending WHERE thread IN places
        UNION ALL SELECT thread,id,0,1 FROM unsent WHERE project=(SELECT p FROM project))
    WHERE (2*(thread IS ?2)+waits,id)<(?3,?4)
    ORDER BY rank DESC,id DESC LIMIT ?5";

pub fn sent(db: &Connection, place: Place, after: Option<(u8, i64)>) -> Result<Sent> {
    let (project, thread) = match place {
        Place::Thread(id) => (None, Some(id.0)),
        Place::NewIn(id) => (Some(id.0), None),
    };
    let (rank, id) = after.unwrap_or((u8::MAX, 0));
    let mut list = db.prepare_cached(LIST)?;
    let mut list = list.query(params![project, thread, rank, id, PAGE as i64 + 1])?;
    let mut sent = Sent::default();
    let mut bytes = 0;
    for i in 0..=PAGE {
        let Some(row) = list.next()? else { break };
        if i == PAGE || bytes >= PAGE_BYTES {
            return Ok(sent);
        }
        let (rank, id): (u8, i64) = (row.get(0)?, row.get(1)?);
        sent.more = Some((rank, id));
        let message = if rank % 2 == 1 {
            db.prepare_cached("SELECT text,pictures FROM pending WHERE id=?")?
                .query_row([id], |r| prompt(r, 0))?
        } else if let Some(entry) = entry(db, id, row.get(2)?)? {
            entry.prompt
        } else {
            continue;
        };
        bytes += message.text.len();
        sent.prompts.push(message);
    }
    sent.more = None;
    Ok(sent)
}

pub fn prompts(db: &Connection, thread: ThreadId, before: Option<ItemId>) -> Result<Prompts> {
    let mut list = db.prepare_cached(
        "SELECT id,0 FROM items INDEXED BY items_sent
            WHERE thread=?1 AND id<?2 AND parent IS NULL AND content LIKE '{\"user\":%'
         UNION ALL SELECT id,1 FROM unsent WHERE thread=?1 AND id<?2
         ORDER BY id DESC LIMIT ?3",
    )?;
    let mut rows = list.query(params![
        thread.0,
        before.map_or(i64::MAX, |id| id.0),
        PAGE as i64 + 1
    ])?;
    let mut page = Prompts::default();
    if before.is_none() {
        page.pending = db
            .prepare_cached("SELECT request,at FROM pending WHERE thread=?")?
            .query_map([thread.0], |r| {
                Ok((RequestId::from_bytes(r.get(0)?), r.get(1)?))
            })?
            .collect::<Result<_>>()?;
    }
    let mut bytes = 0;
    for i in 0..=PAGE {
        let Some(row) = rows.next()? else { break };
        if i == PAGE || bytes >= PAGE_BYTES {
            return Ok(page);
        }
        let id = row.get(0)?;
        page.more = Some(ItemId(id));
        if let Some(entry) = entry(db, id, row.get(1)?)? {
            bytes += entry.prompt.text.len();
            page.entries.push(entry);
        }
    }
    page.more = None;
    Ok(page)
}

pub(super) fn entry(db: &Connection, id: i64, unsent: bool) -> Result<Option<PromptEntry>> {
    let (at, prompt) = if unsent {
        let (at, Ok(prompt)) = db
            .prepare_cached("SELECT at,text,pictures FROM unsent WHERE id=?")?
            .query_row([id], |r| Ok((r.get(0)?, prompt(r, 1))))?
        else {
            return Ok(None);
        };
        (at, prompt)
    } else {
        let (at, content): (_, String) = db
            .prepare_cached("SELECT at,content FROM items WHERE id=?")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let Ok(Content::User(prompt)) = serde_json::from_str(&content) else {
            return Ok(None);
        };
        (at, prompt)
    };
    Ok(Some(PromptEntry {
        id: ItemId(id),
        at,
        unsent,
        prompt,
    }))
}

pub fn update_unsent(
    db: &Connection,
    project: ProjectId,
    thread: Option<ThreadId>,
    new: &Prompt,
    keep: Option<(ItemId, Millis)>,
) -> Result<Vec<ItemId>> {
    let thread = thread.map(|t| t.0);
    let mut removed = Vec::new();
    let mut select =
        db.prepare_cached("SELECT id,text,pictures FROM unsent WHERE project=? AND thread IS ?")?;
    let mut rows = select.query(params![project.0, thread])?;
    while let Some(row) = rows.next()? {
        if let Ok(earlier) = prompt(row, 1)
            && new.contains(&earlier)
        {
            removed.push(ItemId(row.get(0)?));
        }
    }
    if !removed.is_empty() {
        let mut delete = db.prepare_cached("DELETE FROM unsent WHERE id=?")?;
        for id in &removed {
            delete.execute([id.0])?;
        }
    }
    if let Some((id, at)) = keep {
        db.prepare_cached(
            "INSERT INTO unsent(id,project,thread,at,text,pictures) VALUES(?,?,?,?,?,?)",
        )?
        .execute(params![
            id.0,
            project.0,
            thread,
            at,
            new.text,
            json(&new.pictures)?
        ])?;
    }
    Ok(removed)
}
