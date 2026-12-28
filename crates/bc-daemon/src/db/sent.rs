use super::*;

#[cfg(test)]
mod tests;

const PAGE: usize = 50;
const PAGE_BYTES: usize = 1024 * 1024;

/// The place in the order: first the thread itself, and in each part first what no agent has read yet.
const LIST: &str = "SELECT 2*(thread IS ?2)+waits AS rank,id FROM (
        SELECT thread,id,0 AS waits FROM items INDEXED BY items_sent
            WHERE parent IS NULL AND content LIKE '{\"user\":%'
        UNION ALL SELECT thread,id,1 FROM pending)
    WHERE thread IN (SELECT id FROM threads WHERE NOT arriving
            AND project=coalesce(?1,(SELECT project FROM threads WHERE id=?2)))
        AND (2*(thread IS ?2)+waits,id)<(?3,?4)
    ORDER BY rank DESC,id DESC LIMIT ?5";

pub fn sent(db: &Connection, place: Place, after: Option<(u8, i64)>) -> Result<Sent> {
    let (project, thread) = match place {
        Place::Thread(id) => (None, Some(id.0)),
        Place::NewIn(id) => (Some(id.0), None),
    };
    let (rank, id) = after.unwrap_or((u8::MAX, 0));
    let mut list = db.prepare_cached(LIST)?;
    let list = list.query_map(params![project, thread, rank, id, PAGE as i64], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    let list = list.collect::<Result<Vec<(u8, i64)>>>()?;
    let whole = list.len() < PAGE;
    let mut sent = Sent::default();
    let mut bytes = 0;
    for (rank, id) in list {
        sent.more = Some((rank, id));
        // One that cannot be read must not cost the others.
        let Some(message) = message(db, rank % 2 == 1, id)? else {
            continue;
        };
        bytes += message.text.len();
        sent.prompts.push(message);
        if bytes >= PAGE_BYTES {
            return Ok(sent);
        }
    }
    if whole {
        sent.more = None;
    }
    Ok(sent)
}

pub(super) fn message(db: &Connection, waits: bool, id: i64) -> Result<Option<Prompt>> {
    if waits {
        return db
            .prepare_cached("SELECT text,pictures FROM pending WHERE id=?")?
            .query_row([id], |r| prompt(r, 0))
            .map(Some);
    }
    let content: String = db
        .prepare_cached("SELECT content FROM items WHERE id=?")?
        .query_row([id], |r| r.get(0))?;
    Ok(match serde_json::from_str(&content) {
        Ok(Content::User(prompt)) => Some(prompt),
        _ => None,
    })
}
