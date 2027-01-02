use super::*;
use bc_engine::rows;

pub(super) fn change(thread: ThreadId) -> Change {
    Change {
        thread,
        turns: vec![],
        items: vec![],
        removed: vec![],
        live: None,
    }
}

impl Run {
    pub(super) fn clear_suggestion(&mut self, c: &mut Core) {
        c.pending_suggestions.remove(&self.row.id);
        self.row.suggestion = None;
    }

    pub(super) fn load(db: &Connection, id: ThreadId) -> Sql<Option<Self>> {
        let Some(row) = db::thread(db, id)? else {
            return Ok(None);
        };
        let last = db
            .prepare_cached(
                "SELECT id,account FROM turns WHERE thread=? AND ended IS NOT NULL
             ORDER BY id DESC LIMIT 1",
            )?
            .query_row([id.0], |r| {
                Ok((TurnId(r.get(0)?), r.get::<_, Option<_>>(1)?.map(AccountId)))
            })
            .optional()?;
        let turn = db
            .prepare_cached(
                "SELECT id,account,at,by_agent FROM turns WHERE thread=? AND ended IS NULL",
            )?
            .query_row([id.0], |r| {
                Ok(Turn {
                    id: TurnId(r.get(0)?),
                    account: r.get::<_, Option<_>>(1)?.map(AccountId),
                    at: r.get(2)?,
                    by_agent: r.get(3)?,
                    end: None,
                })
            })
            .optional()?;
        Ok(Some(Self {
            rest: row.state,
            touched: 0,
            row,
            last,
            turn,
            begun: false,
            process: Process::None,
            switched: None,
            terminal_followups: false,
            closing: None,
            commands: None,
            history: None,
            send_after_reload: false,
            retire_when_idle: false,
            live: db::live(db, id)?,
            background: vec![],
            asks: HashMap::new(),
            back: HashMap::new(),
            resolved: vec![],
            removing: None,
            edited: None,
            keys: HashMap::new(),
            streaming: BTreeMap::new(),
            hidden: HashMap::new(),
            change: change(id),
            inside: BTreeMap::new(),
        }))
    }

    pub(super) fn busy(&self) -> bool {
        self.live.interactive.is_some() || self.working()
    }

    pub(super) fn working(&self) -> bool {
        self.turn.is_some()
            || !self.live.asks.is_empty()
            || self
                .live
                .interactive
                .is_some_and(|owner| owner.prompt.is_some())
            || !self.background.is_empty()
    }

    pub(super) fn idle(&self) -> bool {
        !self.busy() && self.waiting().next().is_none()
    }

    pub(super) fn state(&self) -> State {
        if let Some(prompt) = self.live.interactive.and_then(|owner| owner.prompt) {
            return match prompt {
                terminal::PromptKind::Permission => State::Approval,
                terminal::PromptKind::Question | terminal::PromptKind::Auth => State::Question,
            };
        }
        if self
            .live
            .asks
            .iter()
            .any(|a| matches!(a.ask, Ask::Approval { .. }))
        {
            State::Approval
        } else if !self.live.asks.is_empty() {
            State::Question
        } else if self.turn.is_some() {
            State::Working
        } else if self.rest == State::Idle && !self.background.is_empty() {
            State::Background
        } else {
            self.rest
        }
    }

    /// After a turn an agent names what it started itself, but not always what that started. The list of subagents counts
    /// all of them.
    pub(super) fn in_background(&self, c: &Core) -> Sql<Vec<String>> {
        let mut all = self.background.clone();
        if all.is_empty() || self.turn.is_some() {
            return Ok(all);
        }
        let mut named: Vec<_> = (all.iter())
            .map(|name| rows::agent_title(&rows::agent_label(name)).to_owned())
            .collect();
        let mut agents = db::working_subagents(&c.db, self.row.id)?;
        // One that the agent started itself is always named, and another one can have the same title.
        agents.sort_by_key(|agent| agent.parent.is_some());
        for agent in agents {
            if let Some(at) = named.iter().position(|name| *name == agent.title) {
                named.swap_remove(at);
            } else if agent.parent.is_some() {
                all.push(agent.title);
            }
        }
        Ok(all)
    }

    pub(super) fn changed(&mut self) {
        self.change.live.get_or_insert_default();
    }

    pub(super) fn publish(&mut self, c: &mut Core, before: Thread, rest: State) -> Sql<()> {
        let id = self.row.id;
        let background = self.in_background(c)?;
        if background != self.live.background {
            self.live.background = background;
            self.changed();
        }
        if self.retire_when_idle && self.process == Process::Up && self.idle() {
            self.release(c, Outcome::Stopped, false)?;
        }
        self.row.state = self.state();
        if self.row.state != before.state {
            self.row.since = c.now;
            if self.row.needs_you() && !before.needs_you() {
                self.row.returned = c.now;
                self.row.snoozed = None;
            }
        }
        if before != self.row || rest != self.rest {
            db::save_thread(&c.db, &self.row, self.rest)?;
            if before.config != self.row.config {
                let newest: i64 = c
                    .db
                    .prepare_cached("SELECT max(id) FROM threads WHERE project=? AND NOT arriving")?
                    .query_row([self.row.project.0], |r| r.get(0))?;
                if newest == id.0 {
                    c.push_project(self.row.project)?;
                }
            }
            if before != self.row {
                c.push(None, ServerMsg::Thread(self.row.clone()));
            }
        }
        let ended = self.change.turns.iter().any(|t| t.end.is_some());
        let items_changed = !self.change.items.is_empty() || !self.change.removed.is_empty();
        let delta = &mut self.change;
        if delta.live.is_some() {
            delta.live = Some(self.live.clone());
        }
        if delta.live.is_some()
            || !delta.turns.is_empty()
            || !delta.items.is_empty()
            || !delta.removed.is_empty()
        {
            c.push(
                Some(id),
                ServerMsg::Change(std::mem::replace(delta, change(id))),
            );
        }
        for (id, change) in std::mem::take(&mut self.inside) {
            c.push(Some(id), ServerMsg::Change(change));
        }
        for (token, result) in self.resolved.drain(..) {
            c.reply(token, result);
        }
        if self.busy() || self.row.closed.is_some() {
            c.not_interrupted(id);
        }
        c.on_publish(self, &before, ended)?;
        if let Some(parent) = self.row.opened_by
            && (before != self.row || items_changed || ended)
        {
            let active = self.working() || self.waiting().next().is_some();
            c.sync_delegated(parent, &self.row, active, &self.streaming, ended)?;
        }
        Ok(())
    }

    pub(super) fn tell(&self, c: &mut Core, what: Control) {
        c.out.push(Out::Control(self.row.id, what));
    }

    pub(super) fn command(&self, c: &mut Core, cmd: Command) {
        self.tell(c, Control::Command(cmd));
    }

    pub(super) fn open(&mut self, c: &mut Core, by_agent: bool) -> Sql<()> {
        if self.turn.is_some() {
            return Ok(());
        }
        let account = self.row.config.account;
        if let Some((_, Some(from))) = self.last
            && from != account
        {
            self.insert(
                c,
                Content::Notice(Notice::Switched { from, to: account }),
                None,
            )?;
        }
        self.open_as(c, Some(account), by_agent)
    }

    pub(super) fn open_as(
        &mut self,
        c: &mut Core,
        account: Option<AccountId>,
        by_agent: bool,
    ) -> Sql<()> {
        let turn = Turn {
            id: TurnId(c.id()?),
            account,
            by_agent,
            at: c.now,
            end: None,
        };
        c.db.prepare_cached("INSERT INTO turns(id,thread,account,at,by_agent) VALUES(?,?,?,?,?)")?
            .execute(params![
                turn.id.0,
                self.row.id.0,
                account.map(|a| a.0),
                c.now,
                by_agent
            ])?;
        self.change.turns.push(turn.clone());
        self.clear_suggestion(c);
        self.turn = Some(turn);
        self.live.activity = Activity::Starting;
        self.changed();
        Ok(())
    }

    pub(super) fn end(&mut self, c: &mut Core, mut outcome: Outcome) -> Sql<()> {
        let Some(mut turn) = self.turn.take() else {
            return Ok(());
        };
        if outcome == Outcome::Failed(Failure::NoSession) {
            let forgotten =
                c.db.prepare_cached("DELETE FROM sessions WHERE thread=? AND account=?")?
                    .execute(params![self.row.id.0, turn.account.map(|a| a.0)])?;
            if forgotten > 0 {
                self.live.sessions = db::sessions(&c.db, self.row.id)?;
                outcome = Outcome::Failed(Failure::SessionLost);
            }
        }
        if outcome == Outcome::Completed {
            // By now the copy of a session is whole.
            c.db.prepare_cached(
                "UPDATE sessions SET copy_of=NULL WHERE thread=? AND account=? AND session<>copy_of",
            )?
            .execute(params![self.row.id.0, turn.account.map(|a| a.0)])?;
        }
        let limit = match (&outcome, turn.account) {
            // A turn from before the limit says nothing about it.
            (Outcome::Completed, Some(account))
                if c.limited.get(&account).is_none_or(|id| *id < turn.id.0) =>
            {
                Some((account, None))
            }
            (Outcome::Failed(Failure::Limit { until, .. }), Some(account)) => {
                c.limited.insert(account, c.next);
                until.map(|until| (account, Some(until)))
            }
            _ => None,
        };
        if let Some((id, until)) = limit
            && let Some(mut account) = db::account(&c.db, id)?
            && account.limited_until != until
        {
            account.limited_until = until;
            c.update(account)?;
        }
        // Only a native agent passes on what its vendor says.
        if let Some(id) = turn.account
            && self.live.interactive.is_none()
            && let Some(mut account) = db::account(&c.db, id)?
            && account.quota.is_none()
        {
            account.quota = Some(Quota::default());
            c.update(account)?;
        }
        c.db.prepare_cached("UPDATE turns SET ended=?,outcome=? WHERE id=?")?
            .execute(params![c.now, db::json(&outcome)?, turn.id.0])?;
        self.rest = match outcome {
            Outcome::Failed(Failure::Limit { until, .. }) => State::Limited { until },
            Outcome::Failed(_) => State::Failed,
            _ => State::Idle,
        };
        self.last = Some((turn.id, turn.account));
        self.row.returned = c.now;
        self.row.unseen = outcome != Outcome::Stopped;
        if turn.account.is_some() && self.live.interactive.is_none() {
            c.brief_turn(self.row.id, turn.id, &outcome)?;
        }
        turn.end = Some(End { at: c.now, outcome });
        self.change.turns.push(turn);
        self.begun = false;
        self.live.activity = Activity::Resting;
        self.changed();
        self.look_at_place(c)?;
        self.look_at_head(c)
    }

    pub(super) fn end_unbegun(&mut self, c: &mut Core) -> Sql<()> {
        if !self.begun && self.waiting().next().is_none() {
            self.end(c, Outcome::Stopped)?;
        }
        Ok(())
    }

    pub(super) fn stop(&mut self, c: &mut Core, force: bool) -> Sql<()> {
        if force || (self.turn.is_some() && self.process != Process::Up) {
            self.release(c, Outcome::Stopped, force)?;
        } else if self.turn.is_some() {
            if self.history.is_some() {
                for id in self
                    .waiting()
                    .skip(1)
                    .map(|p| p.request)
                    .collect::<Vec<_>>()
                {
                    self.resolve(c, id, false)?;
                }
            }
            self.command(c, Command::Interrupt);
            // From here on the agent hears no answer.
            self.asks.clear();
            self.live.asks.clear();
            if !matches!(self.live.activity, Activity::Stopping { .. }) {
                self.live.activity = Activity::Stopping { since: c.now };
            }
            self.changed();
            self.end_unbegun(c)?;
        }
        Ok(())
    }

    pub(super) fn release(&mut self, c: &mut Core, outcome: Outcome, force: bool) -> Sql<()> {
        self.retire_when_idle = false;
        if self.process == Process::Up || (self.process == Process::Leaving && force) {
            let cmd = if force {
                Control::Force
            } else {
                Control::Retire {
                    interrupt: self.turn.is_some(),
                }
            };
            c.out.push(Out::Control(self.row.id, cmd));
            self.process = Process::Leaving;
        }
        self.stop_items(c)?;
        self.history = None;
        self.keys.clear();
        self.hidden.clear();
        self.asks.clear();
        if self.live.mode.take().is_some()
            || !self.live.asks.is_empty()
            || !self.background.is_empty()
        {
            self.live.asks.clear();
            self.background.clear();
            self.changed();
        }
        for request in self.waiting().map(|p| p.request).collect::<Vec<_>>() {
            self.resolve(c, request, false)?;
        }
        self.end(c, outcome)
    }

    /// What ends when the thread is closed.
    pub(super) fn still_runs(&self, c: &Core) -> Option<&'static str> {
        let works = self.turn.is_some() || !self.live.asks.is_empty();
        let agent = match (works, self.background.is_empty()) {
            (true, _) => Some("Its agent still works."),
            (_, false) => Some("Something that its agent started still runs."),
            _ => None,
        };
        let shell = "A program still runs in its terminal, perhaps in the background.";
        agent.or_else(|| c.shells.contains(&self.row.id).then_some(shell))
    }

    pub(super) fn snooze(&mut self, c: &mut Core) -> Sql<()> {
        self.row.unseen = false;
        self.row.snoozed.get_or_insert(c.now);
        c.db.prepare_cached("DELETE FROM phone_alerts WHERE thread=?")?
            .execute([self.row.id.0])?;
        Ok(())
    }

    pub(super) fn close(&mut self, c: &mut Core) -> Sql<()> {
        self.release(c, Outcome::Stopped, false)?;
        c.out.push(Out::EndShell(self.row.id));
        self.row.unseen = false;
        self.clear_suggestion(c);
        self.row.snoozed = None;
        self.row.closed.get_or_insert(c.now);
        c.db.prepare_cached("DELETE FROM phone_alerts WHERE thread=?")?
            .execute([self.row.id.0])?;
        Ok(())
    }

    pub(super) fn exit(&mut self, c: &mut Core, why: Failure) -> Sql<()> {
        if self.process == Process::Leaving {
            self.left(c)?;
        } else {
            self.process = Process::None;
            let stopped = matches!(self.live.activity, Activity::Stopping { .. });
            self.release(
                c,
                if stopped {
                    Outcome::Stopped
                } else {
                    Outcome::Failed(why)
                },
                false,
            )?;
        }
        Ok(())
    }

    pub(super) fn answer(
        &mut self,
        c: &mut Core,
        id: AskId,
        answer: Answer,
    ) -> Result<Reply, CallError> {
        let ask = self
            .live
            .asks
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| error(ErrorCode::Gone))?;
        match (&ask.ask, &answer) {
            (_, Answer::Deny) | (Ask::Approval { .. }, Answer::Allow) => {}
            (Ask::Questions(questions), Answer::Choices(choices))
                if questions.len() == choices.len() => {}
            _ => return Err(error(ErrorCode::Internal)),
        }
        let key = self
            .asks
            .iter()
            .find_map(|(k, v)| (*v == id).then(|| k.clone()))
            .ok_or_else(|| error(ErrorCode::Gone))?;
        self.withdraw(&key);
        self.command(c, Command::Answer { ask: key, answer });
        Ok(Reply::Done)
    }

    fn withdraw(&mut self, key: &str) {
        if let Some(id) = self.asks.remove(key) {
            self.live.asks.retain(|a| a.id != id);
            self.changed();
        }
    }

    fn activity(&mut self, activity: Activity) {
        if self.turn.is_some()
            && !matches!(self.live.activity, Activity::Stopping { .. })
            && self.live.activity != activity
        {
            self.live.activity = activity;
            self.changed();
        }
    }

    pub(super) fn event(&mut self, c: &mut Core, event: Event) -> Sql<()> {
        if self.live.activity == Activity::Starting {
            self.activity(Activity::Working);
        }
        match event {
            Event::Commands(list) => {
                self.commands = Some((self.row.config.account, list));
            }
            Event::Models(mut models) => {
                if let Some(mut account) = db::account(&c.db, self.row.config.account)? {
                    for known in account.models.iter().filter(|m| !m.efforts_later) {
                        let mut later = models.iter_mut().filter(|m| m.efforts_later);
                        if let Some(model) = later.find(|m| m.id == known.id) {
                            model.efforts.clone_from(&known.efforts);
                            model.efforts_later = false;
                            model.effort.clone_from(&known.effort);
                        }
                    }
                    if account.models != models {
                        account.models = models;
                        c.update(account)?;
                    }
                }
            }
            Event::Model(mut model) => {
                if let Some(mut account) = db::account(&c.db, self.row.config.account)?
                    && let Some(known) = account.models.iter_mut().find(|m| m.id == model.id)
                {
                    // An old conversation runs on what it was set to, and does not say what it would be.
                    model.effort = model.effort.or(known.effort.clone());
                    if *known != model {
                        *known = model;
                        c.update(account)?;
                    }
                }
            }
            Event::Quota(said) => {
                if let Some(mut account) = db::account(&c.db, self.row.config.account)? {
                    let known = account.quota.unwrap_or_default();
                    let quota = Some(Quota {
                        short: said.short.or(known.short),
                        long: said.long.or(known.long),
                    });
                    if account.quota != quota {
                        account.quota = quota;
                        c.update(account)?;
                    }
                }
            }
            Event::Mode(mode) => {
                if let Some(mut account) = db::account(&c.db, self.row.config.account)? {
                    if !account.modes.is_empty() || self.row.config.mode.is_some() {
                        let reported = (self.row.config.mode.is_some()
                            || account.mode.as_ref() != Some(&mode))
                        .then_some(mode);
                        if self.live.mode != reported {
                            self.live.mode = reported;
                            self.changed();
                        }
                    } else if account.mode.as_ref() != Some(&mode) {
                        account.mode = Some(mode);
                        c.update(account)?;
                    }
                }
            }
            Event::Session(session) => {
                let taken: bool =
                    c.db.prepare_cached(
                        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN accounts a ON a.engine=s.engine
                         WHERE a.id=? AND s.session=? AND s.thread!=?)",
                    )?
                    .query_row(
                        params![self.row.config.account.0, session, self.row.id.0],
                        |r| r.get(0),
                    )?;
                if taken {
                    // Each of the two threads would go on with what was said in the other.
                    if self.live.interactive.is_some() {
                        return self.detach_terminal(c);
                    }
                    let message =
                        "It opened the conversation of another thread. Send your message again.";
                    let message = message.into();
                    let why = Outcome::Failed(Failure::Agent { message });
                    return self.release(c, why, false);
                }
                c.db.prepare_cached(
                    "INSERT INTO sessions(thread,engine,session,account) SELECT t.id,a.engine,?1,a.id
                  FROM threads t JOIN accounts a ON a.id=t.account WHERE t.id=?2
                  ON CONFLICT(thread,engine) DO UPDATE SET session=excluded.session,account=excluded.account",
                )?
                .execute(params![session, self.row.id.0])?;
                self.live.sessions = db::sessions(&c.db, self.row.id)?;
                self.changed();
            }
            Event::TurnStarted { by_agent } => {
                self.open(c, by_agent)?;
                self.begun = true;
                // Also after a stop, which was for what had not begun yet.
                self.live.activity = Activity::Working;
                self.changed();
                if let Some(t) = &mut self.turn
                    && by_agent
                    && !t.by_agent
                    && self.streaming.values().all(|i| i.turn != Some(t.id))
                    && !c
                        .db
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM items WHERE thread=? AND parent IS NULL AND id>?)",
                        )?
                        .query_row(params![self.row.id.0, t.id.0], |r| r.get::<_, bool>(0))?
                {
                    t.by_agent = true;
                    c.db.prepare_cached("UPDATE turns SET by_agent=1 WHERE id=?")?
                        .execute([t.id.0])?;
                    self.change.turns.push(t.clone());
                }
            }
            Event::TurnEnded(outcome) if self.turn.is_some() => {
                let begun = self.begun;
                // The process still has the conversation that cannot go on, or stale credentials.
                let gone = matches!(
                    outcome,
                    Outcome::Failed(Failure::NoSession | Failure::SignedOut { .. })
                );
                self.end(c, outcome)?;
                if !begun || gone {
                    self.release(c, Outcome::Stopped, false)?;
                } else if self.process != Process::Interactive && self.waiting().next().is_some() {
                    // A terminal starts its next turn only when the CLI records it.
                    self.open(c, false)?;
                }
            }
            Event::TurnEnded(_) => {}
            Event::Read(request) => self.delivered(c, request, true)?,
            Event::Unread(request) => {
                self.delivered(c, request, false)?;
                self.end_unbegun(c)?;
            }
            // The agent asked before it heard of the stop.
            Event::Asked { .. } if matches!(self.live.activity, Activity::Stopping { .. }) => {}
            Event::Asked { ask, what } => {
                if let std::collections::hash_map::Entry::Vacant(slot) = self.asks.entry(ask) {
                    let id = AskId(c.id()?);
                    slot.insert(id);
                    self.live.asks.push(OpenAsk { id, ask: what });
                    self.changed();
                }
            }
            Event::AskWithdrawn(key) => self.withdraw(&key),
            Event::LeftRunning { key, sort } => self.left_running(c, key, &sort)?,
            Event::Background(work) => {
                self.background = work;
            }
            Event::Working => self.activity(Activity::Working),
            Event::Compacting => self.activity(Activity::Compacting),
            Event::Retrying {
                attempt,
                of,
                after,
                why,
            } => {
                let delay = Millis::try_from(after.as_millis()).unwrap_or(Millis::MAX);
                self.activity(Activity::Retrying {
                    attempt,
                    of,
                    at: c.now.saturating_add(delay),
                    why,
                });
            }
            Event::Item {
                key,
                parent,
                status,
                content,
                parts,
            } => self.item(c, key, parent, status, content, parts)?,
            Event::Append { key, text } => self.append(c, key, text),
            Event::Removed(key) => self.removed(c, key)?,
            Event::Progress { key, calls, line } => self.progress(c, key, calls, line)?,
            Event::Outside { key, call, home } => self.outside(c, key, call, &home)?,
        }
        Ok(())
    }
}
