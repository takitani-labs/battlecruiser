use super::*;
use crate::machines::{Export, Job as MachineJob, Prepared, refused};
use bc_proto::machines::{Agent, Message, Transfer};

impl Core {
    pub(super) fn machine(&mut self, token: Token, call: Call) -> Sql<()> {
        let off = db::off(&self.db)?;
        let result = if self.is_phone(token.0) || off.contains(&Feature::Machines) {
            Err(refused(
                "Machines is turned off or unavailable to this client.",
            ))
        } else {
            match call {
                Call::MachineLoad => Ok(MachineJob::Load),
                Call::TestDocker { machine } => Ok(MachineJob::TestDocker(machine)),
                Call::ExportThread { thread } => self.pack(thread)?,
                Call::ImportThread {
                    project,
                    account,
                    transfer,
                } => {
                    if !self.may_import(account, &transfer)? {
                        Err(refused(
                            "Enable Machines, Worktrees and a compatible account on the destination.",
                        ))
                    } else if let Some(project) = db::projects(&self.db, Some(project))?.pop() {
                        Ok(MachineJob::Import(
                            project.id,
                            project.path,
                            account,
                            transfer,
                        ))
                    } else {
                        Err(error(ErrorCode::NotFound))
                    }
                }
                _ => Err(error(ErrorCode::Denied)),
            }
        };
        match result {
            Ok(job) => self.out.push(Out::Machine(token, Box::new(job))),
            Err(e) => self.reply(token, Err(e)),
        }
        Ok(())
    }

    fn may_import(&self, account: AccountId, data: &Transfer) -> Sql<bool> {
        let off = db::off(&self.db)?;
        Ok(!off.contains(&Feature::Machines)
            && !off.contains(&Feature::Worktree)
            && db::account(&self.db, account)?.is_some_and(|a| data.agent.accepts(&a, self.now)))
    }

    fn idle_source(&self, id: ThreadId) -> Sql<Option<(Thread, i64)>> {
        let Some(row) = db::thread(&self.db, id)? else {
            return Ok(None);
        };
        if row.state != State::Idle
            || !row.is_open()
            || row.opened_by.is_some()
            || row.elsewhere.is_some()
            || row.worktree.as_ref().is_some_and(|w| w.removed)
            || self.shells.contains(&id)
            || self.programs.contains(&id)
            || self
                .active
                .get(&id)
                .is_some_and(|run| !run.idle() || run.removing.is_some())
            || !db::draft(&self.db, Place::Thread(id))?.prompt.is_empty()
            || self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE opened_by=? AND closed IS NULL)",
                [id.0],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(None);
        }
        let last = self.db.query_row(
            "SELECT coalesce(max(id),0) FROM turns WHERE thread=?",
            [id.0],
            |r| r.get(0),
        )?;
        Ok(Some((row, last)))
    }

    fn source_agent(&self, id: ThreadId, config: &Config) -> Sql<Option<Agent>> {
        let Some(account) = db::account(&self.db, config.account)?.filter(Account::in_use) else {
            return Ok(None);
        };
        let reported = self.active.get(&id).and_then(|r| r.live.mode.as_ref());
        let matches = match config.mode.as_deref() {
            Some(id) => account
                .modes
                .iter()
                .any(|choice| choice.id == id && reported.is_none_or(|m| m.name == choice.name)),
            None => reported.is_none_or(|m| account.mode.as_ref() == Some(m)),
        };
        Ok(matches.then(|| Agent::of(&account, config)))
    }

    fn pack(&self, id: ThreadId) -> Sql<Result<MachineJob, CallError>> {
        let Some((row, last)) = self.idle_source(id)? else {
            return Ok(Err(CallError {
                code: ErrorCode::Busy,
                message: "Choose an idle, independent thread without drafts, other checkouts or running programs.".into(),
            }));
        };
        if row.config.teleport.is_some() {
            return Ok(Err(refused(
                "The checkout of a Teleport thread is on another machine.",
            )));
        }
        let Some(agent) = self.source_agent(id, &row.config)? else {
            return Ok(Err(refused(
                "The account is unavailable or the agent's reported permissions cannot be reproduced.",
            )));
        };
        let mut messages = Vec::new();
        let mut bytes = 0;
        let mut statement = self.db.prepare_cached(
            r#"SELECT at,content FROM items WHERE thread=? AND parent IS NULL
            AND (content LIKE '{"user":%' OR content LIKE '{"text":%' OR content LIKE '{"notice":{"said":%')
            ORDER BY id"#,
        )?;
        let mut rows = statement.query([id.0])?;
        while let Some(item) = rows.next()? {
            bytes += item.get_ref(1)?.as_str()?.len();
            if bytes > 4 * 1024 * 1024 || messages.len() >= 10_000 {
                return Ok(Err(refused(
                    "Conversation exceeds 4 MiB or 10,000 messages.",
                )));
            }
            let (user, text) = match db::read(item, 1)? {
                Content::User(prompt) => {
                    if !prompt.pictures.is_empty()
                        || tab_marks(&prompt.text).next().is_some()
                        || link_marks(&prompt.text).next().is_some()
                    {
                        return Ok(Err(refused(
                            "Pictures, tabs and link attachments belong to this machine.",
                        )));
                    }
                    (true, prompt.text)
                }
                Content::Text(text) => (false, text),
                Content::Notice(Notice::Said { text, .. }) if text == bc_engine::told::CLEARED => {
                    return Ok(Err(refused(
                        "A thread with cleared context cannot be continued elsewhere.",
                    )));
                }
                _ => continue,
            };
            messages.push(Message {
                user,
                text,
                at: item.get(0)?,
            });
        }
        if messages.is_empty() {
            return Ok(Err(refused("There are no messages to continue.")));
        }
        let data = Transfer {
            agent,
            title: row.title,
            messages,
            base: String::new(),
            changes: BTreeMap::new(),
        };
        let (cwd, _) = db::worktree(&self.db, id)?;
        Ok(Ok(MachineJob::Export(Box::new(Export {
            id,
            last,
            cwd,
            config: row.config,
            data,
        }))))
    }

    pub(super) fn exported(&mut self, token: Token, job: Export) -> Sql<()> {
        let safe = !db::off(&self.db)?.contains(&Feature::Machines)
            && self
                .idle_source(job.id)?
                .is_some_and(|(row, current)| current == job.last && row.config == job.config)
            && db::worktree(&self.db, job.id)?.0 == job.cwd
            && self.source_agent(job.id, &job.config)?.as_ref() == Some(&job.data.agent);
        self.reply(
            token,
            if safe {
                Ok(Reply::Transfer(Box::new(job.data)))
            } else {
                Err(refused("The thread changed during export."))
            },
        );
        Ok(())
    }

    pub(super) fn adopt(&mut self, token: Token, prepared: Box<Prepared>) -> Sql<()> {
        let data = &prepared.data;
        if !self.may_import(prepared.account, data)?
            || !self.exists(Place::NewIn(prepared.project))?
        {
            self.reply(
                token,
                Err(refused("The destination changed during the transfer.")),
            );
            return Ok(());
        }
        let id = ThreadId(self.id()?);
        self.db.execute(
            "INSERT INTO threads (id,project,cwd,title,account,mode,outcome_state,since,returned,unseen,worktree)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8,0,?9)",
            params![
                id.0, prepared.project.0, prepared.tree.path, data.title, prepared.account.0,
                data.agent.mode, db::json(&State::Idle)?, self.now, db::json(&prepared.tree)?
            ],
        )?;
        // Accountless turns are history. The first prompt takes the normal context path with no vendor resume ID.
        let mut turn = None;
        for m in &data.messages {
            if m.user || turn.is_none() {
                let t = TurnId(self.id()?);
                self.db.execute("INSERT INTO turns (id,thread,by_agent,at,ended,outcome) VALUES(?1,?2,0,?3,?3,?4)",
                    params![t.0,id.0,m.at,db::json(&Outcome::Completed)?])?;
                turn = Some(t);
            }
            let content = if m.user {
                Content::User(m.text.clone().into())
            } else {
                Content::Text(m.text.clone())
            };
            let item = Item {
                id: ItemId(self.id()?),
                turn,
                at: m.at,
                ended: Some(m.at),
                status: Status::Done,
                content,
                parts: vec![],
            };
            db::save_item(&self.db, id, None, None, &item)?;
        }
        self.push_project(prepared.project)?;
        let row = db::thread(&self.db, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        self.out.push(Out::Adopt(prepared));
        self.push(None, ServerMsg::Thread(row));
        self.reply(token, Ok(Reply::Thread(id)));
        Ok(())
    }
}
