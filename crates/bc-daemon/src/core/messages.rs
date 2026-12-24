use super::*;

impl Run {
    pub(super) fn waiting(&self) -> impl Iterator<Item = &Pending> {
        self.live
            .pending
            .iter()
            .filter(|p| p.state == PendingState::Waiting)
    }

    pub(super) fn send(&mut self, c: &mut Core, request: RequestId, text: String) -> Sql<()> {
        let id = self.row.id;
        let state = PendingState::Waiting;
        c.db.prepare_cached("INSERT INTO pending(thread,request,text,state) VALUES(?,?,?,?)")?
            .execute(params![id.0, request.as_bytes(), text, db::json(&state)?])?;
        self.row.returned = c.now;
        self.live.pending.push(Pending {
            request,
            text: text.clone(),
            state,
        });
        self.changed();
        self.open(c, false)?;
        match self.process {
            Process::Up => self.command(c, Command::Message { request, text }),
            Process::None => self.start(c)?,
            Process::Leaving => {}
        }
        Ok(())
    }

    pub(super) fn start(&mut self, c: &mut Core) -> Sql<()> {
        let config = self.row.config.clone();
        let Some(account) = db::account(&c.db, config.account)? else {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        };
        let (cwd, resume) =
            c.db.prepare_cached(
                "SELECT cwd,CASE WHEN engine=? THEN session END FROM threads WHERE id=?",
            )?
            .query_row(params![account.engine, self.row.id.0], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        self.process = Process::Up;
        c.out.push(Out::Start(
            self.row.id,
            Start {
                engine: account.engine,
                home: account.home,
                cwd,
                resume,
                config,
            },
        ));
        for p in self.waiting() {
            self.command(
                c,
                Command::Message {
                    request: p.request,
                    text: p.text.clone(),
                },
            );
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
        if p.state == PendingState::Waiting && self.process == Process::Up {
            let calls = self.back.entry(request).or_default();
            calls.push(token);
            if calls.len() == 1 {
                self.command(c, Command::TakeBack(request));
            }
            return Ok(None);
        }
        self.remove(c, request)?;
        self.end_unbegun(c)?;
        Ok(Some(Ok(Reply::Done)))
    }

    fn remove(&mut self, c: &Core, request: RequestId) -> Sql<()> {
        c.db.prepare_cached("DELETE FROM pending WHERE request=?")?
            .execute([request.as_bytes()])?;
        self.live.pending.retain(|p| p.request != request);
        self.changed();
        Ok(())
    }

    pub(super) fn resolve(&mut self, c: &mut Core, request: RequestId, read: bool) -> Sql<()> {
        let Some(p) = self
            .live
            .pending
            .iter_mut()
            .find(|p| p.request == request && p.state == PendingState::Waiting)
        else {
            return Ok(());
        };
        let mut back = self.back.remove(&request).unwrap_or_default();
        back.retain(|token| c.clients.contains_key(&token.0));
        if read {
            let text = std::mem::take(&mut p.text);
            self.remove(c, request)?;
            self.insert(c, Content::User(text), Some(request))?;
        } else if !back.is_empty() {
            self.remove(c, request)?;
        } else {
            p.state = PendingState::NotSent;
            c.db.prepare_cached("UPDATE pending SET state=? WHERE request=?")?
                .execute(params![db::json(&p.state)?, request.as_bytes()])?;
            self.changed();
        }
        for (n, token) in back.into_iter().enumerate() {
            self.resolved.push((
                token,
                // The text goes to one window only.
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
