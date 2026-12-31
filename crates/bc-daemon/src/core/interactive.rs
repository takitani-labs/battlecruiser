//! A terminal owns the Claude session even between turns and with no windows open.

use super::*;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Claim {
    pub session: String,
    pub homes: Vec<PathBuf>,
}

pub enum News {
    Switched(Option<Claim>),
    Ready,
    Detached,
    Records(Vec<Event>),
    Ended(Option<String>),
    Left,
}

const PLACEHOLDER: &str = "Claude Code";

pub(super) fn title(message: &Option<(Prompt, Prompt)>) -> String {
    message
        .as_ref()
        .map_or_else(|| PLACEHOLDER.into(), |(_, prompt)| calls::title(prompt))
}

pub(super) fn busy(message: &str) -> CallError {
    CallError {
        code: ErrorCode::Busy,
        message: message.into(),
    }
}

pub(super) fn occupied() -> CallError {
    busy("Claude Code owns this thread. Exit Claude in its desktop terminal to return to Native.")
}

impl Claim {
    fn thread(&self, db: &Connection) -> Sql<Option<ThreadId>> {
        let found = db
            .prepare_cached(
                "SELECT t.id,a.home FROM sessions s JOIN threads t ON t.id=s.thread
             JOIN accounts a ON a.id=t.account AND a.engine=s.engine
             WHERE s.engine='claude' AND s.session=?",
            )?
            .query_row([&self.session], |row| {
                Ok((ThreadId(row.get(0)?), row.get::<_, String>(1)?))
            })
            .optional()?;
        Ok(found.and_then(|(id, home)| {
            self.homes
                .contains(&bc_engine::system::native(&home))
                .then_some(id)
        }))
    }
}

impl Core {
    pub(super) fn claimed(&self, thread: ThreadId) -> Sql<bool> {
        for claim in self.active.values().filter_map(|r| r.switched.as_ref()) {
            if claim.thread(&self.db)? == Some(thread) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn cannot_interact(&self, account: AccountId) -> Sql<Option<CallError>> {
        if self.stopping || db::off(&self.db)?.contains(&Feature::Terminal) {
            return Ok(Some(error(ErrorCode::Denied)));
        }
        if let Some(why) = self.unavailable(account)? {
            return Ok(Some(why));
        }
        let claude = db::account(&self.db, account)?.is_some_and(|a| a.engine == "claude");
        Ok((!claude).then(|| busy("Terminal and Split require a Claude Code account.")))
    }

    pub(super) fn interactive(&mut self, id: ThreadId, instance: RequestId, news: News) -> Sql<()> {
        let owner = self.active.get(&id).and_then(|r| r.live.interactive);
        if owner.is_none_or(|owner| owner.instance != instance) {
            return Ok(());
        }
        self.edit(id, |r, c| {
            match news {
                News::Switched(claim) => {
                    // Native must resume from disk when the other terminal gives the session back.
                    if let Some(claim) = &claim
                        && let Some(id) = claim.thread(&c.db)?
                        && c.active.get(&id).is_some_and(|r| r.process == Process::Up)
                    {
                        c.edit(id, |r, _| {
                            r.retire_when_idle = true;
                            Ok(())
                        })?;
                    }
                    r.switched = claim;
                }
                News::Ready => {
                    if let Some(owner) = &mut r.live.interactive { owner.ready = true; }
                    r.changed();
                }
                News::Detached => {
                    if let Some(owner) = &mut r.live.interactive { owner.detached = true; }
                    r.changed();
                    r.release(c, Outcome::Stopped, false)?;
                    let text = "Claude changed sessions, rewound the conversation, or stopped writing a readable transcript. Updates stopped to keep conversations separate. Native can only resume the original saved session. Use Continue to open another session.";
                    let notice = Notice::Said { warning: true, text: text.into() };
                    r.insert(c, Content::Notice(notice), None)?;
                }
                News::Records(events) => {
                    if let Some(owner) = &mut r.live.interactive
                        && !owner.recorded
                    {
                        owner.recorded = true;
                        r.changed();
                    }
                    for event in events {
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
    fn record(&mut self, c: &mut Core, event: Event) -> Sql<()> {
        if let Event::Item {
            content: Content::User(prompt),
            parent: None,
            ..
        } = &event
            && self.row.title == PLACEHOLDER
            && self.last.is_none()
            && !prompt.is_blank()
            && db::title_flags(&c.db, self.row.id)? == (false, 0)
        {
            self.row.title = calls::title(prompt);
        }
        // Never forward protocol controls, approvals or prompts to a terminal.
        match event {
            Event::Session(_)
            | Event::TurnStarted { .. }
            | Event::TurnEnded(_)
            | Event::Item { .. }
            | Event::Append { .. }
            | Event::Removed(_)
            | Event::Progress { .. }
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
        let session =
            c.db.prepare_cached("SELECT copy_of FROM sessions WHERE thread=? AND engine='claude'")?
                .query_row([id.0], |row| row.get::<_, Option<String>>(0))
                .optional()?;
        if self.last.is_some()
            && (session.is_none()
                || session.flatten().is_some()
                || db::history(&c.db, id, "claude", true)?.is_some())
        {
            return Ok(Err(busy(
                "Continue in Native first. Claude needs a saved session with the latest conversation before it can open in Terminal.",
            )));
        }
        self.reserve(c)?;
        Ok(Ok(Reply::Thread(id)))
    }

    pub(super) fn reserve(&mut self, c: &mut Core) -> Sql<()> {
        self.release(c, Outcome::Stopped, false)?;
        self.live.interactive = Some(Interactive {
            instance: RequestId::new_v4(),
            ready: false,
            detached: false,
            recorded: false,
        });
        self.changed();
        // A retiring process still owns the file. Only its exit may start the PTY.
        if self.process == Process::None {
            self.start(c)?;
        }
        Ok(())
    }

    pub(super) fn terminal_ended(&mut self, c: &mut Core, why: Option<String>) -> Sql<()> {
        self.process = Process::None;
        self.release(c, Outcome::Stopped, false)?;
        let owner = self.live.interactive.take();
        let why = why.or_else(|| {
            let owner = owner?;
            (owner.ready && !owner.detached && !owner.recorded).then(|| {
                "Claude saved no new conversation records. Check transcript persistence. Native can only use the last saved session and will start fresh if there is none.".into()
            })
        });
        self.switched = None;
        self.changed();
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
