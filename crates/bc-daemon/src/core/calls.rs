use super::*;

pub(super) fn thread(call: &Call) -> Option<ThreadId> {
    match call {
        Call::Send { thread, .. }
        | Call::Stop { thread, .. }
        | Call::TakeBack { thread, .. }
        | Call::Answer { thread, .. }
        | Call::Configure { thread, .. }
        | Call::Rename { thread, .. }
        | Call::Seen { thread, .. } => Some(*thread),
        _ => None,
    }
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
            self.draft(token.0, place, was, String::new())?;
            self.reply(token, Ok(reply));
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
                        text,
                        ..
                    } => {
                        if account != r.row.config.account {
                            result = Some(Err(error(ErrorCode::OtherAccount)));
                        } else {
                            c.draft(token.0, Place::Thread(id), &was, String::new())?;
                            r.send(c, request, text)?;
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
                let shell = Shell {
                    accounts: db::accounts(&self.db)?,
                    projects: db::projects(&self.db, None)?,
                    threads,
                };
                self.clients.entry(token.0).or_default().watching = true;
                self.out.push(Out::Scan);
                Ok(Reply::Shell(shell))
            }
            Call::Open { thread } | Call::Older { thread, .. }
                if !self.exists(Place::Thread(thread))? =>
            {
                Err(error(ErrorCode::NotFound))
            }
            Call::Open { thread } => {
                let value = self.snapshot(thread)?;
                self.clients.entry(token.0).or_default().open.insert(thread);
                Ok(Reply::Opened(value))
            }
            Call::Older { thread, before } => Ok(Reply::Older(self.page(thread, before)?)),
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
                text,
            } => {
                let path = self
                    .db
                    .prepare_cached("SELECT path FROM projects WHERE id=?")?
                    .query_row([project.0], |r| r.get::<_, String>(0))
                    .optional()?;
                if let Some(cwd) = path
                    && db::account(&self.db, config.account)?.is_some_and(|a| a.present)
                {
                    let id = ThreadId(self.id()?);
                    self.db.prepare_cached("INSERT INTO threads
                        (id,project,cwd,title,account,model,effort,outcome_state,since,returned,unseen)
                        VALUES(?,?,?,?,?,?,?,?,?,?,0)")?
                        .execute(params![
                            id.0, project.0, cwd, title(&text), config.account.0, config.model,
                            config.effort, db::json(&State::Idle)?, self.now, self.now
                        ])?;
                    self.draft(token.0, Place::NewIn(project), &was, String::new())?;
                    self.push_project(project)?;
                    self.edit(id, |r, c| r.send(c, request, text))?;
                    Ok(Reply::Thread(id))
                } else {
                    Err(error(ErrorCode::NotFound))
                }
            }
            Call::SaveDraft { place, .. } | Call::Draft { place } if !self.exists(place)? => {
                Err(error(ErrorCode::NotFound))
            }
            Call::SaveDraft { place, was, text } => {
                let other = self.draft(token.0, place, &was, text)?;
                Ok(other.map_or(Reply::Done, Reply::Draft))
            }
            Call::Draft { place } => Ok(Reply::Draft(db::draft(&self.db, place)?)),
            Call::ListFolder { path } => {
                self.out.push(Out::List(token, path));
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
                if busy {
                    Err(error(ErrorCode::Busy))
                } else if self
                    .db
                    .execute("DELETE FROM projects WHERE id=?", [project.0])?
                    == 0
                {
                    Err(error(ErrorCode::NotFound))
                } else {
                    db::save_draft(&self.db, Place::NewIn(project), "")?;
                    self.push(None, ServerMsg::ProjectGone(project));
                    Ok(Reply::Done)
                }
            }
            _ => Err(error(ErrorCode::Internal)),
        };
        self.reply(token, result);
        Ok(())
    }

    fn exists(&self, place: Place) -> Sql<bool> {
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
            None => Live {
                pending: db::pending(&self.db, id)?,
                ..Live::default()
            },
        };
        Ok(Transcript {
            live,
            page: self.page(id, i64::MAX)?,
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

    /// Replaces the draft that the client knew. Any other one stays and is returned.
    fn draft(&mut self, by: Client, place: Place, was: &str, text: String) -> Sql<Option<String>> {
        let now = db::draft(&self.db, place)?;
        if now != was {
            return Ok(Some(now));
        }
        if now != text {
            db::save_draft(&self.db, place, &text)?;
            let others = (self.clients.iter()).filter(|(id, s)| **id != by && s.watching);
            let others = others.map(|(id, _)| *id).collect();
            self.send(others, ServerMsg::Draft { place, text });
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

    pub(super) fn update(&mut self, a: Account) -> Sql<()> {
        db::store_account(&self.db, &a)?;
        self.push(None, ServerMsg::Account(a));
        Ok(())
    }
}

fn title(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or_default();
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
