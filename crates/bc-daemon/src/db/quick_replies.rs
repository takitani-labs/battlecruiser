use super::*;

const MAX_QUICK_REPLIES: usize = 6;
const RECENT_MESSAGES: &str = r#"SELECT items.id,threads.project,items.at FROM items
    JOIN threads ON threads.id=items.thread
    WHERE items.parent IS NULL AND items.content LIKE '{"user":%' AND NOT threads.arriving
    ORDER BY items.id DESC LIMIT 2000"#;

fn normalize_quick_reply(prompt: &Prompt) -> Option<(String, String)> {
    let text = &prompt.text;
    if !prompt.pictures.is_empty() || text.contains(['\n', '\r']) {
        return None;
    }
    let mut display = String::new();
    for (i, word) in text.split_whitespace().enumerate() {
        if i == 8 || word.chars().nth(60).is_some() || (word.contains('/') && word != "/") {
            return None;
        }
        if i != 0 {
            display.push(' ');
        }
        display.push_str(word);
    }
    if display.starts_with('/')
        || display.chars().nth(60).is_some()
        || !display.chars().any(char::is_alphanumeric)
        || ["[Image #", "[Tab #", "[Link #", "```"]
            .iter()
            .any(|part| display.contains(part))
    {
        return None;
    }
    let norm = display
        .trim_end_matches(['.', ',', '!', '?', ';', ':'])
        .trim_end()
        .to_lowercase();
    Some((norm, display))
}

pub(crate) fn record_quick_reply(
    db: &Connection,
    project: ProjectId,
    prompt: &Prompt,
    now: Millis,
) -> Result<bool> {
    let Some((norm, display)) = normalize_quick_reply(prompt) else {
        return Ok(false);
    };
    db.prepare_cached(
        "INSERT INTO quick_replies(norm,project,text,count,last_at)
         VALUES(?1,0,?2,1,?3),(?1,?4,?2,1,?3)
         ON CONFLICT(norm,project) DO UPDATE SET count=count+1,last_at=excluded.last_at,text=excluded.text",
    )?.execute(params![norm, display, now, project.0])?;
    Ok(true)
}

pub(super) fn seed_quick_replies(db: &Connection) -> Result<()> {
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM quick_replies_meta WHERE seeded=1)",
        [],
        |r| r.get(0),
    )? {
        return Ok(());
    }
    let mut recent = db.prepare(RECENT_MESSAGES)?;
    let recent = recent
        .query_map([], |r| Ok((r.get(0)?, ProjectId(r.get(1)?), r.get(2)?)))?
        .collect::<Result<Vec<_>>>()?;
    for (id, project, at) in recent.into_iter().rev() {
        if let Some(entry) = sent::entry(db, id, false)? {
            record_quick_reply(db, project, &entry.prompt, at)?;
        }
    }
    db.execute("INSERT INTO quick_replies_meta VALUES(1)", [])?;
    Ok(())
}

pub(crate) fn change_quick_reply(
    db: &Connection,
    norm: &str,
    action: QuickReplyAction,
) -> Result<()> {
    let sql = match action {
        QuickReplyAction::Pin => "UPDATE quick_replies SET pinned=1,hidden=0 WHERE norm=?",
        QuickReplyAction::Unpin => "UPDATE quick_replies SET pinned=0 WHERE norm=?",
        QuickReplyAction::Hide => "UPDATE quick_replies SET hidden=1,pinned=0 WHERE norm=?",
    };
    db.execute(sql, [norm])?;
    Ok(())
}

struct Candidate {
    reply: QuickReply,
    last_at: Millis,
    score: f64,
}

pub(crate) fn list_quick_replies(
    db: &Connection,
    project: Option<ProjectId>,
    now: Millis,
) -> Result<Vec<QuickReply>> {
    let mut statement = db.prepare_cached(
        "SELECT norm,project,text,count,last_at,pinned FROM quick_replies q
         WHERE project IN (0,?1) AND (pinned OR count>=2)
         AND NOT EXISTS (SELECT 1 FROM quick_replies h WHERE h.norm=q.norm AND h.project IN (0,?1) AND h.hidden)
         ORDER BY norm,project",
    )?;
    let mut rows = statement.query([project.map(|p| p.0)])?;
    let mut choices: Vec<Candidate> = Vec::new();
    while let Some(row) = rows.next()? {
        let norm: String = row.get(0)?;
        let local = row.get::<_, i64>(1)? != 0;
        let text = row.get(2)?;
        let count: i64 = row.get(3)?;
        let last_at: Millis = row.get(4)?;
        let pinned: bool = row.get(5)?;
        let age_days = now.saturating_sub(last_at).max(0) as f64 / 86_400_000.0;
        let recency = 1.0 / (1.0 + age_days / 14.0);
        let score = (count as f64).ln_1p() * (0.4 + 0.6 * recency) * if local { 1.25 } else { 1.0 };
        if let Some(prev) = choices.last_mut().filter(|c| c.reply.norm == norm) {
            prev.reply.text = text;
            prev.reply.pinned |= pinned;
            prev.last_at = prev.last_at.max(last_at);
            prev.score = prev.score.max(score);
        } else {
            choices.push(Candidate {
                reply: QuickReply { norm, text, pinned },
                last_at,
                score,
            });
        }
    }
    choices.sort_unstable_by(|a, b| {
        b.reply
            .pinned
            .cmp(&a.reply.pinned)
            .then_with(|| {
                if a.reply.pinned {
                    std::cmp::Ordering::Equal
                } else {
                    b.score.total_cmp(&a.score)
                }
            })
            .then_with(|| b.last_at.cmp(&a.last_at))
            .then_with(|| a.reply.norm.cmp(&b.reply.norm))
    });
    Ok(choices
        .into_iter()
        .take(MAX_QUICK_REPLIES)
        .map(|c| c.reply)
        .collect())
}

#[cfg(test)]
mod tests;
