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
    pub want_suggestion: bool,
    pub suggestion_epoch: u64,
    pub last_user_prompt: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BriefResult {
    pub title: Option<String>,
    pub highlight: Option<String>,
    pub suggestion: Option<String>,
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
        let words = prompt.words();
        let count = words.split_whitespace().count();
        if count < MIN_FIRST_PROMPT_WORDS || (!prompt.pictures.is_empty() && count < 8) {
            return Ok(());
        }
        self.queue_brief(id, turn, Some(words))
    }

    pub(super) fn brief_turn(&mut self, id: ThreadId, turn: TurnId, outcome: &Outcome) -> Sql<()> {
        if *outcome == Outcome::Completed {
            self.queue_brief(id, Some(turn), None)?;
        }
        Ok(())
    }

    fn queue_brief(
        &mut self,
        id: ThreadId,
        turn: Option<TurnId>,
        first: Option<String>,
    ) -> Sql<()> {
        let off = db::off(&self.db)?;
        let (manual, auto_named) = db::title_flags(&self.db, id)?;
        let want_title = !off.contains(&Feature::AutoName) && !manual && auto_named == 0;
        let want_highlight = !off.contains(&Feature::Highlights);
        let want_suggestion = first.is_none() && !off.contains(&Feature::NextPrompt);
        if !want_title && !want_highlight && !want_suggestion {
            return Ok(());
        }
        let Some(thread) = db::thread(&self.db, id)? else {
            return Ok(());
        };
        if thread.closed.is_some() {
            return Ok(());
        }
        let (stage, digest, last_user_prompt) = if let Some(words) = first {
            (1, format!("User request:\n{words}"), words)
        } else if let Some(turn) = turn {
            let (digest, last) = db::turn_digest(&self.db, id, turn)?;
            if digest.is_empty() {
                return Ok(());
            }
            (2, digest, last)
        } else {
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
        if want_suggestion {
            self.suggestion_epoch += 1;
            self.pending_suggestions.insert(id, self.suggestion_epoch);
        }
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
            want_suggestion,
            suggestion_epoch: self.suggestion_epoch,
            last_user_prompt,
        }));
        Ok(())
    }

    pub(super) fn briefed(
        &mut self,
        id: ThreadId,
        turn: Option<TurnId>,
        stage: u8,
        suggestion_epoch: u64,
        result: BriefResult,
    ) -> Sql<()> {
        if !self.exists(Place::Thread(id))? {
            return Ok(());
        }
        let off = db::off(&self.db)?;
        let (manual, _) = db::title_flags(&self.db, id)?;
        let apply_title = !off.contains(&Feature::AutoName) && !manual;
        let apply_highlight = !off.contains(&Feature::Highlights);
        let apply_suggestion = stage == 2
            && !off.contains(&Feature::NextPrompt)
            && self.pending_suggestions.get(&id) == Some(&suggestion_epoch);
        if apply_suggestion {
            self.pending_suggestions.remove(&id);
        }
        if !apply_title && !apply_highlight && !apply_suggestion {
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
            if apply_suggestion
                && r.row.closed.is_none()
                && r.turn.is_none()
                && r.last.is_some_and(|(t, _)| Some(t) == turn)
                && !r.row.needs_you()
                && let (Some(turn), Some(text)) = (turn, result.suggestion)
            {
                r.row.suggestion = Some(Suggestion { turn, text });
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
