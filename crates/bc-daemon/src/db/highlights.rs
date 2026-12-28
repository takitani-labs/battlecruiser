use super::read;
use bc_proto::{Content, Highlight, Millis, ThreadId, TurnId};
use rusqlite::{Connection, Result, params};
use std::collections::HashMap;

/// Sent with each `Thread`; older ones remain in SQLite and are counted in `Thread::highlights_more`.
pub(crate) const MAX_SHOWN: usize = 10;

const MAX_PROMPT_CHARS: usize = 1200;
const MAX_ANSWER_CHARS: usize = 2000;
const MAX_TOOLS: usize = 20;

pub(crate) fn highlights(db: &Connection, thread: ThreadId) -> Result<(Vec<Highlight>, u32)> {
    let mut rows = db
        .prepare_cached("SELECT at,text FROM highlights WHERE thread=? ORDER BY id DESC LIMIT ?")?;
    let list: Vec<Highlight> = rows
        .query_map(params![thread.0, MAX_SHOWN as i64], |r| {
            Ok(Highlight {
                at: r.get(0)?,
                text: r.get(1)?,
            })
        })?
        .collect::<Result<_>>()?;
    let total: u32 = db
        .prepare_cached("SELECT count(*) FROM highlights WHERE thread=?")?
        .query_row([thread.0], |r| r.get(0))?;
    let more = total.saturating_sub(list.len() as u32);
    Ok((list, more))
}

pub(crate) fn all_highlights(db: &Connection) -> Result<HashMap<ThreadId, (Vec<Highlight>, u32)>> {
    let mut out: HashMap<ThreadId, (Vec<Highlight>, u32)> = HashMap::new();
    let mut rows =
        db.prepare_cached("SELECT thread,at,text FROM highlights ORDER BY thread, id DESC")?;
    let mut query = rows.query([])?;
    while let Some(r) = query.next()? {
        let id = ThreadId(r.get(0)?);
        let entry = out.entry(id).or_default();
        if entry.0.len() < MAX_SHOWN {
            entry.0.push(Highlight {
                at: r.get(1)?,
                text: r.get(2)?,
            });
        } else {
            entry.1 = entry.1.saturating_add(1);
        }
    }
    Ok(out)
}

pub(crate) fn upsert_highlight(
    db: &Connection,
    id: i64,
    thread: ThreadId,
    turn: Option<TurnId>,
    at: Millis,
    text: &str,
) -> Result<()> {
    if let Some(turn_id) = turn {
        let updated = db
            .prepare_cached("UPDATE highlights SET at=?,text=? WHERE thread=? AND turn=?")?
            .execute(params![at, text, thread.0, turn_id.0])?;
        if updated > 0 {
            return Ok(());
        }
    }
    db.prepare_cached("INSERT INTO highlights(id,thread,turn,at,text) VALUES(?,?,?,?,?)")?
        .execute(params![id, thread.0, turn.map(|t| t.0), at, text])?;
    Ok(())
}

pub(crate) fn title_flags(db: &Connection, thread: ThreadId) -> Result<(bool, u8)> {
    db.prepare_cached("SELECT manual_title,auto_named FROM threads WHERE id=?")?
        .query_row([thread.0], |r| Ok((r.get(0)?, r.get(1)?)))
}

pub(crate) fn set_manual_title(db: &Connection, thread: ThreadId) -> Result<()> {
    db.prepare_cached("UPDATE threads SET manual_title=1 WHERE id=?")?
        .execute([thread.0])?;
    Ok(())
}

pub(crate) fn set_auto_named(db: &Connection, thread: ThreadId, stage: u8) -> Result<()> {
    db.prepare_cached("UPDATE threads SET auto_named=max(auto_named,?) WHERE id=?")?
        .execute(params![stage, thread.0])?;
    Ok(())
}

/// Turn summary for the brief and the last user message to check for echoes.
pub(crate) fn turn_digest(
    db: &Connection,
    thread: ThreadId,
    turn: TurnId,
) -> Result<(String, String)> {
    let mut rows = db.prepare_cached(
        "SELECT content FROM items WHERE thread=? AND turn=? AND parent IS NULL ORDER BY id",
    )?;
    let mut query = rows.query(params![thread.0, turn.0])?;
    let mut prompts = Vec::new();
    let mut tools = Vec::new();
    let mut answers = Vec::new();
    while let Some(r) = query.next()? {
        let Ok(content) = read::<Content>(r, 0) else {
            continue;
        };
        match content {
            Content::User(prompt) => {
                let words = prompt.words();
                let words = words.trim();
                if !words.is_empty() {
                    prompts.push(words.to_owned());
                } else if !prompt.pictures.is_empty() {
                    prompts.push(format!("[{} picture(s)]", prompt.pictures.len()));
                }
            }
            Content::Tool(tool) => {
                if tools.len() < MAX_TOOLS {
                    let mut entry = tool.label;
                    if !tool.detail.is_empty() && !entry.contains(&tool.detail) {
                        entry.push_str(" (");
                        entry.push_str(&cut(&tool.detail, 80));
                        entry.push(')');
                    }
                    tools.push(entry);
                }
            }
            Content::Text(text) => {
                let text = text.trim();
                if !text.is_empty() {
                    answers.push(text.to_owned());
                }
            }
            Content::Thinking(_) | Content::Notice(_) => {}
        }
    }
    let mut out = String::new();
    if !prompts.is_empty() {
        out.push_str("User request:\n");
        out.push_str(&cut(&prompts.join("\n"), MAX_PROMPT_CHARS));
        out.push('\n');
    }
    if !tools.is_empty() {
        out.push_str("\nActions taken:\n");
        for tool in tools {
            out.push_str("- ");
            out.push_str(&tool);
            out.push('\n');
        }
    }
    if !answers.is_empty() {
        out.push_str("\nAssistant response:\n");
        out.push_str(&tail(&answers.join("\n\n"), MAX_ANSWER_CHARS));
        out.push('\n');
    }
    Ok((out, prompts.pop().unwrap_or_default()))
}

fn cut(s: &str, max_chars: usize) -> String {
    if s.chars().nth(max_chars).is_none() {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn tail(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_owned();
    }
    let skip = count - max_chars;
    let mut out = String::from("…");
    out.extend(s.chars().skip(skip));
    out
}
