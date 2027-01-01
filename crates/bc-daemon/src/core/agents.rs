use super::*;
use bc_engine::rows;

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
        if from.config.teleport.is_some() || !db::opens(&self.db, by)? {
            return Ok(denied(
                "This thread can't open others: an agent opened it, or the person turned that off.",
            ));
        }
        if let Some(id) = db::known(&self.db, request)? {
            return if db::opened_by(&self.db, id)? == Some(by) {
                Ok(Ok(Reply::Thread(id)))
            } else {
                Ok(denied("That request belongs to another thread."))
            };
        }
        if self.starting.contains_key(&request) {
            return Ok(Err(error(ErrorCode::Busy)));
        }
        if let Some(error) = self.unavailable(config.account)? {
            return Ok(Err(error));
        }
        config.mode = from.config.mode;
        if config.mode.is_some() {
            let engine =
                |id| Ok::<_, rusqlite::Error>(db::account(&self.db, id)?.map(|a| a.engine));
            if engine(config.account)? != engine(from.config.account)? {
                return Ok(denied(
                    "The other agent cannot use this thread's permission mode. Open it separately in Battlecruiser.",
                ));
            }
        }
        let (cwd, worktree) = db::worktree(&self.db, by)?;
        let id = self.begin(
            token.0,
            request,
            (from.project, cwd),
            config,
            Some(calls::First {
                was: Prompt::default(),
                prompt,
                interactive: false,
                approach: Some(Approach::Alone),
            }),
            (worktree.as_ref(), Some(by)),
        )?;
        self.record_delegated(by, id)?;
        Ok(Ok(Reply::Thread(id)))
    }

    /// Shows a thread opened by `parent`'s agent as a subagent item in `parent`'s conversation and list.
    fn record_delegated(&mut self, parent: ThreadId, child_id: ThreadId) -> Sql<()> {
        let Some(child) = db::thread(&self.db, child_id)? else {
            return Ok(());
        };
        let account = db::account(&self.db, child.config.account)?;
        let content = Content::Tool(delegated_tool(&child, account.as_ref()));
        self.edit(parent, |r, c| {
            let item = Item {
                id: ItemId(c.id()?),
                turn: r.turn.as_ref().map(|t| t.id),
                at: c.now,
                ended: None,
                status: Status::Running,
                content,
                parts: vec![],
            };
            db::save_item(&c.db, parent, None, None, &item)?;
            r.show(c, None, item)
        })
    }

    /// Keeps the subagent item in `parent` in step with delegated thread `child`.
    pub(super) fn sync_delegated(
        &mut self,
        parent: ThreadId,
        child: &Thread,
        active: bool,
        streaming: &BTreeMap<ItemId, Item>,
        ended: bool,
    ) -> Sql<()> {
        let Some(mut item) = db::delegated_item(&self.db, parent, child.id)? else {
            return Ok(());
        };
        let account = db::account(&self.db, child.config.account)?;
        let status = delegated_status(child, active, Some(item.status), ended, &self.db)?;
        let ended_at = match status {
            Status::Running => None,
            _ => item.ended.or(Some(self.now)),
        };
        let content = Content::Tool(delegated_tool(child, account.as_ref()));
        if item.status != status || item.ended != ended_at || item.content != content {
            item.status = status;
            item.ended = ended_at;
            item.content = content;
            db::save_item(&self.db, parent, None, None, &item)?;
            self.push(
                Some(parent),
                ServerMsg::Change(Change {
                    thread: parent,
                    turns: vec![],
                    items: vec![item.clone()],
                    removed: vec![],
                    live: None,
                }),
            );
            self.touched_subagents.insert((parent, item.id), true);
        }
        let (calls, line) = db::delegated_stats(&self.db, child.id, streaming)?;
        let changed = self
            .db
            .prepare_cached(
                "UPDATE items SET calls=?2, line=?3 WHERE id=?1 AND (calls<>?2 OR line<>?3)",
            )?
            .execute(params![item.id.0, calls, line])?;
        if changed > 0 {
            self.touched_subagents.insert((parent, item.id), true);
        }
        Ok(())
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

fn delegated_status(
    child: &Thread,
    active: bool,
    previous: Option<Status>,
    ended: bool,
    db: &Connection,
) -> Sql<Status> {
    if child.closed.is_none()
        && (active
            || matches!(
                child.state,
                State::Working | State::Approval | State::Question | State::Background
            ))
    {
        return Ok(Status::Running);
    }
    if matches!(child.state, State::Failed | State::Limited { .. }) {
        return Ok(Status::Failed);
    }
    if ended || previous.is_none_or(|s| s == Status::Running) {
        return Ok(if db::last_turn_stopped(db, child.id)? {
            Status::Stopped
        } else {
            Status::Done
        });
    }
    Ok(previous.unwrap_or(Status::Done))
}

fn delegated_sort(child: &Thread, account: Option<&Account>) -> String {
    let model = child
        .config
        .model
        .as_deref()
        .and_then(|id| {
            account
                .and_then(|a| a.models.iter().find(|m| m.id == id))
                .map(|m| m.name.as_str())
                .or(Some(id))
        })
        .or_else(|| account.and_then(|a| a.default_model_name()));
    let effort = child.config.effort.as_deref().or_else(|| {
        account.and_then(|a| a.effective_default_effort(child.config.model.as_deref()))
    });
    match (model, effort) {
        (Some(model), Some(effort)) if !effort.is_empty() => format!("{model} · {effort}"),
        (Some(model), _) => model.to_owned(),
        (None, _) => account
            .map(|a| {
                if a.agent.is_empty() {
                    a.engine.clone()
                } else {
                    a.agent.clone()
                }
            })
            .unwrap_or_default(),
    }
}

fn delegated_tool(child: &Thread, account: Option<&Account>) -> Tool {
    let engine = account.map_or_else(|| "agent".to_owned(), |a| a.engine.clone());
    Tool {
        name: engine.clone(),
        kind: ToolKind::Agent,
        label: rows::agent_label(&child.title),
        detail: delegated_sort(child, account),
        note: String::new(),
        changed: None,
        outside: Some(Outside {
            engine,
            account: Some(child.config.account),
            thread: Some(child.id),
        }),
    }
}

fn denied<T>(message: &str) -> Result<T, CallError> {
    Err(CallError {
        code: ErrorCode::Denied,
        message: message.into(),
    })
}
