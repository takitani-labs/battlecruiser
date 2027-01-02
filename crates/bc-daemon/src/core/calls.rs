use super::*;
use crate::files;

pub(super) struct First {
    pub was: Prompt,
    pub prompt: Prompt,
    pub interactive: bool,
    /// `None`: as the person set it for new threads.
    pub approach: Option<Approach>,
}

pub(super) fn thread(call: &Call) -> Option<ThreadId> {
    match call {
        Call::Interact {
            place: Place::Thread(thread),
            ..
        }
        | Call::Send { thread, .. }
        | Call::Resume { thread, .. }
        | Call::Stop { thread, .. }
        | Call::TakeBack { thread, .. }
        | Call::Answer { thread, .. }
        | Call::AnswerFor { thread, .. }
        | Call::Configure { thread, .. }
        | Call::SetApproach { thread, .. }
        | Call::Rename { thread, .. }
        | Call::CloseThread { thread, .. }
        | Call::ReopenThread { thread }
        | Call::SnoozeThread { thread }
        | Call::UnsnoozeThread { thread }
        | Call::Seen { thread, .. }
        | Call::RemoveWorktree { thread } => Some(*thread),
        _ => None,
    }
}

pub(crate) fn check_message(prompt: &Prompt) -> Result<(), CallError> {
    if prompt.is_blank() {
        return Err(CallError {
            code: ErrorCode::Internal,
            message: "Write a message or add a picture.".into(),
        });
    }
    let invalid = |message| CallError {
        code: ErrorCode::NotAPicture,
        message,
    };
    if prompt.pictures.len() > MAX_PICTURES {
        return Err(invalid(format!(
            "A message can have at most {MAX_PICTURES} pictures."
        )));
    }
    let mut bytes = 0u64;
    for (i, picture) in prompt.pictures.iter().enumerate() {
        if prompt.pictures[..i].iter().any(|p| p.id == picture.id) {
            return Err(invalid(
                "The same picture appears twice in this message.".into(),
            ));
        }
        bytes = bytes.saturating_add(picture.bytes);
        if bytes > MAX_PICTURES_BYTES {
            let mb = MAX_PICTURES_BYTES / 1_000_000;
            return Err(invalid(format!(
                "The pictures in one message can total at most {mb} MB."
            )));
        }
    }
    Ok(())
}

fn chosen(accounts: &[Account]) -> Homes {
    accounts
        .iter()
        .filter(|a| a.used == Some(true))
        .map(|a| (a.engine.clone(), a.home.clone()))
        .collect()
}

impl Core {
    fn can_teleport(&self, client: Client, config: &Config) -> Sql<bool> {
        Ok(cfg!(unix)
            && !self.is_phone(client)
            && !db::off(&self.db)?.contains(&Feature::Machines)
            && db::account(&self.db, config.account)?.is_some_and(|a| a.engine == "codex"))
    }

    pub(super) fn call(
        &mut self,
        token: Token,
        call: Call,
        prepared: Option<(RequestId, interactive::Prepared)>,
    ) -> Sql<()> {
        if self.is_phone(token.0) && self.goes_inside(&call)? {
            self.reply(token, Err(error(ErrorCode::Denied)));
            return Ok(());
        }
        let from_agent = if let Call::Send {
            by: Some(by),
            thread,
            prompt,
            ..
        } = &call
        {
            if !prompt.pictures.is_empty() || !db::can_prompt(&self.db, *by, *thread)? {
                self.reply(token, Err(error(ErrorCode::Denied)));
                return Ok(());
            }
            true
        } else {
            false
        };
        if let Call::Start { request, was, .. }
        | Call::StartInteractive { request, was, .. }
        | Call::Send { request, was, .. } = &call
            && let Some(id) = db::known(&self.db, *request)?
        {
            let (place, reply) = match &call {
                Call::Start { project, .. } | Call::StartInteractive { project, .. } => {
                    self.assign_unsent(*project, id)?;
                    (Place::NewIn(*project), Reply::Thread(id))
                }
                _ => (Place::Thread(id), Reply::Done),
            };
            // The window may have stored it again since then.
            if !from_agent {
                self.draft(token.0, place, was, Draft::default())?;
            }
            self.reply(token, Ok(reply));
            return Ok(());
        }
        // A phone that slept can come with it hours later.
        if let Call::Start { request, .. }
        | Call::StartInteractive { request, .. }
        | Call::StartFor { request, .. }
        | Call::Send { request, .. } = &call
            && db::taken_back(&self.db, *request)?
        {
            let gone = CallError {
                code: ErrorCode::Gone,
                message: "This message was taken back.".into(),
            };
            self.reply(token, Err(gone));
            return Ok(());
        }
        if let Call::Start { request, .. } | Call::StartInteractive { request, .. } = &call
            && self.joins(token, *request)
        {
            return Ok(());
        }
        if let Call::Start { prompt, .. }
        | Call::StartInteractive { prompt, .. }
        | Call::StartFor { prompt, .. }
        | Call::Send { prompt, .. } = &call
            && let Err(error) = check_message(prompt)
        {
            self.reply(token, Err(error));
            return Ok(());
        }
        let invalid = match &call {
            Call::Start {
                config, worktree, ..
            } if config.teleport.is_some() => *worktree || !self.can_teleport(token.0, config)?,
            Call::StartInteractive { config, .. }
            | Call::Interact { config, .. }
            | Call::StartFor { config, .. } => config.teleport.is_some(),
            _ => false,
        };
        if invalid {
            self.reply(token, Err(error(ErrorCode::Denied)));
            return Ok(());
        }
        let interactive = matches!(call, Call::StartInteractive { .. });
        if let Some(id) = thread(&call) {
            if !self.exists(Place::Thread(id))? {
                self.reply(token, Err(error(ErrorCode::NotFound)));
                return Ok(());
            }
            let mut result = Some(Ok(Reply::Done));
            self.edit(id, |r, c| {
                let config = &r.row.config;
                let invalid = match &call {
                    Call::Configure { config: next, .. } => {
                        next.teleport != config.teleport
                            || (next.teleport.is_some() && !c.can_teleport(token.0, next)?)
                    }
                    Call::Interact { .. } => config.teleport.is_some(),
                    Call::Send { .. }
                    | Call::Resume { go_on: true, .. }
                    | Call::Answer { .. }
                    | Call::AnswerFor { .. } => {
                        config.teleport.is_some() && !c.can_teleport(token.0, config)?
                    }
                    _ => false,
                };
                if invalid {
                    result = Some(Err(error(ErrorCode::Denied)));
                    return Ok(());
                }
                let forwarded =
                    from_agent || c.is_phone(token.0) && matches!(call, Call::Send { .. });
                if let Some((instance, _)) = &prepared
                    && (!forwarded || r.live.interactive.is_none_or(|o| o.instance != *instance))
                {
                    result = Some(Err(error(ErrorCode::Gone)));
                    return Ok(());
                }
                if r.live.interactive.is_some()
                    && !forwarded
                    && matches!(
                        call,
                        Call::Interact { .. }
                            | Call::Send { .. }
                            | Call::Resume { go_on: true, .. }
                            | Call::Stop { .. }
                            | Call::Answer { .. }
                            | Call::AnswerFor { .. }
                            | Call::Configure { .. }
                            | Call::RemoveWorktree { .. }
                    )
                {
                    result = Some(Err(interactive::occupied()));
                    return Ok(());
                }
                if matches!(
                    call,
                    Call::Interact { .. } | Call::Send { .. } | Call::Resume { go_on: true, .. }
                ) && c.claimed(id)?
                {
                    result = Some(Err(interactive::busy(
                        "This Claude session is open in another terminal. Exit it there first.",
                    )));
                    return Ok(());
                }
                if let Call::Send {
                    account,
                    ref prompt,
                    ..
                } = call
                {
                    if account != r.row.config.account {
                        result = Some(Err(error(ErrorCode::OtherAccount)));
                        return Ok(());
                    }
                    if let Some(why) = r.has_no_account(c)? {
                        result = Some(Err(why));
                        return Ok(());
                    }
                    if let Some(owner) = r.live.interactive {
                        if let Some(why) = r.forwarding_blocked(c, owner) {
                            result = Some(Err(why));
                            return Ok(());
                        }
                        match prepared {
                            None => {
                                c.out.push(Out::ForwardedMessage(
                                    owner.instance,
                                    token,
                                    prompt.clone(),
                                    Box::new(call),
                                ));
                                result = None;
                                return Ok(());
                            }
                            Some((_, Err(why))) => {
                                result = Some(Err(why));
                                return Ok(());
                            }
                            Some((_, Ok(commit))) => c.out.push(Out::Room(commit)),
                        }
                    }
                }
                match call {
                    Call::Interact { config, .. } => {
                        result = Some(r.interact(c, &config)?);
                    }
                    Call::Send {
                        request,
                        was,
                        prompt,
                        ..
                    } => {
                        if !from_agent {
                            c.draft(token.0, Place::Thread(id), &was, Draft::default())?;
                        }
                        r.send(c, token.0, request, prompt)?;
                    }
                    Call::Resume { .. } if !c.interrupted.contains(&id) => {
                        result = Some(Err(error(ErrorCode::Gone)));
                    }
                    Call::Resume { go_on: true, .. } => match r.has_no_account(c)? {
                        Some(why) => result = Some(Err(why)),
                        None => r.go_on(c, token.0)?,
                    },
                    Call::Resume { go_on: false, .. } => {
                        r.row.unseen = false;
                        c.not_interrupted(id);
                    }
                    Call::Stop { force, .. } => r.stop(c, force)?,
                    Call::TakeBack { request, .. }
                        if r.live.interactive.is_some()
                            && !r.live.pending.iter().any(|p| {
                                p.request == request && p.state != PendingState::Waiting
                            }) =>
                    {
                        result = Some(Err(interactive::occupied()));
                    }
                    Call::TakeBack { request, .. } => result = r.take_back(c, token, request)?,
                    Call::Answer { ask, answer, .. } => result = Some(r.answer(c, ask, answer)),
                    Call::AnswerFor {
                        by, ask, answer, ..
                    } => {
                        result = Some(match c.may_answer(by, &r.row, &answer)? {
                            Ok(()) => r.answer(c, ask, answer),
                            Err(why) => Err(why),
                        })
                    }
                    Call::Configure { config, .. } => {
                        if r.turn.is_some() {
                            result = Some(Err(error(ErrorCode::Busy)));
                        } else if let Some(error) = c.unavailable(config.account)? {
                            result = Some(Err(error));
                        } else if config != r.row.config {
                            r.release(c, Outcome::Stopped, false)?;
                            if config.account != r.row.config.account
                                && matches!(r.rest, State::Limited { .. })
                            {
                                r.rest = State::Idle;
                            }
                            r.row.config = config;
                        }
                    }
                    Call::SetApproach { approach, .. } => r.row.approach = approach,
                    Call::Rename { title, .. } => {
                        r.row.title = title;
                        db::set_manual_title(&c.db, id)?;
                    }
                    Call::CloseThread { stop, .. } if r.live.interactive.is_some() => {
                        result = r.close_agent(c, token, stop)?;
                    }
                    Call::CloseThread { stop, .. } => match r.still_runs(c) {
                        Some(what) if !stop => {
                            result = Some(Err(CallError {
                                code: ErrorCode::Busy,
                                message: what.into(),
                            }))
                        }
                        _ => r.close(c)?,
                    },
                    Call::ReopenThread { .. } => r.row.closed = None,
                    Call::SnoozeThread { .. } => {
                        if r.row.closed.is_none() {
                            r.snooze(c)?;
                        }
                    }
                    Call::UnsnoozeThread { .. } => r.row.snoozed = None,
                    Call::Seen { turn, .. } if r.last.is_some_and(|(t, _)| t == turn) => {
                        r.row.unseen = false;
                        if c.is_phone(token.0) && r.turn.is_none() {
                            c.db.prepare_cached("DELETE FROM phone_alerts WHERE thread=?")?
                                .execute([id.0])?;
                        }
                    }
                    Call::RemoveWorktree { .. } => result = r.remove_worktree(c, token)?,
                    _ => {}
                }
                Ok(())
            })?;
            if let Some(result) = result {
                self.reply(token, result);
            }
            return Ok(());
        }
        let find = matches!(call, Call::Find { .. });
        let result = match call {
            Call::CheckOn { thread, machine } => {
                if !cfg!(unix)
                    || !machines::valid_name(&machine)
                    || matches!(machine.as_str(), "local" | "auto")
                    || self
                        .clients
                        .get(&token.0)
                        .is_some_and(|c| c.check.is_some())
                    || db::off(&self.db)?.contains(&Feature::Machines)
                    || !self.exists(Place::Thread(thread))?
                {
                    Err(error(ErrorCode::Denied))
                } else {
                    self.clients.entry(token.0).or_default().check =
                        Some((thread, machine.clone()));
                    self.check_changed(thread, machine);
                    Ok(Reply::Done)
                }
            }
            Call::MachineLoad
            | Call::TestDocker { .. }
            | Call::ExportThread { .. }
            | Call::ImportThread { .. } => {
                #[cfg(unix)]
                return self.machine(token, call);
                #[cfg(windows)]
                Err(error(ErrorCode::Denied))
            }
            Call::Watch => {
                let mut threads = db::threads(&self.db)?;
                for t in &mut threads {
                    if let Some(r) = self.active.get(&t.id) {
                        *t = r.row.clone();
                    }
                }
                let mut accounts = db::accounts(&self.db)?;
                let (search, off, translation, releases, interrupted) = if self.is_phone(token.0) {
                    accounts.iter_mut().for_each(for_phone);
                    (
                        None,
                        self.off_for_phones()?,
                        TranslationFlags::default(),
                        vec![],
                        BTreeSet::new(),
                    )
                } else {
                    (
                        db::search(&self.db)?,
                        db::off(&self.db)?,
                        db::translation(&self.db)?.flags(),
                        self.releases.clone(),
                        self.interrupted.clone(),
                    )
                };
                let links_inbox = if db::off(&self.db)?.contains(&Feature::Links) {
                    0
                } else {
                    db::links_inbox_count(&self.db)?
                };
                let shell = Shell {
                    search,
                    in_worktrees: db::in_worktrees(&self.db)?,
                    skills: if self.is_phone(token.0) {
                        vec![]
                    } else {
                        db::skills(&self.db)?
                    },
                    off,
                    translation,
                    releases,
                    accounts,
                    projects: db::projects(&self.db, None)?,
                    threads,
                    interrupted,
                    links_inbox,
                };
                self.clients.entry(token.0).or_default().watching = true;
                self.out.push(Out::Scan(chosen(&shell.accounts)));
                if !self.is_phone(token.0) {
                    if !self.checks.is_empty() {
                        self.send(vec![token.0], ServerMsg::RemoteChecks(self.checks.clone()));
                    }
                    for thread in self.programs.clone() {
                        let program = ServerMsg::Program { thread, runs: true };
                        self.send(vec![token.0], program);
                    }
                }
                Ok(Reply::Shell(shell))
            }
            Call::QuickReplies { project } => {
                let replies = if db::off(&self.db)?.contains(&Feature::QuickReplies) {
                    vec![]
                } else {
                    db::list_quick_replies(&self.db, project, self.now)?
                };
                Ok(Reply::QuickReplies(replies))
            }
            Call::QuickReply { norm, action } => {
                db::change_quick_reply(&self.db, &norm, action)?;
                if !db::off(&self.db)?.contains(&Feature::QuickReplies) {
                    self.push(None, ServerMsg::QuickRepliesChanged);
                }
                Ok(Reply::Done)
            }
            Call::Switch { feature, on, stop } => self.switch(feature, on, stop)?,
            Call::AgentHint => Ok(Reply::AgentHint(db::agent_hint(&self.db)?)),
            Call::SetAgentHint(hint) => {
                if hint.enabled && hint.text.trim().is_empty() {
                    Err(CallError {
                        code: ErrorCode::Internal,
                        message: "Write a hint or turn it off.".into(),
                    })
                } else {
                    self.db
                        .execute("UPDATE setup SET agent_hint=?", [db::json(&hint)?])?;
                    Ok(Reply::AgentHint(hint))
                }
            }
            Call::SetSkill(setup) => match setup.check() {
                Err(why) => Err(why),
                Ok(()) => {
                    let mut all = db::skills(&self.db)?;
                    all.iter_mut()
                        .filter(|known| known.skill == setup.skill)
                        .for_each(|known| known.clone_from(&setup));
                    self.db
                        .execute("UPDATE setup SET skills=?", [db::json(&all)?])?;
                    self.send(self.windows(), ServerMsg::Skills(all));
                    Ok(Reply::Done)
                }
            },
            Call::Choose { accounts, search } => {
                let choices: HashMap<_, _> = accounts.into_iter().collect();
                let mut accounts = db::accounts(&self.db)?;
                let known = accounts
                    .iter()
                    .filter(|a| choices.contains_key(&a.id))
                    .count();
                if known == choices.len() {
                    for a in &mut accounts {
                        if let Some(&used) = choices.get(&a.id)
                            && a.used != Some(used)
                        {
                            a.used = Some(used);
                            if !used {
                                a.model = None;
                                a.effort = None;
                            }
                            self.update(a.clone())?;
                        }
                    }
                    if db::search(&self.db)? != Some(search) {
                        self.db.execute("UPDATE setup SET search=?", [search])?;
                        self.send(self.windows(), ServerMsg::Search(search));
                    }
                    self.out.push(Out::Scan(chosen(&accounts)));
                    Ok(Reply::Done)
                } else {
                    Err(error(ErrorCode::NotFound))
                }
            }
            Call::SetDefault { account, choice } => self.set_default(account, choice)?,
            Call::LookForAccounts => {
                self.out.push(Out::Scan(self.homes()?));
                Ok(Reply::Done)
            }
            Call::SignIn { account } => match db::account(&self.db, account)? {
                // Also when it is gone: to be signed out can look like that.
                Some(account) if account.used == Some(true) && account.signs_in => {
                    self.out.push(Out::SignIn(token, account));
                    return Ok(());
                }
                _ => Err(error(ErrorCode::NotFound)),
            },
            Call::Open { thread } => match self.transcript(thread)? {
                Some(mut value) => {
                    if self.is_phone(token.0) {
                        value.subagents.clear();
                        value.albums.clear();
                    } else {
                        self.recover_pictures(thread, &value.albums)?;
                    }
                    self.clients.entry(token.0).or_default().open.insert(thread);
                    Ok(Reply::Opened(value))
                }
                None => Err(error(ErrorCode::NotFound)),
            },
            Call::Older { thread, before } => (self.older(thread, before)?)
                .map(Reply::Older)
                .ok_or_else(|| error(ErrorCode::NotFound)),
            Call::Close { thread } => {
                self.clients
                    .entry(token.0)
                    .or_default()
                    .open
                    .remove(&thread);
                Ok(Reply::Done)
            }
            Call::Body { item, part } => match db::body(&self.db, item, part)? {
                Some(text) => Ok(Reply::Body(text)),
                None => Err(self.no_body(item, part)?),
            },
            Call::Follow(of) => {
                self.follow(token.0, of)?;
                Ok(Reply::Done)
            }
            Call::Unfollow(of) => {
                self.unfollow(token.0, of);
                Ok(Reply::Done)
            }
            Call::Interact {
                place: Place::NewIn(project),
                config,
                worktree,
            } => {
                if let Some(why) = self.cannot_interact(config.account)? {
                    Err(why)
                } else if worktree && db::off(&self.db)?.contains(&Feature::Worktree) {
                    Err(error(ErrorCode::Denied))
                } else if let Some(row) = db::projects(&self.db, Some(project))?.pop() {
                    if self.removing(&row.path)? {
                        self.reply(token, Err(interactive::busy(worktree::GOES)));
                        return Ok(());
                    }
                    let place = (project, row.path);
                    let request = RequestId::new_v4();
                    if worktree {
                        return self.start_in_worktree(token, request, place, config, None);
                    }
                    let id = self.begin(token.0, request, place, config, None, (None, None))?;
                    Ok(Reply::Thread(id))
                } else {
                    Err(error(ErrorCode::NotFound))
                }
            }
            Call::Start {
                request,
                project,
                config,
                was,
                prompt,
                worktree,
                approach,
            }
            | Call::StartInteractive {
                request,
                project,
                config,
                was,
                prompt,
                worktree,
                approach,
            } => {
                let path = self
                    .db
                    .prepare_cached("SELECT path FROM projects WHERE id=?")?
                    .query_row([project.0], |r| r.get::<_, String>(0))
                    .optional()?;
                let why = if interactive {
                    self.cannot_interact(config.account)?
                } else {
                    self.unavailable(config.account)?
                };
                if let Some(error) = why {
                    Err(error)
                } else if interactive && worktree && db::off(&self.db)?.contains(&Feature::Worktree)
                {
                    Err(error(ErrorCode::Denied))
                } else if let Some(cwd) = path {
                    if interactive && self.removing(&cwd)? {
                        self.reply(token, Err(interactive::busy(worktree::GOES)));
                        return Ok(());
                    }
                    let (place, message) = (
                        (project, cwd),
                        Some(First {
                            was,
                            prompt,
                            interactive,
                            approach,
                        }),
                    );
                    if worktree {
                        return self.start_in_worktree(token, request, place, config, message);
                    }
                    let id = self.begin(token.0, request, place, config, message, (None, None))?;
                    Ok(Reply::Thread(id))
                } else {
                    Err(error(ErrorCode::NotFound))
                }
            }
            Call::StartFor {
                request,
                by,
                config,
                prompt,
            } => self.start_for(token, request, by, config, prompt)?,
            Call::Commands { account, place } => {
                let folder = match place {
                    Place::Thread(id) => self.folder(id)?,
                    Place::NewIn(project) => (db::projects(&self.db, Some(project))?.pop())
                        .map(|project| project.path)
                        .ok_or_else(|| error(ErrorCode::NotFound)),
                };
                match (db::account(&self.db, account)?, folder) {
                    (Some(account), Ok(folder)) if account.in_use() => {
                        let run = match place {
                            Place::Thread(id) => self.active.get(&id),
                            Place::NewIn(_) => None,
                        };
                        // Codex skills/list only reads metadata and opens no session.
                        if run.is_some_and(|r| {
                            r.live.interactive.is_some()
                                && (account.engine != "codex" || account.id != r.row.config.account)
                        }) {
                            Err(interactive::occupied())
                        } else if let Some(run) = run
                            && run.process == Process::Up
                            && let Some((owner, list)) = &run.commands
                            && *owner == account.id
                        {
                            Ok(Reply::Commands(list.clone()))
                        } else {
                            self.out.push(Out::Commands(token, account, folder));
                            return Ok(());
                        }
                    }
                    (_, Err(why)) => Err(why),
                    _ => Err(error(ErrorCode::NotFound)),
                }
            }
            Call::InRepository { project } => match db::projects(&self.db, Some(project))?.pop() {
                Some(Project { path: folder, .. }) => {
                    self.out.push(Out::Git(Job::Find { token, folder }));
                    return Ok(());
                }
                None => Err(error(ErrorCode::NotFound)),
            },
            Call::StartInWorktree { project, worktree } => {
                let known = match project {
                    Some(ProjectId(id)) => self.db.execute(
                        "UPDATE projects SET in_worktree=? WHERE id=?",
                        params![worktree, id],
                    )?,
                    None => self.db.execute(
                        "UPDATE setup SET in_worktrees=?",
                        [worktree.unwrap_or(true)],
                    )?,
                };
                match project {
                    Some(_) if known == 0 => Err(error(ErrorCode::NotFound)),
                    Some(project) => {
                        self.push_project(project)?;
                        Ok(Reply::Done)
                    }
                    None => {
                        let now = ServerMsg::InWorktrees(db::in_worktrees(&self.db)?);
                        self.send(self.windows(), now);
                        Ok(Reply::Done)
                    }
                }
            }
            Call::Changes { thread }
            | Call::Worktrees { thread }
            | Call::Diff { thread, .. }
            | Call::File { thread, .. }
            | Call::Find { thread, .. }
                if !self.exists(Place::Thread(thread))? =>
            {
                Err(error(ErrorCode::NotFound))
            }
            Call::Changes { thread } => return self.look(token, thread, None),
            Call::Worktrees { thread } => {
                let (folder, worktree) = db::worktree(&self.db, thread)?;
                // Its own can be removed.
                let folder = worktree.map_or(folder, |worktree| worktree.repository);
                self.out.push(Out::Git(Job::List { token, folder }));
                return Ok(());
            }
            Call::Diff { thread, path, from } => {
                return self.look(token, thread, Some((path, from)));
            }
            Call::File {
                thread,
                path,
                beside,
            }
            | Call::Find {
                thread,
                path,
                beside,
            } => {
                let folder = db::cwd(&self.db, thread)?.unwrap_or_default();
                let [touched, others] = db::touched(&self.db, thread, files::name(&path))?;
                let wanted = Wanted {
                    find,
                    path,
                    beside,
                    folder,
                    touched,
                    others,
                };
                self.out.push(Out::File(token, wanted));
                return Ok(());
            }
            Call::KeepUnsent { place, .. }
            | Call::SaveDraft { place, .. }
            | Call::Draft { place }
            | Call::Sent { place, .. }
                if !self.exists(place)? =>
            {
                Err(error(ErrorCode::NotFound))
            }
            Call::KeepUnsent { place, prompt } => {
                if !prompt.is_blank() {
                    let (project, thread) = match place {
                        Place::NewIn(project) => (project, None),
                        Place::Thread(thread) => {
                            let project = self
                                .db
                                .prepare_cached("SELECT project FROM threads WHERE id=?")?
                                .query_row([thread.0], |r| r.get(0).map(ProjectId))?;
                            (project, Some(thread))
                        }
                    };
                    let id = ItemId(self.id()?);
                    let removed = db::update_unsent(
                        &self.db,
                        project,
                        thread,
                        &prompt,
                        Some((id, self.now)),
                    )?;
                    if let Some(thread) = thread {
                        let added = Some(PromptEntry {
                            id,
                            at: self.now,
                            unsent: true,
                            prompt,
                        });
                        self.unsent(thread, added, removed);
                    }
                }
                Ok(Reply::Done)
            }
            Call::Prompts { thread, .. } | Call::DeleteUnsent { thread, .. }
                if !self.exists(Place::Thread(thread))? =>
            {
                Err(error(ErrorCode::NotFound))
            }
            Call::Prompts { thread, before } => {
                Ok(Reply::Prompts(db::prompts(&self.db, thread, before)?))
            }
            Call::DeleteUnsent { thread, id } => {
                if self.db.execute(
                    "DELETE FROM unsent WHERE thread=? AND id=?",
                    [thread.0, id.0],
                )? != 0
                {
                    self.unsent(thread, None, vec![id]);
                }
                Ok(Reply::Done)
            }
            Call::Sent { place, after } => Ok(Reply::Sent(db::sent(&self.db, place, after)?)),
            Call::SaveDraft { place, was, prompt } => {
                let other = self.draft(token.0, place, &was, prompt)?;
                Ok(other.map_or(Reply::Done, Reply::Draft))
            }
            Call::Draft { place } => Ok(Reply::Draft(db::draft(&self.db, place)?)),
            Call::KeepPicture {
                data,
                small,
                width,
                height,
            } => {
                self.out.push(Out::Keep {
                    token,
                    data,
                    small,
                    width,
                    height,
                });
                return Ok(());
            }
            Call::Picture { id, small } => {
                self.out.push(Out::Fetch {
                    token,
                    id,
                    small,
                    sent: self.is_phone(token.0),
                });
                return Ok(());
            }
            Call::KeepSmall { id, small } => {
                self.out.push(Out::KeepSmall(token, id, small));
                return Ok(());
            }
            Call::ListFolder { path } => {
                self.out.push(Out::List(token, path));
                return Ok(());
            }
            Call::Recent if db::search(&self.db)? != Some(true) => Ok(Reply::Recent(vec![])),
            Call::Recent => {
                self.out.push(Out::Recent(token, self.homes()?));
                return Ok(());
            }
            Call::Tabs | Call::KeepTab { .. }
                if db::off(&self.db)?.contains(&Feature::BrowserTabs) =>
            {
                Err(error(ErrorCode::Denied))
            }
            Call::Tabs => {
                let private = db::off(&self.db)?.contains(&Feature::HidePrivateTabs);
                self.out.push(Out::Browser(token, Wish::Tabs { private }));
                return Ok(());
            }
            Call::KeepTab { id } => {
                self.out.push(Out::Browser(token, Wish::Keep(id)));
                return Ok(());
            }
            Call::Listen
            | Call::Hear
            | Call::StopListening { .. }
            | Call::WriteDown { .. }
            | Call::Dictation
                if db::off(&self.db)?.contains(&Feature::Dictation) =>
            {
                Err(error(ErrorCode::Denied))
            }
            Call::Listen => {
                let dictation = db::dictation(&self.db)?;
                if let Some(client) = self.clients.get_mut(&token.0) {
                    client.listening.get_or_insert((token.1, token.1));
                }
                return self.dictate(token, dictation::Wish::Listen(dictation));
            }
            Call::Hear => {
                if let Some(client) = self.clients.get_mut(&token.0)
                    && let Some((_, wait)) = &mut client.listening
                {
                    *wait = token.1;
                }
                return self.dictate_heard(token, dictation::Wish::Hear);
            }
            Call::StopListening { keep } => {
                if let Some(client) = self.clients.get_mut(&token.0) {
                    client.listening = None;
                }
                return self.dictate(token, dictation::Wish::Stop { keep });
            }
            Call::WriteDown { samples } => {
                let dictation = db::dictation(&self.db)?;
                return self.dictate_heard(token, dictation::Wish::WriteDown(dictation, samples));
            }
            Call::Dictation => {
                let dictation = db::dictation(&self.db)?;
                return self.dictate(token, dictation::Wish::Found(dictation));
            }
            Call::DictateWith(Dictation { scribe, command }) => {
                let scribe = scribe.map(|scribe| db::json(&scribe)).transpose()?;
                let sql = "UPDATE setup SET scribe=?, command=?";
                self.db.execute(sql, params![scribe, command])?;
                Ok(Reply::Done)
            }
            Call::Translate { .. } | Call::Translation
                if db::off(&self.db)?.contains(&Feature::Translate) =>
            {
                Err(error(ErrorCode::Denied))
            }
            Call::Translate { text } => {
                let config = db::translation(&self.db)?;
                self.out
                    .push(Out::Translate(token, translation::Wish::Text(config, text)));
                return Ok(());
            }
            Call::Translation => {
                let config = db::translation(&self.db)?;
                self.out
                    .push(Out::Translate(token, translation::Wish::Inspect(config)));
                return Ok(());
            }
            Call::TranslateWith(config) => {
                let was = db::translation(&self.db)?.flags();
                db::save_translation(&self.db, &config)?;
                let now = config.flags();
                if now != was {
                    self.send(self.windows(), ServerMsg::TranslationFlags(now));
                }
                Ok(Reply::Done)
            }
            Call::Sessions => return self.sessions(token),
            Call::Continue {
                engine,
                session,
                folder,
                title,
            } => {
                return self.continue_session(token, (engine, session), folder, title);
            }
            Call::AddProject { path } => {
                self.out.push(Out::Add(token, path));
                return Ok(());
            }
            Call::RemoveProject { project } => {
                let busy: bool = self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM threads WHERE project=?)",
                    [project.0],
                    |r| r.get(0),
                )?;
                if busy || self.starting.values().any(|s| s.project == project) {
                    Err(error(ErrorCode::Busy))
                } else if self
                    .db
                    .execute("DELETE FROM projects WHERE id=?", [project.0])?
                    == 0
                {
                    Err(error(ErrorCode::NotFound))
                } else {
                    db::save_draft(&self.db, Place::NewIn(project), &Draft::default())?;
                    self.push(None, ServerMsg::ProjectGone(project));
                    Ok(Reply::Done)
                }
            }
            Call::Phone { call } => return self.phone_call(token, call),
            Call::Away { since } => return self.away(token, since),
            Call::Push { call } => return self.push_call(token, call),
            call @ (Call::Links
            | Call::SaveLink { .. }
            | Call::UpdateLink { .. }
            | Call::DeleteLink { .. }
            | Call::AttachLink { .. }
            | Call::LinkSyncSettings
            | Call::ConfigureLinkSync(_)
            | Call::SyncLinks
            | Call::TriageLink { .. }) => {
                if let Some(reply) = self.links_call(token, call)? {
                    self.reply(token, reply);
                }
                return Ok(());
            }
            _ => Err(error(ErrorCode::Internal)),
        };
        self.reply(token, result);
        Ok(())
    }

    fn dictate(&mut self, token: Token, wish: dictation::Wish) -> Sql<()> {
        self.out.push(Out::Dictate(token, wish));
        Ok(())
    }

    fn dictate_heard(&mut self, token: Token, wish: dictation::Wish) -> Sql<()> {
        if !db::off(&self.db)?.contains(&Feature::Translate) {
            let config = db::translation(&self.db)?;
            if config.on_dictation {
                self.out.push(Out::DictateAndTranslate(token, wish, config));
                return Ok(());
            }
        }
        self.dictate(token, wish)
    }

    /// `project` with the folder to work in, and what was in the draft with the message.
    pub(super) fn begin(
        &mut self,
        by: Client,
        request: RequestId,
        (project, cwd): (ProjectId, String),
        config: Config,
        message: Option<First>,
        (worktree, opened_by): (Option<&Worktree>, Option<ThreadId>),
    ) -> Sql<ThreadId> {
        let id = ThreadId(self.id()?);
        let approach = match message.as_ref().and_then(|m| m.approach) {
            Some(approach) => approach,
            None => {
                let usual = db::skills(&self.db)?.into_iter().map(|s| s.approach());
                usual
                    .into_iter()
                    .find(|a| !a.is_alone())
                    .unwrap_or_default()
            }
        };
        self.db
            .prepare_cached(
                "INSERT INTO threads
            (id,project,cwd,title,account,model,effort,ultracode,mode,outcome_state,since,returned,unseen,worktree,opened_by,teleport,approach)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,0,?,?,?,?)",
            )?
            .execute(params![
                id.0,
                project.0,
                cwd,
                interactive::title(&message),
                config.account.0,
                config.model,
                config.effort,
                config.ultracode,
                config.mode,
                db::json(&State::Idle)?,
                self.now,
                self.now,
                worktree.map(db::json).transpose()?,
                opened_by.map(|by| by.0),
                config.teleport.as_ref().map(db::json).transpose()?,
                db::kept_approach(&approach)?
            ])?;
        let Some(First {
            was,
            prompt,
            interactive,
            ..
        }) = message
        else {
            self.push_project(project)?;
            if let Some(row) = db::thread(&self.db, id)? {
                self.push(None, ServerMsg::Thread(row));
            }
            self.edit(id, |run, core| run.reserve(core))?;
            return Ok(id);
        };
        // What the person wrote for the next thread is not for one that an agent opens.
        if opened_by.is_none() {
            self.assign_unsent(project, id)?;
            self.draft(by, Place::NewIn(project), &was, Draft::default())?;
        }
        self.push_project(project)?;
        let for_brief = prompt.clone();
        self.edit(id, |r, c| {
            if interactive {
                r.claim_terminal();
            }
            r.send(c, by, request, prompt)
        })?;
        let turn = self
            .active
            .get(&id)
            .and_then(|r| r.turn.as_ref().map(|t| t.id));
        self.brief_start(id, turn, &for_brief)?;
        Ok(id)
    }

    fn assign_unsent(&self, project: ProjectId, thread: ThreadId) -> Sql<()> {
        self.db.execute(
            "UPDATE unsent SET thread=? WHERE project=? AND thread IS NULL",
            [thread.0, project.0],
        )?;
        Ok(())
    }

    pub(super) fn unsent(
        &mut self,
        thread: ThreadId,
        added: Option<PromptEntry>,
        removed: Vec<ItemId>,
    ) {
        if added.is_some() || !removed.is_empty() {
            self.send(
                self.windows_on(thread),
                ServerMsg::Unsent(Unsent {
                    thread,
                    added,
                    removed,
                }),
            );
        }
    }

    pub(super) fn exists(&self, place: Place) -> Sql<bool> {
        let (sql, id) = match place {
            Place::Thread(t) if self.active.contains_key(&t) => return Ok(true),
            Place::Thread(t) => (
                "SELECT EXISTS(SELECT 1 FROM threads WHERE id=? AND NOT arriving)",
                t.0,
            ),
            Place::NewIn(p) => ("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)", p.0),
        };
        self.db.prepare_cached(sql)?.query_row([id], |r| r.get(0))
    }

    pub(super) fn snapshot(&self, id: ThreadId) -> Sql<Transcript> {
        let live = match self.active.get(&id) {
            Some(r) => r.live.clone(),
            None => db::live(&self.db, id)?,
        };
        Ok(Transcript {
            live,
            page: self.page(id, i64::MAX)?,
            subagents: db::subagents(&self.db, id)?,
            albums: db::albums(&self.db, id)?,
        })
    }

    pub(super) fn page(&self, id: ThreadId, before: i64) -> Sql<Page> {
        let empty = BTreeMap::new();
        let streaming = self.active.get(&id).map_or(&empty, |r| &r.streaming);
        db::page(&self.db, id, before, self.page_size, streaming, |i| {
            !self
                .active
                .get(&id)
                .is_some_and(|r| r.hidden.contains_key(&i))
        })
    }

    pub(super) fn project(
        &mut self,
        token: Token,
        result: Result<(String, String), CallError>,
    ) -> Sql<()> {
        match result {
            Ok(found) => {
                let id = self.add_project(found)?;
                self.reply(token, Ok(Reply::Project(id)));
            }
            Err(e) => self.reply(token, Err(e)),
        }
        Ok(())
    }

    pub(super) fn add_project(&mut self, (path, name): (String, String)) -> Sql<ProjectId> {
        let new = self.db.execute(
            "INSERT INTO projects(path,name) VALUES(?,?) ON CONFLICT(path) DO NOTHING",
            params![path, name],
        )?;
        let id = self
            .db
            .query_row("SELECT id FROM projects WHERE path=?", [path], |r| {
                r.get(0).map(ProjectId)
            })?;
        if new != 0 {
            self.push_project(id)?;
        }
        Ok(id)
    }

    /// Replaces the draft that the client knew. One with another prompt stays and is returned.
    fn draft(
        &mut self,
        by: Client,
        place: Place,
        was: &Prompt,
        prompt: Draft,
    ) -> Sql<Option<Draft>> {
        let now = db::draft(&self.db, place)?;
        if now.prompt != *was {
            return Ok(Some(now));
        }
        if now != prompt {
            db::save_draft(&self.db, place, &prompt)?;
            let all = matches!(place, Place::Thread(_));
            let others = (self.clients.iter())
                .filter(|(id, s)| **id != by && s.watching && (all || s.phone.is_none()));
            let others = others.map(|(id, _)| *id).collect();
            self.send(others, ServerMsg::Draft { place, prompt });
        }
        Ok(None)
    }

    pub(super) fn push_project(&mut self, id: ProjectId) -> Sql<()> {
        if let Some(p) = db::projects(&self.db, Some(id))?.pop() {
            self.push(None, ServerMsg::Project(p));
        }
        Ok(())
    }

    pub(super) fn unavailable(&self, id: AccountId) -> Sql<Option<CallError>> {
        Ok(match db::account(&self.db, id)? {
            Some(a) if a.in_use() => None,
            Some(a) if a.present => Some(CallError {
                code: ErrorCode::NotFound,
                message: "This account is not in use. Choose it under Accounts first.".into(),
            }),
            _ => Some(error(ErrorCode::NotFound)),
        })
    }

    fn set_default(
        &mut self,
        account: AccountId,
        choice: DefaultChoice,
    ) -> Sql<Result<Reply, CallError>> {
        if let Some(error) = self.unavailable(account)? {
            return Ok(Err(error));
        }
        let Some(mut a) = db::account(&self.db, account)? else {
            return Ok(Err(error(ErrorCode::NotFound)));
        };
        match choice.apply(&mut a) {
            Err(error) => return Ok(Err(error)),
            Ok(false) => return Ok(Ok(Reply::Done)),
            Ok(true) => self.update(a.clone())?,
        }
        let mut retire = Vec::new();
        for r in self.active.values_mut() {
            let config = &r.row.config;
            if config.account != account || r.process != Process::Up {
                continue;
            }
            let affected = match &choice {
                DefaultChoice::Model(_) => config.model.is_none(),
                DefaultChoice::Effort { model, .. } => {
                    config.effort.is_none()
                        && a.default_effort_model_id(config.model.as_deref())
                            == Some(model.as_str())
                }
            };
            if affected {
                if r.idle() {
                    retire.push(r.row.id);
                } else {
                    r.retire_when_idle = true;
                }
            }
        }
        for id in retire {
            self.edit(id, |r, c| r.release(c, Outcome::Stopped, false))?;
        }
        Ok(Ok(Reply::Done))
    }

    pub fn homes(&self) -> Sql<Homes> {
        Ok(chosen(&db::accounts(&self.db)?))
    }

    pub(super) fn accounts(&mut self, found: Vec<Account>) -> Sql<()> {
        let known = db::accounts(&self.db)?;
        let mut next = known.last().map_or(0, |a| a.id.0);
        let by_home: HashMap<_, _> = known.iter().map(|a| ((&a.engine, &a.home), a)).collect();
        let mut present = HashSet::new();
        for mut a in found {
            if !present.insert((a.engine.clone(), a.home.clone())) {
                continue;
            }
            if let Some(&old) = by_home.get(&(&a.engine, &a.home)) {
                a.id = old.id;
                a.used = old.used;
                a.defaults = old.defaults.clone();
                if !a.in_use() {
                    a.model = None;
                    a.effort = None;
                    a.models.clear();
                }
                a.limited_until = old.limited_until;
                a.quota = old.quota;
                // Until the agent says something else.
                if a.modes.is_empty()
                    && let Some(refused) = old.mode.as_ref().filter(|mode| !mode.full)
                {
                    a.mode = Some(refused.clone());
                }
                let stale_placeholder = a.model.as_deref().is_some_and(|default| {
                    !old.models.iter().any(|m| m.id == default)
                        && a.models.iter().any(|m| m.id == default)
                        && old
                            .models
                            .iter()
                            .all(|m| !a.models.iter().any(|s| s.id == m.id))
                });
                if !old.models.is_empty() && !stale_placeholder {
                    let scanned = std::mem::replace(&mut a.models, old.models.clone());
                    for model in &mut a.models {
                        let Some(found) = scanned
                            .iter()
                            .find(|m| m.id == model.id && !m.efforts_later)
                        else {
                            continue;
                        };
                        let missing = model.efforts_later
                            || (model.efforts.is_empty()
                                && !found.efforts.is_empty()
                                && found.name == model.name);
                        if missing {
                            model.efforts.clone_from(&found.efforts);
                            model.efforts_later = false;
                            if model.effort.is_none() {
                                model.effort.clone_from(&found.effort);
                            }
                        }
                    }
                }
                if *old == a {
                    continue;
                }
            } else {
                next = next.checked_add(1).ok_or(rusqlite::Error::InvalidQuery)?;
                a.id = AccountId(next);
                a.used = None;
            }
            self.update(a)?;
        }
        for mut a in known {
            if a.present && !present.contains(&(a.engine.clone(), a.home.clone())) {
                a.present = false;
                self.update(a)?;
            }
        }
        Ok(())
    }

    pub(super) fn update(&mut self, mut a: Account) -> Sql<()> {
        db::store_account(&self.db, &a)?;
        let watching = self.clients.iter().filter(|(_, c)| c.watching);
        let (phones, windows): (Vec<_>, Vec<_>) = watching
            .map(|(id, _)| *id)
            .partition(|id| self.is_phone(*id));
        self.send(windows, ServerMsg::Account(a.clone()));
        for_phone(&mut a);
        self.send(phones, ServerMsg::Account(a));
        Ok(())
    }
}

/// It chooses no model, and an agent can have hundreds.
fn for_phone(account: &mut Account) {
    account.models.clear();
    account.defaults = Defaults::default();
    account.quota = None;
}

pub(super) fn title(prompt: &Prompt) -> String {
    let text = prompt.words();
    let mut lines = text.lines().map(str::trim);
    let Some(line) = lines.find(|s| !s.is_empty()) else {
        return match prompt.pictures.len() {
            0 => String::new(),
            1 => "Picture".into(),
            n => format!("{n} pictures"),
        };
    };
    if line.chars().nth(80).is_none() {
        return line.into();
    }
    let prefix: String = line.chars().take(79).collect();
    let cut = if line.chars().nth(79).is_some_and(char::is_whitespace) {
        prefix.as_str()
    } else {
        prefix
            .rsplit_once(char::is_whitespace)
            .map_or(prefix.as_str(), |(before, _)| before)
    };
    format!("{}…", cut.trim_end())
}
