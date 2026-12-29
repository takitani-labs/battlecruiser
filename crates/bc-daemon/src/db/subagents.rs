use super::page::decode;
use super::*;
use bc_engine::rows;
use rusqlite::types::ValueRef;
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

const ENTRY: &str = "SELECT id,parent,at,ended,status,content,calls,line,work,(
    SELECT account FROM turns WHERE thread=items.thread AND id<items.id ORDER BY id DESC LIMIT 1) FROM items";

fn entry(r: &Row<'_>) -> Result<Subagent> {
    let mut outside = None;
    let sort: Option<Sort> = match r.get_ref(8)? {
        ValueRef::Null => None,
        _ => Some(read(r, 8)?),
    };
    let (title, sort, work) = match (read(r, 5)?, sort) {
        (Content::Tool(tool), None) => {
            outside = tool.outside;
            (rows::agent_title(&tool.label).into(), tool.detail, None)
        }
        (Content::Tool(tool), Some(sort)) => {
            let work = Work {
                command: tool.detail,
                note: match r.get_ref(3)? {
                    ValueRef::Null => String::new(),
                    _ => tool.note,
                },
                sort,
            };
            (tool.label, work.sort.name().into(), Some(work))
        }
        _ => Default::default(),
    };
    let (engine, account, opened) = match outside {
        Some(Outside {
            engine,
            account,
            thread,
        }) => (Some(engine), account, thread),
        None => (None, r.get::<_, Option<i64>>(9)?.map(AccountId), None),
    };
    Ok(Subagent {
        id: ItemId(r.get(0)?),
        work,
        parent: r.get::<_, Option<i64>>(1)?.map(ItemId),
        account,
        engine,
        opened,
        title,
        sort,
        status: read(r, 4)?,
        at: r.get(2)?,
        ended: r.get(3)?,
        calls: r.get(6)?,
        line: r.get(7)?,
    })
}

pub fn subagents(db: &Connection, thread: ThreadId) -> Result<Vec<Subagent>> {
    let sql = format!("{ENTRY} WHERE thread=? AND calls IS NOT NULL ORDER BY id");
    db.prepare_cached(&sql)?
        .query_map([thread.0], entry)?
        .collect()
}

/// Without other work that runs on.
pub fn working_subagents(db: &Connection, thread: ThreadId) -> Result<Vec<Subagent>> {
    let sql = format!(
        "{ENTRY} WHERE thread=? AND calls IS NOT NULL AND work IS NULL AND ended IS NULL ORDER BY id"
    );
    db.prepare_cached(&sql)?
        .query_map([thread.0], entry)?
        .collect()
}

pub fn subagent(db: &Connection, id: ItemId) -> Result<Option<Subagent>> {
    db.prepare_cached(&format!("{ENTRY} WHERE id=? AND calls IS NOT NULL"))?
        .query_row([id.0], entry)
        .optional()
}

/// The subagent item in `parent` that represents delegated thread `child`.
pub fn delegated_item(db: &Connection, parent: ThreadId, child: ThreadId) -> Result<Option<Item>> {
    let id = db
        .prepare_cached(
            "SELECT id FROM items WHERE thread=?1 AND calls IS NOT NULL
             AND json_valid(content) AND CAST(content->>'$.tool.outside.thread' AS INTEGER)=?2
             LIMIT 1",
        )?
        .query_row([parent.0, child.0], |r| r.get::<_, i64>(0))
        .optional()?;
    id.map(|id| item(db, ItemId(id)))
        .transpose()
        .map(Option::flatten)
}

/// Tool call count and newest descriptive line from top-level items of delegated thread `child`.
pub fn delegated_stats(
    db: &Connection,
    child: ThreadId,
    running: &BTreeMap<ItemId, Item>,
) -> Result<(u32, String)> {
    let stored_calls: i64 = db
        .prepare_cached(
            "SELECT count(*) FROM items WHERE thread=? AND parent IS NULL AND content LIKE '{\"tool\":%'",
        )?
        .query_row([child.0], |r| r.get(0))?;
    let extra = running
        .values()
        .filter(|i| matches!(i.content, Content::Tool(_)))
        .count() as i64;
    let calls = stored_calls
        .saturating_add(extra)
        .clamp(0, i64::from(u32::MAX)) as u32;
    let words = |content: &Content| {
        let line = match content {
            Content::Tool(tool) => rows::line(&tool.label),
            Content::Text(text) => plain(&rows::line(text)),
            _ => return None,
        };
        (!line.is_empty()).then_some(line)
    };
    let live = running
        .values()
        .rev()
        .find_map(|i| Some((i.id, words(&i.content)?)));
    let mut stored = db.prepare_cached(
        "SELECT id,content FROM items WHERE thread=? AND parent IS NULL ORDER BY id DESC",
    )?;
    let mut rows = stored.query([child.0])?;
    while let Some(r) = rows.next()? {
        let item = ItemId(r.get(0)?);
        if live.as_ref().is_some_and(|(id, _)| *id > item) {
            break;
        }
        if !running.contains_key(&item)
            && let Some(line) = words(&read(r, 1)?)
        {
            return Ok((calls, line));
        }
    }
    Ok((calls, live.map(|(_, line)| line).unwrap_or_default()))
}

pub fn last_turn_stopped(db: &Connection, thread: ThreadId) -> Result<bool> {
    let outcome: Option<String> = db
        .prepare_cached(
            "SELECT outcome FROM turns WHERE thread=? AND ended IS NOT NULL ORDER BY id DESC LIMIT 1",
        )?
        .query_row([thread.0], |r| r.get(0))
        .optional()?
        .flatten();
    Ok(outcome
        .and_then(|raw| serde_json::from_str::<Outcome>(&raw).ok())
        .is_some_and(|o| o == Outcome::Stopped))
}

/// The thread of a subagent.
pub fn thread_of(db: &Connection, id: ItemId) -> Result<Option<ThreadId>> {
    db.prepare_cached("SELECT thread FROM items WHERE id=? AND calls IS NOT NULL")?
        .query_row([id.0], |r| r.get(0).map(ThreadId))
        .optional()
}

pub fn is_inside(db: &Connection, id: ItemId) -> Result<bool> {
    db.prepare_cached("SELECT 1 FROM items WHERE id=? AND parent IS NOT NULL")?
        .exists([id.0])
}

/// The newest thing in a subagent that has words, in one line. `running` holds the texts that are not stored yet.
pub fn last_line(
    db: &Connection,
    thread: ThreadId,
    id: ItemId,
    running: &BTreeMap<ItemId, Item>,
) -> Result<Option<String>> {
    let words = |content: &Content| {
        let line = match content {
            Content::Tool(tool) => rows::line(&tool.label),
            Content::Text(text) => plain(&rows::line(text)),
            _ => return None,
        };
        (!line.is_empty()).then_some(line)
    };
    let live = (running.values().rev())
        .filter(|i| i.turn == Some(TurnId(id.0)))
        .find_map(|i| Some((i.id, words(&i.content)?)));
    let mut stored = db.prepare_cached(
        "SELECT id,content FROM items WHERE thread=? AND parent=? ORDER BY id DESC",
    )?;
    let mut rows = stored.query([thread.0, id.0])?;
    while let Some(r) = rows.next()? {
        let item = ItemId(r.get(0)?);
        if live.as_ref().is_some_and(|(id, _)| *id > item) {
            break;
        }
        if !running.contains_key(&item)
            && let Some(line) = words(&read(r, 1)?)
        {
            return Ok(Some(line));
        }
    }
    Ok(live.map(|(_, line)| line))
}

/// A line of Markdown without the signs that a report often begins with.
fn plain(line: &str) -> String {
    let line = line.trim_start_matches('#').replace("**", "");
    line.replace('`', "").trim().to_owned()
}

/// The turn that a subagent is.
pub fn turn_inside(db: &Connection, thread: ThreadId, call: &Item) -> Result<Turn> {
    let last = call.parts.len().saturating_sub(1);
    let outcome = match call.status {
        Status::Running => None,
        Status::Done => Some(Outcome::Completed),
        Status::Stopped => Some(Outcome::Stopped),
        Status::Failed => {
            let words = match &call.content {
                Content::Tool(tool) => tool.note.clone(),
                _ => String::new(),
            };
            let message = match call.parts.get(last) {
                Some(part) if part.format == Format::Plain => body(db, call.id, last as u32)?,
                _ => None,
            };
            Some(Outcome::Failed(Failure::Agent {
                message: message.unwrap_or(words),
            }))
        }
    };
    let last = db
        .prepare_cached(
            "SELECT account FROM turns WHERE thread=? AND id<? ORDER BY id DESC LIMIT 1",
        )?
        .query_row([thread.0, call.id.0], |r| {
            Ok(r.get::<_, Option<_>>(0)?.map(AccountId))
        })
        .optional()?;
    let outside = match &call.content {
        Content::Tool(tool) => tool.outside.as_ref(),
        _ => None,
    };
    let account = match (outside, last) {
        (Some(outside), _) => outside.account,
        (None, Some(account)) => account,
        (None, None) => super::thread(db, thread)?.map(|t| t.config.account),
    };
    Ok(Turn {
        id: TurnId(call.id.0),
        account,
        by_agent: false,
        at: call.at,
        end: outcome.map(|outcome| End {
            at: call.ended.unwrap_or(call.at),
            outcome,
        }),
    })
}

/// What a subagent was asked: the first item in it.
pub fn asked(db: &Connection, call: &Item) -> Result<Option<Item>> {
    Ok(match call.parts.first() {
        Some(part) if part.format != Format::Plain => body(db, call.id, 0)?.map(|text| Item {
            id: call.id,
            turn: Some(TurnId(call.id.0)),
            at: call.at,
            ended: Some(call.at),
            status: Status::Done,
            content: Content::User(text.into()),
            parts: vec![part.clone()],
        }),
        _ => None,
    })
}

/// The newest items of a subagent before `before`.
pub fn page_inside(
    db: &Connection,
    thread: ThreadId,
    call: &Item,
    before: i64,
    limit: usize,
    running: &BTreeMap<ItemId, Item>,
) -> Result<Page> {
    let turn = Some(TurnId(call.id.0));
    let mut live = (running.values().rev())
        .filter(|i| i.turn == turn && i.id.0 < before)
        .peekable();
    let mut stored = db.prepare_cached(
        "SELECT id,parent,at,ended,status,content,parts FROM items
        WHERE thread=? AND parent=? AND id<? ORDER BY id DESC",
    )?;
    let mut stored = stored
        .query_map([thread.0, call.id.0, before], decode)?
        .filter(|i| !matches!(i, Ok(i) if running.contains_key(&i.id)))
        .peekable();
    let mut page = Page::default();
    let mut bytes = 0usize;
    loop {
        let newest_is_live = match (live.peek(), stored.peek()) {
            (None, None) => break,
            (Some(live), Some(Ok(stored))) => live.id > stored.id,
            (live, _) => live.is_some(),
        };
        if bytes >= 1024 * 1024 || page.items.len() >= limit {
            page.more = page.items.last().map(|i| i.id.0);
            break;
        }
        let item = if newest_is_live {
            live.next().cloned()
        } else {
            stored.next().transpose()?
        };
        if let Some(item) = item {
            bytes = bytes.saturating_add(json(&item)?.len());
            page.items.push(item);
        }
    }
    if page.more.is_none() && call.id.0 < before {
        page.items.extend(asked(db, call)?);
    }
    page.items.reverse();
    Ok(page)
}
