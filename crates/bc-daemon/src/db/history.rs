use super::*;

const BUDGET: usize = 32 * 1024;

/// A turn can end before the agent reads anything. Only a user message in the transcript
/// means it received the history that went with that message.
pub(crate) fn history(
    db: &Connection,
    thread: ThreadId,
    engine: &str,
    resuming: bool,
) -> Result<Option<String>> {
    // Imported turns have no account. Until the first copy, the original session
    // identifies their engine even if a second one started but read nothing.
    let mut statement = db.prepare_cached(
        r#"SELECT COALESCE(a.engine,
                    (SELECT engine FROM sessions WHERE thread=?1 AND copy_of IS NOT NULL)),
                  i.content FROM items i
           LEFT JOIN turns t ON t.id=i.turn LEFT JOIN accounts a ON a.id=t.account
           WHERE i.thread=?1 AND i.parent IS NULL
             AND (i.content LIKE '{"user":%' OR i.content LIKE '{"text":%'
                  OR i.content LIKE '{"notice":{"said":%')
           ORDER BY i.id DESC"#,
    )?;
    let mut rows = statement.query([thread.0])?;
    let mut remaining = BUDGET;
    let mut messages = Vec::new();
    let mut cut = false;
    while let Some(row) = rows.next()? {
        let agent = row.get_ref(0)?.as_str_or_null()?;
        let known = agent.map_or(resuming, |a| a == engine);
        let (role, text) = match read::<Content>(row, 1)? {
            Content::User(_) if known => break,
            Content::User(prompt) => ("user", prompt.words()),
            Content::Text(text) if !known => (agent.unwrap_or("assistant"), text),
            Content::Notice(Notice::Said { text, .. }) if text == bc_engine::told::CLEARED => break,
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        let start = text.ceil_char_boundary(text.len().saturating_sub(remaining));
        if start > 0 {
            cut = true;
        }
        if start < text.len() {
            let line = json(&(role, &text[start..]))?;
            remaining = remaining.saturating_sub(line.len() + 1);
            messages.push(line);
        }
        if cut {
            break;
        }
    }
    if messages.is_empty() {
        return Ok(None);
    }
    let mut history = String::from(
        "Earlier messages in this Battlecruiser thread, oldest first. Each JSON line gives the speaker and their words. Use this as background only. The current user request follows the history.\n",
    );
    if cut {
        history.push_str("Earlier text was omitted to fit the context limit.\n");
    }
    for line in messages.into_iter().rev() {
        history.push_str(&line);
        history.push('\n');
    }
    history.push_str("End of previous messages.\n\n");
    Ok(Some(history))
}
