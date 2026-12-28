use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct BriefJob {
    pub thread: ThreadId,
    pub turn: Option<TurnId>,
    /// 1 = initial prompt (while Turn 1 runs), 2 = completed turn.
    pub stage: u8,
    pub engine: String,
    pub home: String,
    pub model: Option<String>,
    pub project: String,
    pub current_title: String,
    pub digest: String,
    pub want_title: bool,
    pub want_highlight: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BriefResult {
    pub title: Option<String>,
    pub highlight: Option<String>,
}

const MIN_FIRST_PROMPT_WORDS: usize = 3;

impl Core {
    /// Schedules an initial brief right when a new thread starts, if the prompt has enough words.
    pub(super) fn brief_start(
        &mut self,
        id: ThreadId,
        turn: Option<TurnId>,
        prompt: &Prompt,
    ) -> Sql<()> {
        let off = db::off(&self.db)?;
        let want_title = !off.contains(&Feature::AutoName);
        let want_highlight = !off.contains(&Feature::Highlights);
        if !want_title && !want_highlight {
            return Ok(());
        }
        let words = prompt.words();
        let count = words.split_whitespace().count();
        if count < MIN_FIRST_PROMPT_WORDS || (!prompt.pictures.is_empty() && count < 8) {
            return Ok(());
        }
        let (manual, auto_named) = db::title_flags(&self.db, id)?;
        let want_title = want_title && !manual && auto_named == 0;
        if !want_title && !want_highlight {
            return Ok(());
        }
        self.queue_brief(
            id,
            turn,
            1,
            format!("User request:\n{words}"),
            want_title,
            want_highlight,
        )
    }

    /// Schedules a brief when a turn completes.
    pub(super) fn brief_turn(&mut self, id: ThreadId, turn: TurnId, outcome: &Outcome) -> Sql<()> {
        if *outcome != Outcome::Completed {
            return Ok(());
        }
        let off = db::off(&self.db)?;
        let auto_name = !off.contains(&Feature::AutoName);
        let want_highlight = !off.contains(&Feature::Highlights);
        if !auto_name && !want_highlight {
            return Ok(());
        }
        let (manual, auto_named) = db::title_flags(&self.db, id)?;
        // Refine the title from the full turn if it hasn't been auto-named yet (e.g. picture-only or very short prompt).
        let want_title = auto_name && !manual && auto_named == 0;
        if !want_title && !want_highlight {
            return Ok(());
        }
        let digest = db::turn_digest(&self.db, id, turn)?;
        if digest.trim().is_empty() {
            return Ok(());
        }
        self.queue_brief(id, Some(turn), 2, digest, want_title, want_highlight)
    }

    fn queue_brief(
        &mut self,
        id: ThreadId,
        turn: Option<TurnId>,
        stage: u8,
        digest: String,
        want_title: bool,
        want_highlight: bool,
    ) -> Sql<()> {
        let Some(thread) = self
            .active
            .get(&id)
            .map(|r| r.row.clone())
            .or(db::thread(&self.db, id)?)
        else {
            return Ok(());
        };
        let Some(account) = db::account(&self.db, thread.config.account)? else {
            return Ok(());
        };
        if !account.in_use() || account.limited_until.is_some_and(|until| until > self.now) {
            return Ok(());
        }
        let project = db::projects(&self.db, Some(thread.project))?
            .pop()
            .map(|p| p.name)
            .unwrap_or_default();
        self.out.push(Out::Brief(BriefJob {
            thread: id,
            turn,
            stage,
            engine: account.engine,
            home: account.home,
            model: thread.config.model,
            project,
            current_title: thread.title,
            digest,
            want_title,
            want_highlight,
        }));
        Ok(())
    }

    pub(super) fn briefed(
        &mut self,
        id: ThreadId,
        turn: Option<TurnId>,
        stage: u8,
        result: BriefResult,
    ) -> Sql<()> {
        if !self.exists(Place::Thread(id))? {
            return Ok(());
        }
        let off = db::off(&self.db)?;
        let (manual, _) = db::title_flags(&self.db, id)?;
        let apply_title = !off.contains(&Feature::AutoName) && !manual;
        let apply_highlight = !off.contains(&Feature::Highlights);
        if !apply_title && !apply_highlight {
            return Ok(());
        }
        let highlight_id = if apply_highlight && result.highlight.is_some() {
            Some(self.id()?)
        } else {
            None
        };
        self.edit(id, |r, c| {
            if apply_title && let Some(title) = result.title {
                r.row.title = title;
                db::set_auto_named(&c.db, id, stage)?;
            }
            if let (Some(hid), Some(text)) = (highlight_id, result.highlight) {
                db::upsert_highlight(&c.db, hid, id, turn, c.now, &text)?;
                let (highlights, more) = db::highlights(&c.db, id)?;
                r.row.highlights = highlights;
                r.row.highlights_more = more;
            }
            Ok(())
        })
    }
}
