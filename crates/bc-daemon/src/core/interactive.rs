//! A terminal owns an agent session even between turns and with no windows open.

use super::*;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Claim {
    pub session: String,
    pub homes: Vec<PathBuf>,
}

/// A prepared paste is discarded unless the core commits the sender's request.
pub type Prepared = Result<oneshot::Sender<()>, CallError>;

pub enum News {
    Switched(Option<Claim>),
    Ready,
    Prompt(Option<terminal::PromptKind>),
    Submitted(Client, Prompt),
    FirstFailed(String),
    FirstUnconfirmed,
    CheckQueue(oneshot::Sender<u32>),
    Reconnect(String, oneshot::Sender<()>),
    RecoveredStart,
    CanReturn(Option<AccountId>, oneshot::Sender<Result<(), CallError>>),
    Restart(Token, Box<Config>),
    Suggest,
    ConfirmClose,
    Returned,
    Detached,
    Records(Vec<Event>),
    Ended(Option<String>),
    Left,
}

const PLACEHOLDER: &str = "Terminal";

pub(super) fn title(message: &Option<calls::First>) -> String {
    message.as_ref().map_or_else(
        || PLACEHOLDER.into(),
        |message| calls::title(&message.prompt),
    )
}

pub(crate) fn busy(message: &str) -> CallError {
    CallError {
        code: ErrorCode::Busy,
        message: message.into(),
    }
}

/// The end of the daemon ends the terminals too, and what a CLI writes then looks as if the person had stopped it.
fn cut(c: &Core, outcome: Outcome) -> Outcome {
    match outcome {
        Outcome::Stopped if c.goes_down() => Outcome::Failed(Failure::DaemonStopped),
        outcome => outcome,
    }
}

pub(super) fn occupied() -> CallError {
    busy("This agent is running in a terminal. Select Native in the desktop window to resume here.")
}

impl Claim {
    fn thread(&self, db: &Connection, account: AccountId) -> Sql<Option<ThreadId>> {
        let found = db
            .prepare_cached(
                "SELECT s.thread,a.home,s.account FROM sessions s
                 JOIN accounts a ON a.id=s.account
                 WHERE s.engine=(SELECT engine FROM accounts WHERE id=?) AND s.session=?",
            )?
            .query_row(params![account.0, self.session], |row| {
                Ok((
                    ThreadId(row.get(0)?),
                    row.get::<_, String>(1)?,
                    AccountId(row.get(2)?),
                ))
            })
            .optional()?;
        Ok(found.and_then(|(id, home, owner)| {
            (if self.homes.is_empty() {
                owner == account
            } else {
                self.homes.contains(&bc_engine::system::native(&home))
            })
            .then_some(id)
        }))
    }
}

impl Core {
    pub(super) fn claimed(&self, thread: ThreadId) -> Sql<bool> {
        for run in self.active.values() {
            if let Some(claim) = &run.switched
                && claim.thread(&self.db, run.row.config.account)? == Some(thread)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn cannot_interact(&self, account: AccountId) -> Sql<Option<CallError>> {
        if self.stopping || db::off(&self.db)?.contains(&Feature::Terminal) {
            return Ok(Some(error(ErrorCode::Denied)));
        }
        self.unavailable(account)
    }

    pub(super) fn interactive(&mut self, id: ThreadId, instance: RequestId, news: News) -> Sql<()> {
        let owner = self.active.get(&id).and_then(|r| r.live.interactive);
        if owner.is_none_or(|owner| owner.instance != instance) {
            if let News::Restart(token, _) = news {
                self.reply(token, Err(error(ErrorCode::Gone)));
            }
            return Ok(());
        }
        self.edit(id, |r, c| {
            match news {
                News::Switched(claim) => {
                    // Native must resume from disk when the other terminal gives the session back.
                    if let Some(claim) = &claim
                        && let Some(id) = claim.thread(&c.db, r.row.config.account)?
                        && c.active.get(&id).is_some_and(|r| r.process == Process::Up)
                    {
                        c.edit(id, |r, _| {
                            r.retire_when_idle = true;
                            Ok(())
                        })?;
                    }
                    r.switched = claim;
                }
                News::FirstFailed(text) => {
                    let request = r.waiting().next().map(|p| p.request);
                    if let Some(request) = request {
                        r.resolve(c, request, false)?;
                        r.end_unbegun(c)?;
                        r.insert(c, Content::Notice(Notice::Said {warning: true, text}), None)?;
                    }
                }
                News::FirstUnconfirmed => {
                    if !r.begun && r.turn.is_some()
                        && owner.is_some_and(|o| o.ready && !o.detached && !o.recorded)
                        && !r.live.sessions.contains(&r.row.config.account)
                        && r.mark_unsure(c)?
                    {
                        r.end_unbegun(c)?;
                    }
                }
                News::CheckQueue(reply) => {
                    // A restored CLI may have a saved session but no new records yet.
                    let saved = r.turn.is_none() && r.live.sessions.contains(&r.row.config.account);
                    let count = if owner.is_some_and(|o| !o.detached && (o.recorded || saved)) {
                        r.check_queue(c)?
                    } else {
                        0
                    };
                    let _ = reply.send(count);
                }
                News::Prompt(prompt) => {
                    if let Some(owner) = &mut r.live.interactive {
                        owner.prompt = prompt;
                        r.changed();
                    }
                }
                News::Submitted(client, prompt) => {
                    if r.process == Process::Interactive && r.begun && r.turn.is_some()
                        && owner.is_some_and(|o| !o.detached)
                    {
                        // The CLI already owns this input. Track it until the journal echoes it.
                        r.send(c, client, RequestId::new_v4(), prompt)?;
                    }
                }
                News::Ready => {
                    if let Some(owner) = &mut r.live.interactive { owner.ready = true; }
                    #[cfg(windows)]
                    if db::account(&c.db, r.row.config.account)?.is_some_and(|account| {
                            matches!(account.engine.as_str(), "codex" | "muse" | "antigravity")
                        })
                    {
                        if let Some(owner) = &mut r.live.interactive { owner.detached = true; }
                        let notice = Notice::Said {
                            warning: true,
                            text: "Battlecruiser cannot verify this agent's terminal session on Windows. Exit the CLI yourself and use Continue to find a saved session.".into(),
                        };
                        r.insert(c, Content::Notice(notice), None)?;
                    }
                    r.changed();
                }
                News::Reconnect(session, accepted) => {
                    let original = Claim { session, homes: vec![] };
                    if let Some(owner) = &mut r.live.interactive
                        && owner.detached && r.switched.is_none()
                        && r.process == Process::Interactive && !c.stopping
                        && let Some(account) = db::account(&c.db, r.row.config.account)?
                        && (account.engine == "antigravity" || account.engine == "kimi" && !owner.recorded)
                        && original.thread(&c.db, r.row.config.account)? == Some(id)
                    {
                        owner.detached = false;
                        r.changed();
                        r.insert(c, Content::Notice(Notice::Said {
                            warning: false,
                            text: "Reconnected to the same session. Transcript updates resumed.".into(),
                        }), None)?;
                        let _ = accepted.send(());
                    }
                }
                News::RecoveredStart => {
                    if let Some(owner) = &mut r.live.interactive
                        && owner.detached && !owner.recorded && r.switched.is_none()
                        && !r.live.sessions.contains(&r.row.config.account)
                    {
                        owner.detached = false;
                        r.changed();
                        let text = if r.live.pending.iter().any(|p| p.state == PendingState::NotSent) {
                            "Antigravity is ready. Choose Take back to edit your unsent message."
                        } else {
                            "Antigravity is ready for your first message."
                        };
                        r.insert(c, Content::Notice(Notice::Said { warning: false, text: text.into() }), None)?;
                    }
                }
                News::CanReturn(restart, reply) => {
                    let result = if c.stopping || c.next_program.is_some() || !owner.is_some_and(|o| o.ready) {
                        Err(busy("Wait for the terminal to finish opening."))
                    } else if owner.is_some_and(|o| o.detached) || r.switched.is_some() {
                        Err(busy("The session changed. Exit the agent in its terminal to keep the original conversation separate."))
                    } else if r.working() || r.waiting().next().is_some() {
                        Err(busy("The agent is still working. Wait for it to finish before trying again."))
                    } else if owner.is_some_and(|o| o.recorded) && !r.live.sessions.contains(&r.row.config.account) {
                        Err(busy("Waiting for the agent to save this session."))
                    } else if let Some(account) = restart {
                        r.can_restart(c, account)?
                    } else if let Some(why) = c.unavailable(r.row.config.account)? {
                        Err(why)
                    } else {
                        Ok(())
                    };
                    let _ = reply.send(result);
                }
                News::ConfirmClose => {
                    if let Some(token) = r.closing.take() {
                        if let Some(client) = c.clients.get_mut(&token.0) {
                            client.confirm_close = Some((id, instance));
                        }
                        let why = if r.working() {
                            "The agent is still working in the terminal. Unsent terminal input will be lost."
                        } else {
                            "The terminal may have unsaved input or work in progress."
                        };
                        r.resolved.push((token, Err(busy(why))));
                    }
                }
                News::Returned => {
                    r.live.interactive = None;
                    r.terminal_ended(c, None)?;
                }
                News::Restart(token, config) => {
                    let allowed = r.can_restart(c, config.account)?;
                    r.live.interactive = None;
                    r.terminal_ended(c, None)?;
                    let result = if let Err(why) = allowed {
                        Err(why)
                    } else {
                        let before = std::mem::replace(&mut r.row.config, (*config).clone());
                        let result = r.interact(c, &config)?.map(|_| Reply::Done);
                        if result.is_err() {
                            r.row.config = before;
                        }
                        result
                    };
                    r.resolved.push((token, result));
                }
                News::Suggest => {
                    if let Some((turn, Some(_))) = r.last
                        && !r.working() && r.closing.is_none()
                        && !db::off(&c.db)?.contains(&Feature::NextPrompt)
                    {
                        c.brief_turn(id, turn, &Outcome::Completed)?;
                    }
                }
                News::Detached => r.detach_terminal(c)?,
                News::Records(events) => {
                    if let Some(owner) = &mut r.live.interactive
                        && !owner.recorded
                        && events.iter().any(|e| matches!(e, Event::Item { .. }))
                    {
                        owner.recorded = true;
                        r.changed();
                    }
                    for event in events {
                        if r.live.interactive.is_none_or(|owner| owner.detached) {
                            break;
                        }
                        r.record(c, event)?;
                    }
                }
                News::Ended(why) => r.terminal_ended(c, why)?,
                News::Left => { c.left.insert(id, None); }
            }
            Ok(())
        })
    }
}

impl Run {
    pub(super) fn forwarding_blocked(&self, c: &Core, owner: Interactive) -> Option<CallError> {
        if c.next_program.is_some() || self.closing.is_some() {
            Some(error(ErrorCode::Stopping))
        } else if owner.detached || self.switched.is_some() {
            Some(busy(
                "The session changed. Check the agent terminal on the computer.",
            ))
        } else if owner.prompt.is_some() {
            Some(busy(
                "Answer the agent's request on the computer before sending a message.",
            ))
        } else if self.process != Process::Interactive
            || !owner.ready
            || !self.live.sessions.contains(&self.row.config.account)
        {
            Some(busy(
                "Wait for the agent to save this session before sending a message.",
            ))
        } else {
            None
        }
    }

    fn can_restart(&self, c: &Core, account: AccountId) -> Sql<Result<(), CallError>> {
        if self.closing.is_some()
            || self.working()
            || self.waiting().next().is_some()
            || self.live.interactive.is_none_or(|o| o.detached || !o.ready)
            || self.switched.is_some()
        {
            return Ok(Err(busy(
                "Wait for the terminal to finish before changing settings.",
            )));
        }
        if account != self.row.config.account
            && (self.last.is_some()
                || !self.live.sessions.is_empty()
                || self.live.interactive.is_some_and(|o| o.recorded))
        {
            return Ok(Err(busy(
                "This session belongs to the current account. Select Native to change accounts.",
            )));
        }
        Ok(c.cannot_interact(account)?.map_or(Ok(()), Err))
    }

    pub(super) fn close_agent(
        &mut self,
        c: &mut Core,
        token: Token,
        stop: bool,
    ) -> Sql<Option<Result<Reply, CallError>>> {
        let Some(owner) = self.live.interactive else {
            return Ok(Some(Err(error(ErrorCode::Gone))));
        };
        if self.closing.is_some() || c.stopping || c.next_program.is_some() {
            return Ok(Some(Err(error(ErrorCode::Stopping))));
        }
        let confirmed = c
            .clients
            .get_mut(&token.0)
            .and_then(|client| client.confirm_close.take());
        let force = stop && confirmed == Some((self.row.id, owner.instance));
        if !force && c.shells.contains(&self.row.id) {
            if let Some(client) = c.clients.get_mut(&token.0) {
                client.confirm_close = Some((self.row.id, owner.instance));
            }
            return Ok(Some(Err(busy(
                "A program still runs in the separate shell. Closing will also end the agent terminal.",
            ))));
        }
        if self.process != Process::Interactive {
            // The Native process is still retiring. Cancel the pending launch.
            self.live.interactive = None;
            self.changed();
            self.close(c)?;
            return Ok(Some(Ok(Reply::Done)));
        }
        self.closing = Some(token);
        c.out.push(Out::CloseAgent(owner.instance, force));
        Ok(None)
    }

    pub(super) fn detach_terminal(&mut self, c: &mut Core) -> Sql<()> {
        let Some(owner) = &mut self.live.interactive else {
            return Ok(());
        };
        if std::mem::replace(&mut owner.detached, true) {
            return Ok(());
        }
        self.changed();
        self.release(c, Outcome::Stopped, false)?;
        let notice = Notice::Said {
            warning: true,
            text: "Battlecruiser lost track of this session. Transcript updates stopped to keep conversations separate. Native can only resume the original saved session. Use Continue to open another session.".into(),
        };
        self.insert(c, Content::Notice(notice), None)?;
        Ok(())
    }

    fn mark_unsure(&mut self, c: &Core) -> Sql<bool> {
        let Some(p) = self
            .live
            .pending
            .iter_mut()
            .find(|p| p.state == PendingState::Waiting)
        else {
            return Ok(false);
        };
        p.state = PendingState::Unsure;
        c.db.prepare_cached("UPDATE pending SET state=? WHERE request=?")?
            .execute(params![db::json(&p.state)?, p.request.as_bytes()])?;
        self.changed();
        Ok(true)
    }

    // A queued message can disappear in the CLI or become an answer to a dialog.
    // Keep it recoverable and still accept a late echo. Never repeat the paste.
    fn check_queue(&mut self, c: &mut Core) -> Sql<u32> {
        if self.waiting().next().is_none() {
            return Ok(0);
        }
        let requests =
            c.db.prepare_cached(
                "UPDATE pending SET state=?1 WHERE thread=?2 AND state=?3
             AND (?4 IS NULL OR at < ?4) RETURNING request",
            )?
            .query_map(
                params![
                    db::json(&PendingState::Unsure)?,
                    self.row.id.0,
                    db::json(&PendingState::Waiting)?,
                    self.turn.as_ref().map(|turn| turn.at),
                ],
                |row| Ok(RequestId::from_bytes(row.get(0)?)),
            )?
            .collect::<Sql<HashSet<_>>>()?;
        if !requests.is_empty() {
            for p in &mut self.live.pending {
                if requests.contains(&p.request) {
                    p.state = PendingState::Unsure;
                }
            }
            self.changed();
            // Older daemons opened a turn for the queue even when the CLI stayed idle.
            self.end_unbegun(c)?;
        }
        Ok(requests.len() as u32)
    }

    fn record(&mut self, c: &mut Core, event: Event) -> Sql<()> {
        if let Event::Item {
            content: Content::User(prompt),
            parent: None,
            ..
        } = &event
        {
            if matches!(self.row.title.as_str(), PLACEHOLDER | "Claude Code")
                && self.last.is_none()
                && !prompt.is_blank()
                && db::title_flags(&c.db, self.row.id)? == (false, 0)
            {
                self.row.title = calls::title(prompt);
            }
            let first = self
                .waiting()
                .chain(
                    self.live
                        .pending
                        .iter()
                        .filter(|p| p.state == PendingState::Unsure),
                )
                .find(|p| {
                    p.prompt.text.trim() == prompt.text.trim()
                        && p.prompt.pictures == prompt.pictures
                })
                .map(|p| p.request);
            if let Some(request) = first {
                self.terminal_followups = true;
                return self.resolve(c, request, true);
            }
        }
        // A CLI may rewrite the prompt or handle a slash command without echoing it.
        // Never deliver an unmatched first message again when the next turn starts.
        if matches!(event, Event::TurnEnded(_)) && !std::mem::take(&mut self.terminal_followups) {
            self.mark_unsure(c)?;
        }
        let event = match event {
            Event::TurnEnded(outcome) => Event::TurnEnded(cut(c, outcome)),
            event => event,
        };
        // Never forward protocol controls, approvals or prompts to a terminal.
        match event {
            Event::Session(_)
            | Event::TurnStarted { .. }
            | Event::TurnEnded(_)
            | Event::Item { .. }
            | Event::Append { .. }
            | Event::Removed(_)
            | Event::Progress { .. }
            | Event::Background(_)
            | Event::LeftRunning { .. } => self.event(c, event),
            _ => Ok(()),
        }
    }

    pub(super) fn interact(
        &mut self,
        c: &mut Core,
        config: &Config,
    ) -> Sql<Result<Reply, CallError>> {
        if let Some(why) = c.cannot_interact(config.account)? {
            return Ok(Err(why));
        }
        if *config != self.row.config {
            return Ok(Err(busy(
                "Thread settings changed. Check the account and try again.",
            )));
        }
        if self.row.closed.is_some() || !self.idle() || self.removing.is_some() {
            return Ok(Err(busy(
                "Open the thread and wait for Native and its background work to finish first.",
            )));
        }
        let id = self.row.id;
        if let Some(cwd) = db::cwd(&c.db, id)?
            && c.removing(&cwd)?
        {
            return Ok(Err(busy(worktree::GOES)));
        }
        let Some(account) = db::account(&c.db, config.account)? else {
            return Ok(Err(error(ErrorCode::NotFound)));
        };
        let session =
            c.db.prepare_cached(
                "SELECT account, copy_of IS NOT NULL FROM sessions WHERE thread=? AND engine=?",
            )?
            .query_row(params![id.0, account.engine], |row| {
                Ok((AccountId(row.get(0)?), row.get::<_, bool>(1)?))
            })
            .optional()?;
        if session.is_some_and(|(owner, copy)| owner != config.account || copy)
            || self.last.is_some()
                && (session.is_none() || db::history(&c.db, id, &account.engine, true)?.is_some())
        {
            return Ok(Err(busy(
                "Continue in Native first so the agent has a saved session with the latest conversation.",
            )));
        }
        self.reserve(c)?;
        Ok(Ok(Reply::Thread(id)))
    }

    pub(super) fn reserve(&mut self, c: &mut Core) -> Sql<()> {
        self.release(c, Outcome::Stopped, false)?;
        self.claim_terminal();
        // A retiring process still owns the file. Only its exit may start the PTY.
        if self.process == Process::None {
            self.start(c)?;
        }
        Ok(())
    }

    pub(super) fn claim_terminal(&mut self) {
        self.terminal_followups = false;
        self.live.interactive = Some(Interactive {
            instance: RequestId::new_v4(),
            ready: false,
            detached: false,
            recorded: false,
            prompt: None,
        });
        self.changed();
    }

    pub(super) fn terminal_ended(&mut self, c: &mut Core, why: Option<String>) -> Sql<()> {
        self.process = Process::None;
        let closing = self.closing.take();
        if closing.is_some() {
            self.close(c)?;
        } else {
            self.release(c, cut(c, Outcome::Stopped), false)?;
        }
        let owner = self.live.interactive.take();
        self.switched = None;
        self.changed();
        if let Some(token) = closing {
            self.resolved.push((token, Ok(Reply::Done)));
            return Ok(());
        }
        let why = why.or_else(|| {
            let owner = owner?;
            (owner.ready && !owner.detached && !owner.recorded).then(|| {
                "The agent saved no new conversation records. Native resumes the last saved session or starts fresh if there is none.".into()
            })
        });
        if let Some(text) = why {
            self.insert(
                c,
                Content::Notice(Notice::Said {
                    warning: true,
                    text,
                }),
                None,
            )?;
        }
        Ok(())
    }
}
