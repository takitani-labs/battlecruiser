use super::*;

#[cfg(test)]
mod tests;

/// The thread of an item, and the call that it is inside.
pub fn place_of(db: &Connection, id: ItemId) -> Result<Option<(ThreadId, Option<ItemId>)>> {
    db.prepare_cached("SELECT thread,parent FROM items WHERE id=?")?
        .query_row([id.0], |r| {
            let parent = r.get::<_, Option<i64>>(1)?;
            Ok((ThreadId(r.get(0)?), parent.map(ItemId)))
        })
        .optional()
}

pub fn set_work(db: &Connection, id: ItemId, sort: &Sort) -> Result<()> {
    db.prepare_cached(
        "UPDATE items SET work=?,calls=coalesce(calls,0),line=coalesce(line,'') WHERE id=?",
    )?
    .execute(params![json(sort)?, id.0])?;
    Ok(())
}

/// False when it was no work.
pub fn end_work(db: &Connection, id: ItemId) -> Result<bool> {
    let changed = db
        .prepare_cached(
            "UPDATE items SET work=NULL,calls=NULL,line=NULL WHERE id=? AND work IS NOT NULL",
        )?
        .execute([id.0])?;
    Ok(changed > 0)
}

/// The last line that it printed. Only work has one.
pub fn set_line(db: &Connection, id: ItemId, line: &str) -> Result<()> {
    db.prepare_cached("UPDATE items SET line=? WHERE id=? AND work IS NOT NULL")?
        .execute(params![line, id.0])?;
    Ok(())
}

pub fn is_work(db: &Connection, id: ItemId) -> Result<bool> {
    db.prepare_cached("SELECT 1 FROM items WHERE id=? AND work IS NOT NULL")?
        .exists([id.0])
}

/// `None`: it is only in its file. `reads`: there is a file, and at the end the daemon looks what it has.
pub fn save_bodies(
    db: &Connection,
    id: ItemId,
    bodies: &[Option<String>],
    reads: bool,
) -> Result<()> {
    db.prepare_cached("DELETE FROM bodies WHERE item=?")?
        .execute([id.0])?;
    for (part, text) in (0..).zip(bodies) {
        if let Some(text) = text {
            save_body(db, id, part, text)?;
        }
    }
    if reads {
        db.prepare_cached("INSERT OR IGNORE INTO unkept VALUES(?)")?
            .execute([id.0])?;
    }
    Ok(())
}

pub fn save_body(db: &Connection, id: ItemId, part: u32, text: &str) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO bodies VALUES(?,?,?)")?
        .execute(params![id.0, part, text])?;
    Ok(())
}

/// Of one thread, or of all.
pub fn unkept(db: &Connection, thread: Option<ThreadId>) -> Result<Vec<ItemId>> {
    db.prepare_cached(
        "SELECT item FROM unkept JOIN items ON id=item WHERE thread=?1 OR ?1 IS NULL ORDER BY item",
    )?
    .query_map([thread.map(|id| id.0)], |r| r.get(0).map(ItemId))?
    .collect()
}

pub fn is_unkept(db: &Connection, id: ItemId) -> Result<bool> {
    db.prepare_cached("SELECT 1 FROM unkept WHERE item=?")?
        .exists([id.0])
}

/// It is not only in its file any more. False when it was not before.
pub fn found(db: &Connection, id: ItemId) -> Result<bool> {
    let gone = db
        .prepare_cached("DELETE FROM unkept WHERE item=?")?
        .execute([id.0])?;
    Ok(gone > 0)
}
