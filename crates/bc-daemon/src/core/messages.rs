use super::*;

/// What an agent hears whose turn ended with the daemon. It is in the conversation, where the person reads it too.
const GO_ON: &str = "Battlecruiser or the computer went down while you were working. Your turn was cut, and the commands that you had running ended with it. Check what is done, then go on from there. Answer in the language of this conversation.";

impl Run {
    pub(super) fn waiting(&self) -> impl Iterator<Item = &Pending> {
        self.live
            .pending
            .iter()
            .filter(|p| p.state == PendingState::Waiting)
    }

    pub(super) fn send(
        &mut self,
        c: &mut Core,
        by: Client,
        request: RequestId,
        prompt: Prompt,
    ) -> Sql<()> {
        let id = self.row.id;
        let removed = db::update_unsent(&c.db, self.row.project, Some(id), &prompt, None)?;
        c.unsent(id, None, removed);
        let phone = c.clients.get(&by).and_then(|c| c.phone);
        let state = PendingState::Waiting;
        c.db.prepare_cached(
            "INSERT INTO pending(thread,request,text,pictures,state,phone,at) VALUES(?,?,?,?,?,?,?)",
        )?
        .execute(params![
            id.0,
            request.as_bytes(),
            prompt.text,
            db::json(&prompt.pictures)?,
            db::json(&state)?,
            phone.map(|phone| phone.0),
            c.now
        ])?;
        if db::record_quick_reply(&c.db, self.row.project, &prompt, c.now)?
            && !db::off(&c.db)?.contains(&Feature::QuickReplies)
        {
            c.push(None, ServerMsg::QuickRepliesChanged);
        }
        c.record_prompt_links(id, &prompt)?;
        self.clear_suggestion(c);
        self.row.returned = c.now;
        self.row.closed = None;
        self.row.snoozed = None;
        if self.process == Process::Interactive && self.begun && self.waiting().next().is_none() {
            self.terminal_followups = true;
        }
        self.live.pending.push(Pending {
            request,
            prompt: prompt.clone(),
            state,
        });
        self.changed();
        // A running CLI starts its next turn when the session record arrives.
        if self.process != Process::Interactive {
            self.open(c, false)?;
        }
        match self.process {
            Process::Up if self.sent_to_agent(request) => self.tell(
                c,
                Control::Message {
                    request,
                    history: self.history.clone(),
                    prompt: self.for_agent(c, prompt)?,
                },
            ),
            Process::None => self.start(c)?,
            Process::Up | Process::Leaving | Process::Interactive => {}
        }
        Ok(())
    }

    /// The account is there, and the person does not use it any more.
    pub(super) fn has_no_account(&self, c: &Core) -> Sql<Option<CallError>> {
        let account = db::account(&c.db, self.row.config.account)?;
        let gone = self.turn.is_none() && account.is_some_and(|a| a.used != Some(true));
        Ok(gone.then(|| CallError {
            code: ErrorCode::NotFound,
            message: "The account of this thread is not in use any more. Choose another one in the window.".into(),
        }))
    }

    pub(super) fn go_on(&mut self, c: &mut Core, by: Client) -> Sql<()> {
        let unread = |p: &&Pending| p.state == PendingState::NotSent;
        let unread: Vec<_> = self.live.pending.iter().filter(unread).cloned().collect();
        self.send(c, by, RequestId::new_v4(), GO_ON.to_owned().into())?;
        for p in unread {
            self.remove(c, p.request)?;
            self.send(c, by, p.request, p.prompt)?;
        }
        Ok(())
    }

    pub(super) fn start(&mut self, c: &mut Core) -> Sql<()> {
        let config = self.row.config.clone();
        let Some(account) = db::account(&c.db, config.account)? else {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        };
        let (cwd, resume, copy_of) =
            c.db.prepare_cached(
                "SELECT cwd,session,copy_of FROM threads t
                 LEFT JOIN sessions s ON s.thread=t.id AND s.engine=? WHERE t.id=?",
            )?
            .query_row(params![account.engine, self.row.id.0], |r| {
                Ok((r.get(0)?, r.get::<_, Option<String>>(1)?, r.get(2)?))
            })?;
        let (_, worktree) = db::worktree(&c.db, self.row.id)?;
        if self.live.interactive.is_none() && self.last.is_some() {
            self.history = db::history(&c.db, self.row.id, &account.engine, resume.is_some())?;
        }
        let opens = config.teleport.is_none() && db::opens(&c.db, self.row.id)?;
        let mut hint = None;
        if opens
            && self.live.interactive.is_none()
            && resume.is_none()
            && let AgentHint {
                enabled: true,
                text,
            } = db::agent_hint(&c.db)?
        {
            if let Some(history) = &mut self.history {
                history.insert_str(0, &format!("{text}\n\n"));
            } else {
                // History holds later messages until the first is read. A hint alone must not.
                hint = Some(text);
            }
        }
        let chosen = config.model.as_deref();
        let own_effort = account
            .effective_model(chosen)
            .and_then(|m| m.effort.clone());
        let effort = config
            .effort
            .or_else(|| account.default_effort_override(chosen).map(str::to_owned));
        let model = config
            .model
            .or_else(|| account.default_model_override().map(str::to_owned));
        let start_config = Config {
            model,
            effort,
            ..config
        };
        self.commands = None;
        self.retire_when_idle = false;
        let available = account.in_use();
        let start = Start {
            engine: account.engine,
            home: account.home,
            cwd,
            resume,
            copy_of,
            config: start_config,
            first_model: account.models.into_iter().next().map(|m| m.id),
            own_effort,
            worktree,
            opens,
            first: self
                .live
                .interactive
                .and_then(|_| self.waiting().next().map(|p| p.prompt.clone())),
        };
        if let Some(owner) = self.live.interactive {
            if c.stopping || !available || db::off(&c.db)?.contains(&Feature::Terminal) {
                return self.terminal_ended(c, Some("The agent could not start. Check the account and Terminal setting, then try again.".into()));
            }
            self.process = Process::Interactive;
            c.out
                .push(Out::Interact(self.row.id, owner.instance, start));
            return Ok(());
        }
        self.process = Process::Up;
        c.out.push(Out::Start(self.row.id, start));
        self.send_waiting(c, hint)?;
        if c.next_program.is_some() {
            self.tell(c, Control::Leave);
        }
        Ok(())
    }

    fn sent_to_agent(&self, request: RequestId) -> bool {
        self.history.is_none() || self.waiting().next().is_some_and(|p| p.request == request)
    }

    /// The prompt for the agent. The conversation keeps the words of the person.
    fn for_agent(&self, c: &Core, mut prompt: Prompt) -> Sql<Prompt> {
        if self.row.config.teleport.is_none()
            && let Some(text) = crate::skills::told(&c.db, self.row.id, &prompt.text)?
        {
            prompt.text = text;
        }
        Ok(prompt)
    }

    pub(super) fn send_waiting(&self, c: &mut Core, mut hint: Option<String>) -> Sql<()> {
        for p in self.waiting() {
            let prompt = self.for_agent(c, p.prompt.clone())?;
            self.tell(
                c,
                Control::Message {
                    request: p.request,
                    history: hint.take().or_else(|| self.history.clone()),
                    prompt,
                },
            );
            if self.history.is_some() {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn delivered(&mut self, c: &mut Core, request: RequestId, read: bool) -> Sql<()> {
        let first = self.history.is_some() && self.sent_to_agent(request);
        self.resolve(c, request, read)?;
        if first {
            if read {
                self.history = None;
            }
            if c.next_program.is_some() {
                // Leave already went down the pipe. Only the new daemon can send the rest.
                self.send_after_reload = true;
            } else {
                self.send_waiting(c, None)?;
            }
        }
        Ok(())
    }

    pub(super) fn take_back(
        &mut self,
        c: &mut Core,
        token: Token,
        request: RequestId,
    ) -> Sql<Option<Result<Reply, CallError>>> {
        let Some(p) = self.live.pending.iter().find(|p| p.request == request) else {
            return Ok(Some(Err(error(ErrorCode::Gone))));
        };
        if p.state == PendingState::Waiting
            && self.process == Process::Up
            && self.sent_to_agent(request)
        {
            let calls = self.back.entry(request).or_default();
            calls.push(token);
            if calls.len() == 1 {
                self.command(c, Command::TakeBack(request));
            }
            return Ok(None);
        }
        self.give_back(c, request)?;
        self.end_unbegun(c)?;
        Ok(Some(Ok(Reply::Done)))
    }

    fn give_back(&mut self, c: &Core, request: RequestId) -> Sql<()> {
        c.db.prepare_cached(
            "INSERT OR IGNORE INTO taken_back SELECT request,phone FROM pending
             WHERE request=? AND (phone IS NULL OR phone IN (SELECT id FROM phones))",
        )?
        .execute([request.as_bytes()])?;
        self.remove(c, request)
    }

    fn remove(&mut self, c: &Core, request: RequestId) -> Sql<()> {
        c.db.prepare_cached("DELETE FROM pending WHERE request=?")?
            .execute([request.as_bytes()])?;
        self.live.pending.retain(|p| p.request != request);
        self.changed();
        Ok(())
    }

    pub(super) fn resolve(&mut self, c: &mut Core, request: RequestId, read: bool) -> Sql<()> {
        let Some(p) = self.live.pending.iter_mut().find(|p| {
            p.request == request
                && (p.state == PendingState::Waiting
                    || read
                        && self.process == Process::Interactive
                        && p.state == PendingState::Unsure)
        }) else {
            return Ok(());
        };
        let mut back = self.back.remove(&request).unwrap_or_default();
        back.retain(|token| c.clients.contains_key(&token.0));
        if read {
            let prompt = std::mem::take(&mut p.prompt);
            self.remove(c, request)?;
            self.insert(c, Content::User(prompt), Some(request))?;
        } else if !back.is_empty() {
            self.give_back(c, request)?;
        } else {
            p.state = PendingState::NotSent;
            c.db.prepare_cached("UPDATE pending SET state=? WHERE request=?")?
                .execute(params![db::json(&p.state)?, request.as_bytes()])?;
            self.changed();
        }
        for (n, token) in back.into_iter().enumerate() {
            self.resolved.push((
                token,
                // The message goes to one window only.
                if read || n > 0 {
                    Err(error(ErrorCode::Gone))
                } else {
                    Ok(Reply::Done)
                },
            ));
        }
        Ok(())
    }
}
