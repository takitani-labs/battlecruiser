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
        let denied = |message: &str| {
            Ok(Err(CallError {
                code: ErrorCode::Denied,
                message: message.into(),
            }))
        };
        if !db::opens(&self.db, by)? {
            return denied(
                "This thread can't open others: an agent opened it, or the person turned that off.",
            );
        }
        if let Some(error) = self.unavailable(config.account)? {
            return Ok(Err(error));
        }
        // Another agent must not be a way around the mode that the person chose for this one.
        config.mode = from.config.mode;
        if config.mode.is_some() {
            let engine =
                |id| Ok::<_, rusqlite::Error>(db::account(&self.db, id)?.map(|a| a.engine));
            if engine(config.account)? != engine(from.config.account)? {
                return denied(
                    "The person chose a permission mode for this thread, which another vendor's agent does not have.",
                );
            }
        }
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
}
