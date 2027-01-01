//! An old conversation on its way into a thread. It comes in parts, so that nobody waits for it.

use super::*;
use std::path::{Path, PathBuf};

/// Engine and session id.
pub type Which = (String, String);

/// What the reader of a session says. A sender that comes with it says that there is room for more. It goes without a
/// word if nobody wants more.
pub enum News {
    Found(Found, oneshot::Sender<()>),
    Told(Vec<(Millis, Event)>, oneshot::Sender<()>),
    Over(Result<(), CallError>),
}

pub struct Found {
    pub copies: bool,
    /// Its folder as a project: path and name.
    pub folder: (String, String),
    /// When the folder is in a worktree: the project in the repository that it belongs to.
    pub worktree: Option<Box<((String, String), Worktree)>>,
    pub title: String,
    /// The accounts that can go on with it.
    pub homes: Vec<PathBuf>,
}

/// Nobody has heard of the thread yet. If the end never comes, the next start of the daemon deletes what is there.
#[derive(Default)]
pub(super) struct Arriving {
    tokens: Vec<Token>,
    run: Option<Run>,
    copies: bool,
    title: Option<String>,
}

/// A thread keeps the original until it makes a copy or goes to another agent. With Muse it keeps the original.
const TAKEN: &str = "FROM sessions s WHERE NOT (session IS copy_of AND EXISTS(
    SELECT 1 FROM turns t JOIN accounts a ON a.id=t.account WHERE t.thread=s.thread AND a.engine<>s.engine))";

impl Core {
    /// Nothing is read of the others. One that is not there any more was chosen all the same.
    fn chosen(&self) -> Sql<Vec<Account>> {
        let mut accounts = db::accounts(&self.db)?;
        accounts.retain(|a| a.used == Some(true));
        Ok(accounts)
    }

    pub(super) fn sessions(&mut self, token: Token) -> Sql<()> {
        let taken = format!("SELECT engine,session {TAKEN}");
        let mut taken = self.db.prepare_cached(&taken)?;
        let taken = taken
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Sql<_>>()?;
        let mut accounts = db::accounts(&self.db)?;
        let unused = accounts
            .iter()
            .filter(|a| a.present && !a.in_use())
            .map(|a| a.engine.clone())
            .collect();
        accounts.retain(|a| a.used == Some(true));
        let projects = db::projects(&self.db, None)?
            .into_iter()
            .map(|p| PathBuf::from(p.path))
            .collect();
        self.out
            .push(Out::Sessions(token, accounts, taken, unused, projects));
        Ok(())
    }

    pub(super) fn continue_session(
        &mut self,
        token: Token,
        session: Which,
        folder: Option<String>,
        title: Option<String>,
    ) -> Sql<()> {
        let thread = self
            .db
            .prepare_cached(&format!("SELECT thread {TAKEN} AND engine=? AND session=?"))?
            .query_row([&session.0, &session.1], |r| r.get(0).map(ThreadId))
            .optional()?;
        if let Some(thread) = thread {
            self.reply(token, Ok(Reply::Thread(thread)));
            return Ok(());
        }
        let accounts = self.chosen()?;
        let projects = db::projects(&self.db, None)?
            .into_iter()
            .map(|p| PathBuf::from(p.path))
            .collect();
        let arriving = self.arriving.entry(session.clone()).or_default();
        if arriving.title.is_none()
            && let Some(custom) = title.filter(|t| !t.trim().is_empty())
        {
            arriving.title = Some(custom);
        }
        arriving.tokens.push(token);
        if arriving.tokens.len() == 1 {
            self.out
                .push(Out::Continue(session, accounts, folder, projects));
        }
        Ok(())
    }

    pub(super) fn news(&mut self, session: Which, news: News) -> Sql<()> {
        let Some(mut arriving) = self.arriving.remove(&session) else {
            return Ok(());
        };
        let over = match (news, &mut arriving.run) {
            (News::Found(found, more), run @ None) => {
                arriving.copies = found.copies;
                match self.arrives(&session.0, found, arriving.title.as_deref())? {
                    Some(thread) => {
                        *run = Some(thread);
                        self.out.push(Out::Room(more));
                        self.arriving.insert(session, arriving);
                        return Ok(());
                    }
                    None => Err(CallError {
                        code: ErrorCode::NotFound,
                        message: "None of your accounts can open this session.".into(),
                    }),
                }
            }
            (News::Told(events, more), Some(run)) => {
                let now = self.now;
                let told = events.into_iter().try_for_each(|(at, event)| {
                    self.now = at;
                    run.told(self, event)
                });
                self.now = now;
                told?;
                // Nobody has it open.
                run.change = run::change(run.row.id);
                self.out.push(Out::Room(more));
                self.arriving.insert(session, arriving);
                return Ok(());
            }
            (News::Over(Ok(())), Some(run)) => Ok(self.arrived(session, run, arriving.copies)?),
            (News::Over(Err(error)), run) => {
                if let Some(run) = run {
                    db::drop_half(&self.db, Some(run.row.id))?;
                }
                Err(error)
            }
            _ => Err(error(ErrorCode::Internal)),
        };
        for token in arriving.tokens {
            self.reply(token, over.clone().map(Reply::Thread));
        }
        Ok(())
    }

    /// Whoever still waits for a session hears that it was not read. The next daemon deletes what is there of it.
    pub(super) fn end_now(&mut self) {
        self.deadline = true;
        for (_, arriving) in std::mem::take(&mut self.arriving) {
            for token in arriving.tokens {
                self.reply(token, Err(error(ErrorCode::Stopping)));
            }
        }
    }

    /// Nothing without an account that can go on with it.
    fn arrives(
        &mut self,
        engine: &str,
        found: Found,
        custom_title: Option<&str>,
    ) -> Sql<Option<Run>> {
        let mut accounts = db::accounts(&self.db)?;
        accounts.retain(|account| {
            let can = |home: &PathBuf| home == Path::new(&account.home);
            account.engine == engine && account.in_use() && found.homes.iter().any(can)
        });
        if accounts.is_empty() {
            return Ok(None);
        }
        let cwd = found.folder.0.clone();
        let (project, worktree) = match found.worktree.map(|found| *found) {
            Some((project, worktree)) => (project, Some(worktree)),
            None => (found.folder, None),
        };
        let project = self.add_project(project)?;
        let newest = db::projects(&self.db, Some(project))?.pop();
        let newest = newest.and_then(|p| Some(p.config?.account));
        let account = accounts.iter().find(|a| Some(a.id) == newest);
        let Some(account) = account.or(accounts.first()) else {
            return Ok(None);
        };
        let custom = custom_title.map(str::trim).filter(|t| !t.is_empty());
        let title = match custom.or_else(|| {
            let t = found.title.trim();
            (!t.is_empty()).then_some(t)
        }) {
            Some(title) => calls::title(&title.into()),
            None => "Continued session".into(),
        };
        let id = ThreadId(self.id()?);
        self.db
            .prepare_cached(
                "INSERT INTO threads
                 (id,project,cwd,title,account,outcome_state,since,returned,unseen,arriving,worktree)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?7,0,1,?8)",
            )?
            .execute(params![
                id.0,
                project.0,
                cwd,
                title,
                account.id.0,
                db::json(&State::Idle)?,
                self.now,
                worktree.as_ref().map(db::json).transpose()?
            ])?;
        if custom.is_some() {
            db::set_manual_title(&self.db, id)?;
        }
        let mut run = Run::load(&self.db, id)?;
        if let Some(run) = &mut run {
            // As with an agent that leaves, what its programs left is read later: when it is a thread.
            run.process = Process::Leaving;
        }
        Ok(run)
    }

    /// From here on it is a thread like any other, and seen.
    fn arrived(&mut self, session: Which, run: &mut Run, copies: bool) -> Sql<ThreadId> {
        run.release(self, Outcome::Stopped, false)?;
        run.process = Process::None;
        run.rest = State::Idle;
        run.row.since = self.now;
        run.row.returned = self.now;
        run.row.unseen = false;
        db::save_thread(&self.db, &run.row, run.rest)?;
        let id = run.row.id;
        let before = self
            .db
            .prepare_cached("SELECT thread FROM sessions WHERE engine=? AND session=?")?
            .query_row([&session.0, &session.1], |r| r.get(0).map(ThreadId))
            .optional()?;
        if let Some(before) = before {
            self.edit(before, |run, c| run.gives_up(c, &session))?;
        }
        self.db.execute(
            "INSERT INTO sessions(thread,engine,session,account,copy_of)
             SELECT ?1,engine,?2,id,?4 FROM accounts WHERE id=?3",
            params![
                id.0,
                session.1,
                run.row.config.account.0,
                copies.then_some(&session.1)
            ],
        )?;
        self.db
            .execute("UPDATE threads SET arriving=0 WHERE id=?", [id.0])?;
        self.push_project(run.row.project)?;
        self.push(None, ServerMsg::Thread(run.row.clone()));
        self.keep_what_is_left(Some(id))?;
        Ok(id)
    }
}

impl Run {
    fn gives_up(&mut self, c: &Core, session: &Which) -> Sql<()> {
        c.db.execute(
            "DELETE FROM sessions WHERE engine=? AND session=?",
            [&session.0, &session.1],
        )?;
        self.live.sessions = db::sessions(&c.db, self.row.id)?;
        self.changed();
        Ok(())
    }

    fn told(&mut self, c: &mut Core, event: Event) -> Sql<()> {
        match event {
            Event::TurnStarted { by_agent } => {
                self.end(c, Outcome::Stopped)?;
                self.open_as(c, None, by_agent)
            }
            Event::TurnEnded(outcome) => self.end(c, outcome),
            Event::Item { .. } | Event::Append { .. } | Event::Removed(_) => self.event(c, event),
            Event::Progress { .. } | Event::LeftRunning { .. } => self.event(c, event),
            // What else went on is long over.
            _ => Ok(()),
        }
    }
}
