use super::*;
use std::collections::BTreeMap;

fn turn(r: &Row<'_>) -> Result<Turn> {
    let end = match r.get::<_, Option<Millis>>(4)? {
        Some(at) => Some(End {
            at,
            outcome: read(r, 5)?,
        }),
        None => None,
    };
    Ok(Turn {
        id: TurnId(r.get(0)?),
        account: r.get::<_, Option<_>>(1)?.map(AccountId),
        by_agent: r.get(2)?,
        at: r.get(3)?,
        end,
    })
}

pub(super) fn decode(r: &Row<'_>) -> Result<Item> {
    Ok(Item {
        id: ItemId(r.get(0)?),
        turn: r.get::<_, Option<i64>>(1)?.map(TurnId),
        at: r.get(2)?,
        ended: r.get(3)?,
        status: read(r, 4)?,
        content: read(r, 5)?,
        parts: read(r, 6)?,
    })
}

pub fn item(db: &Connection, id: ItemId) -> Result<Option<Item>> {
    db.prepare_cached("SELECT id,turn,at,ended,status,content,parts FROM items WHERE id=?")?
        .query_row([id.0], decode)
        .optional()
}

pub fn save_item(
    db: &Connection,
    thread: ThreadId,
    parent: Option<ItemId>,
    request: Option<RequestId>,
    i: &Item,
) -> Result<()> {
    db.prepare_cached("INSERT INTO items (id,thread,turn,parent,request,at,ended,status,content,parts)
        VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET ended=excluded.ended,status=excluded.status,
        content=excluded.content,parts=excluded.parts")?
        .execute(params![
            i.id.0, thread.0, i.turn.map(|id| id.0), parent.map(|id| id.0),
            request.map(RequestId::into_bytes), i.at, i.ended,
            json(&i.status)?, json(&i.content)?, json(&i.parts)?
        ])?;
    Ok(())
}

pub fn body(db: &Connection, item: ItemId, part: u32) -> Result<Option<String>> {
    db.prepare_cached("SELECT text FROM bodies WHERE item=? AND part=?")?
        .query_row(params![item.0, part], |r| r.get(0))
        .optional()
}

pub fn page(
    db: &Connection,
    thread: ThreadId,
    before: i64,
    limit: usize,
    streaming: &BTreeMap<ItemId, Item>,
    visible: impl Fn(ItemId) -> bool,
) -> Result<Page> {
    let mut turns = db.prepare_cached(
        "SELECT id,account,by_agent,at,ended,outcome FROM turns
        WHERE thread=? AND id<? ORDER BY id DESC",
    )?;
    let mut rows = turns.query([thread.0, before])?;
    let mut items = db.prepare_cached(
        "SELECT id,turn,at,ended,status,content,parts FROM items
        WHERE thread=? AND parent IS NULL AND id>? AND id<? AND (turn=? OR turn IS NULL)",
    )?;
    let mut current = rows.next()?.map(turn).transpose()?;
    let mut page = Page::default();
    let mut upper = before;
    let mut bytes = 0usize;
    // An interactive launch can leave a notice before the thread has its first turn.
    if current.is_none() {
        let notices = items.query_map(params![thread.0, 0, upper, None::<i64>], decode)?;
        page.items = notices.collect::<Result<_>>()?;
    }
    while let Some(t) = current {
        current = rows.next()?.map(turn).transpose()?;
        let lower = current.as_ref().map_or(0, |prev| prev.id.0);
        // Include the notices before this turn, leaving the previous turn's own items for its page.
        let mut oldest = t.id.0;
        let mut group = items.query(params![thread.0, lower, upper, t.id.0])?;
        while let Some(r) = group.next()? {
            if streaming.contains_key(&ItemId(r.get(0)?)) {
                continue;
            }
            bytes = bytes
                .saturating_add(r.get_ref(5)?.as_str()?.len())
                .saturating_add(r.get_ref(6)?.as_str()?.len())
                .saturating_add(96);
            let item = decode(r)?;
            oldest = oldest.min(item.id.0);
            page.items.push(item);
        }
        for i in streaming.values() {
            if i.id.0 <= lower
                || i.id.0 >= upper
                || !visible(i.id)
                || i.turn.is_some_and(|id| id != t.id)
            {
                continue;
            }
            oldest = oldest.min(i.id.0);
            bytes = bytes.saturating_add(json(i)?.len());
            page.items.push(i.clone());
        }
        upper = oldest;
        bytes = bytes.saturating_add(json(&t)?.len());
        page.turns.push(t);
        if bytes >= 1024 * 1024 || page.items.len() >= limit {
            page.more = current.is_some().then_some(upper);
            break;
        }
    }
    page.turns.reverse();
    page.items.sort_unstable_by_key(|i| i.id);
    Ok(page)
}
