use super::*;

impl Core {
    /// The agent of `by` opens a thread beside its own.
    pub(super) fn start_for(
        &mut self,
        token: Token,
        request: RequestId,
        by: ThreadId,
        mut config: Config,
        prompt: Prompt,
    ) -> Sql<Result<Reply, CallError>> {
        let Some(from) = db::thread(&self.db, by)? else {
            return Ok(Err(error(ErrorCode::NotFound)));
        };
        if !db::opens(&self.db, by)? {
            return Ok(denied(
                "This thread can't open others: an agent opened it, or the person turned that off.",
            ));
        }
        if let Some(error) = self.unavailable(config.account)? {
            return Ok(Err(error));
        }
        // Modes are the vendor's own, so the agent of another one works in its default.
        let engine = |id| Ok::<_, rusqlite::Error>(db::account(&self.db, id)?.map(|a| a.engine));
        let same = engine(config.account)? == engine(from.config.account)?;
        config.mode = from.config.mode.filter(|_| same);
        let (cwd, worktree) = db::worktree(&self.db, by)?;
        let id = self.begin(
            token.0,
            request,
            (from.project, cwd),
            config,
            (Prompt::default(), prompt),
            (worktree.as_ref(), Some(by)),
        )?;
        Ok(Ok(Reply::Thread(id)))
    }

    /// The agent of `by` answers for the person.
    pub(super) fn may_answer(
        &self,
        by: ThreadId,
        thread: &Thread,
        answer: &Answer,
    ) -> Sql<Result<(), CallError>> {
        if db::opened_by(&self.db, thread.id)? != Some(by) || !db::opens(&self.db, by)? {
            return Ok(denied(
                "Only the agent that opened this thread can answer in it.",
            ));
        }
        let chosen = |thread: &Thread| thread.config.mode.is_some();
        let from = db::thread(&self.db, by)?;
        if *answer == Answer::Allow && (chosen(thread) || from.as_ref().is_some_and(chosen)) {
            return Ok(denied(
                "The person chose a permission mode for this, so only they can allow it, in Battlecruiser.",
            ));
        }
        Ok(Ok(()))
    }
}

fn denied<T>(message: &str) -> Result<T, CallError> {
    Err(CallError {
        code: ErrorCode::Denied,
        message: message.into(),
    })
}
