use super::*;

pub(super) fn thread(call: &Call) -> Option<ThreadId> {
    match call {
        Call::Send { thread, .. }
        | Call::Stop { thread, .. }
        | Call::TakeBack { thread, .. }
        | Call::Answer { thread, .. }
        | Call::Configure { thread, .. }
        | Call::Rename { thread, .. }
        | Call::Seen { thread, .. }
        | Call::RemoveWorktree { thread } => Some(*thread),
        _ => None,
    }
}

fn check_message(prompt: &Prompt) -> Result<(), CallError> {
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

impl Core {
    pub(super) fn call(&mut self, token: Token, call: Call) -> Sql<()> {
        if let Call::Start { request, was, .. } | Call::Send { request, was, .. } = &call
            && let Some(id) = db::known(&self.db, *request)?
        {
            let (place, reply) = match &call {
                Call::Start { project, .. } => (Place::NewIn(*project), Reply::Thread(id)),
                _ => (Place::Thread(id), Reply::Done),
            };
            // The window may have stored it again since then.
            self.draft(token.0, place, was, Draft::default())?;
            self.reply(token, Ok(reply));
            return Ok(());
        }
        // A phone that slept can come with it hours later.
        if let Call::Start { request, .. } | Call::Send { request, .. } = &call
            && db::taken_back(&self.db, *request)?
        {
            let gone = CallError {
                code: ErrorCode::Gone,
                message: "This message was taken back.".into(),
            };
            self.reply(token, Err(gone));
            return Ok(());
        }
        if let Call::Start { request, .. } = &call
            && self.joins(token, *request)
        {
            return Ok(());
        }
        if let Call::Start { prompt, .. } | Call::Send { prompt, .. } = &call
            && let Err(error) = check_message(prompt)
        {
            self.reply(token, Err(error));
            return Ok(());
        }
        if self.is_phone(token.0) && self.goes_inside(&call)? {
            self.reply(token, Err(error(ErrorCode::Denied)));
            return Ok(());
        }
        if let Some(id) = thread(&call) {
            if !self.exists(Place::Thread(id))? {
                self.reply(token, Err(error(ErrorCode::NotFound)));
                return Ok(());
            }
            let mut result = Some(Ok(Reply::Done));
            self.edit(id, |r, c| {
                match call {
                    Call::Send {
                        request,
                        account,
                        was,
                        prompt,
                        ..
                    } => {
                        if account != r.row.config.account {
                            result = Some(Err(error(ErrorCode::OtherAccount)));
                        } else {
                            c.draft(token.0, Place::Thread(id), &was, Draft::default())?;
                            r.send(c, token.0, request, prompt)?;
                        }
                    }
                    Call::Stop { force, .. } => r.stop(c, force)?,
                    Call::TakeBack { request, .. } => result = r.take_back(c, token, request)?,
                    Call::Answer { ask, answer, .. } => result = Some(r.answer(c, ask, answer)),
                    Call::Configure { config, .. } => {
                        if r.turn.is_some() {
                            result = Some(Err(error(ErrorCode::Busy)));
                        } else if config != r.row.config {
                            if db::account(&c.db, config.account)?.is_some_and(|a| a.present) {
                                r.release(c, Outcome::Stopped, false)?;
                                if config.account != r.row.config.account
                                    && matches!(r.rest, State::Limited { .. })
                                {
                                    r.rest = State::Idle;
                                }
                                r.row.config = config;
                            } else {
                                result = Some(Err(error(ErrorCode::NotFound)));
                            }
                        }
                    }
                    Call::Rename { title, .. } => r.row.title = title,
                    Call::Seen { turn, .. } if r.last.is_some_and(|(t, _)| t == turn) => {
                        r.row.unseen = false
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
        let result = match call {
            Call::Watch => {
                let mut threads = db::threads(&self.db)?;
                for t in &mut threads {
                    if let Some(r) = self.active.get(&t.id) {
                        *t = r.row.clone();
                    }
                }
                let mut accounts = db::accounts(&self.db)?;
                if self.is_phone(token.0) {
                    accounts.iter_mut().for_each(for_phone);
                }
                let shell = Shell {
                    accounts,
                    projects: db::projects(&self.db, None)?,
                    threads,
                };
                self.clients.entry(token.0).or_default().watching = true;
                self.out.push(Out::Scan);
                if !self.is_phone(token.0) {
                    for thread in self.programs.clone() {
                        let program = ServerMsg::Program { thread, runs: true };
                        self.send(vec![token.0], program);
                    }
                }
                Ok(Reply::Shell(shell))
            }
            Call::Open { thread } => match self.transcript(thread)? {
                Some(mut value) => {
                    if self.is_phone(token.0) {
                        value.subagents.clear();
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
            Call::Body { item, part } => db::body(&self.db, item, part)?
                .map(Reply::Body)
                .ok_or_else(|| error(ErrorCode::NotFound)),
            Call::Start {
                request,
                project,
                config,
                was,
                prompt,
                worktree,
            } => {
                let path = self
                    .db
                    .prepare_cached("SELECT path FROM projects WHERE id=?")?
                    .query_row([project.0], |r| r.get::<_, String>(0))
                    .optional()?;
                if let Some(cwd) = path
                    && db::account(&self.db, config.account)?.is_some_and(|a| a.present)
                {
                    let (place, message) = ((project, cwd), (was, prompt));
                    if worktree {
                        return self.start_in_worktree(token, request, place, config, message);
                    }
                    let id = self.begin(token.0, request, place, config, message, None)?;
                    Ok(Reply::Thread(id))
                } else {
                    Err(error(ErrorCode::NotFound))
                }
            }
            Call::InRepository { project } => match db::projects(&self.db, Some(project))?.pop() {
                Some(Project { path: folder, .. }) => {
                    self.out.push(Out::Git(Job::Find { token, folder }));
                    return Ok(());
                }
                None => Err(error(ErrorCode::NotFound)),
            },
            Call::Changes { thread } | Call::Diff { thread, .. }
                if !self.exists(Place::Thread(thread))? =>
            {
                Err(error(ErrorCode::NotFound))
            }
            Call::Changes { thread } => return self.look(token, thread, None),
            Call::Diff { thread, path, from } => {
                return self.look(token, thread, Some((path, from)));
            }
            Call::SaveDraft { place, .. } | Call::Draft { place } if !self.exists(place)? => {
                Err(error(ErrorCode::NotFound))
            }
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
                self.out.push(Out::Fetch(token, id, small));
                return Ok(());
            }
            Call::ListFolder { path } => {
                self.out.push(Out::List(token, path));
                return Ok(());
            }
            Call::Recent => {
                self.out.push(Out::Recent(token));
                return Ok(());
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
            _ => Err(error(ErrorCode::Internal)),
        };
        self.reply(token, result);
        Ok(())
    }

    /// `project` with the folder to work in, and what was in the draft with the message.
    pub(super) fn begin(
        &mut self,
        by: Client,
        request: RequestId,
        (project, cwd): (ProjectId, String),
        config: Config,
        (was, prompt): (Prompt, Prompt),
        worktree: Option<&Worktree>,
    ) -> Sql<ThreadId> {
        let id = ThreadId(self.id()?);
        self.db
            .prepare_cached(
                "INSERT INTO threads
            (id,project,cwd,title,account,model,effort,outcome_state,since,returned,unseen,worktree)
            VALUES(?,?,?,?,?,?,?,?,?,?,0,?)",
            )?
            .execute(params![
                id.0,
                project.0,
                cwd,
                title(&prompt),
                config.account.0,
                config.model,
                config.effort,
                db::json(&State::Idle)?,
                self.now,
                self.now,
                worktree.map(db::json).transpose()?
            ])?;
        self.draft(by, Place::NewIn(project), &was, Draft::default())?;
        self.push_project(project)?;
        self.edit(id, |r, c| r.send(c, by, request, prompt))?;
        Ok(id)
    }

    pub(super) fn exists(&self, place: Place) -> Sql<bool> {
        let (sql, id) = match place {
            Place::Thread(t) if self.active.contains_key(&t) => return Ok(true),
            Place::Thread(t) => ("SELECT EXISTS(SELECT 1 FROM threads WHERE id=?)", t.0),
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
            Ok((path, name)) => {
                let new = self.db.execute(
                    "INSERT INTO projects(path,name) VALUES(?,?) ON CONFLICT(path) DO NOTHING",
                    params![path, name],
                )?;
                let id = ProjectId(self.db.query_row(
                    "SELECT id FROM projects WHERE path=?",
                    [path],
                    |r| r.get(0),
                )?);
                if new != 0 {
                    self.push_project(id)?;
                }
                self.reply(token, Ok(Reply::Project(id)));
            }
            Err(e) => self.reply(token, Err(e)),
        }
        Ok(())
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

    pub(super) fn accounts(&mut self, found: Vec<Account>) -> Sql<()> {
        let mut known = db::accounts(&self.db)?;
        let mut next = known.last().map_or(0, |a| a.id.0);
        let mut present = HashSet::new();
        for mut a in found {
            if let Some(old) = known
                .iter()
                .find(|old| old.engine == a.engine && old.home == a.home)
            {
                a.id = old.id;
                a.limited_until = old.limited_until;
                a.models = old.models.clone();
                present.insert(a.id);
                if *old == a {
                    continue;
                }
            } else {
                next = next.checked_add(1).ok_or(rusqlite::Error::InvalidQuery)?;
                a.id = AccountId(next);
                known.push(a.clone());
                present.insert(a.id);
            }
            self.update(a)?;
        }
        for mut a in known {
            if a.present && !present.contains(&a.id) {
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
}

pub(super) fn title(prompt: &Prompt) -> String {
    let mut lines = prompt.text.lines().map(str::trim);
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
