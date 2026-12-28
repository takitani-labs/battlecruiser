use super::*;
use bc_engine::rows;

#[cfg(test)]
mod tests;

const LIST: &str = "SELECT album FROM items WHERE thread=? AND album IS NOT NULL ORDER BY id";

pub fn albums(db: &Connection, thread: ThreadId) -> Result<Vec<Album>> {
    db.prepare_cached(LIST)?
        .query_map([thread.0], |r| read(r, 0))?
        .collect()
}

pub fn album(db: &Connection, item: ItemId) -> Result<Option<Album>> {
    db.prepare_cached("SELECT album FROM items WHERE id=? AND album IS NOT NULL")?
        .query_row([item.0], |r| read(r, 0))
        .optional()
}

/// Whether the entry of this item became a different one.
pub fn save_album(db: &Connection, item: ItemId, album: Option<&Album>) -> Result<bool> {
    let album = album.map(json).transpose()?;
    let changed = db
        .prepare_cached("UPDATE items SET album=?1 WHERE id=?2 AND album IS NOT ?1")?
        .execute(params![album, item.0])?;
    Ok(changed > 0)
}

/// The turn that `item` came in, or after.
pub fn heading(db: &Connection, thread: ThreadId, item: ItemId) -> Result<Option<Heading>> {
    let turn = db
        .prepare_cached(
            "SELECT id,at,by_agent FROM turns WHERE thread=? AND id<? ORDER BY id DESC LIMIT 1",
        )?
        .query_row([thread.0, item.0], |r| {
            Ok((TurnId(r.get(0)?), r.get(1)?, r.get::<_, bool>(2)?))
        })
        .optional()?;
    let Some((id, at, by_agent)) = turn else {
        return Ok(None);
    };
    if by_agent {
        let title = None;
        return Ok(Some(Heading { id, at, title }));
    }
    let message: Option<Content> = db
        .prepare_cached(
            "SELECT content FROM items WHERE thread=?1 AND parent IS NULL AND id>?2 AND turn=?2
             AND content LIKE '{\"user\":%' ORDER BY id LIMIT 1",
        )?
        .query_row([thread.0, id.0], |r| read(r, 0))
        .optional()?;
    let title = match message {
        Some(Content::User(prompt)) => rows::line(&prompt.words()),
        _ => String::new(),
    };
    Ok(Some(Heading {
        id,
        at,
        title: Some(title),
    }))
}
