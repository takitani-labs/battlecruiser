use super::*;

const WORKS: &str = "An agent still works in this worktree.";
pub(super) const GOES: &str = "This worktree is already being removed.";
const GONE: &str = "The worktree is removed. The next message brings it back.";

/// A thread that waits for its worktree. The database has nothing of it yet.
pub(super) struct Starting {
    /// The one that sent it last comes last.
    tokens: Vec<Token>,
    pub project: ProjectId,
    config: Config,
    message: Option<calls::First>,
}

impl Core {
    /// Whether this request waits for its worktree already.
    pub(super) fn joins(&mut self, token: Token, request: RequestId) -> bool {
        let known = self.starting.get_mut(&request);
        known.map(|start| start.tokens.push(token)).is_some()
    }

    pub(super) fn start_in_worktree(
        &mut self,
        token: Token,
        request: RequestId,
        project: (ProjectId, String),
        config: Config,
        message: Option<calls::First>,
    ) -> Sql<()> {
        self.out.push(Out::Git(Job::Make {
            request,
            project: project.1,
            title: interactive::title(&message),
            taken: db::taken(&self.db)?,
        }));
        let start = Starting {
            tokens: vec![token],
            project: project.0,
            config,
            message,
        };
        self.starting.insert(request, start);
        Ok(())
    }

    pub(super) fn made(
        &mut self,
        request: RequestId,
        made: Result<(String, Worktree), CallError>,
    ) -> Sql<()> {
        let Some(start) = self.starting.remove(&request) else {
            return Ok(());
        };
        let result = match made {
            Ok((cwd, _))
                if start.message.as_ref().is_none_or(|m| m.interactive)
                    && self.removing(&cwd)? =>
            {
                Err(busy(GOES))
            }
            Ok((_, ref worktree))
                if let Some(mut error) = self.unavailable(start.config.account)? =>
            {
                error.message.push_str(&format!(
                    " No thread was started. Git created a worktree at {}.",
                    worktree.path
                ));
                Err(error)
            }
            Ok((cwd, worktree)) => {
                let by = start.tokens.last().map_or(0, |token| token.0);
                let id = self.begin(
                    by,
                    request,
                    (start.project, cwd),
                    start.config,
                    start.message,
                    (Some(&worktree), None),
                )?;
                if self.stopping {
                    self.edit(id, |r, c| {
                        r.release(c, Outcome::Failed(Failure::DaemonStopped), false)
                    })?;
                }
                Ok(Reply::Thread(id))
            }
            Err(error) => Err(error),
        };
        for token in start.tokens {
            self.reply(token, result.clone());
        }
        Ok(())
    }

    /// At all that changed, or at one file, and where it was before.
    pub(super) fn look(
        &mut self,
        token: Token,
        thread: ThreadId,
        file: Option<(FilePath, Option<FilePath>)>,
    ) -> Sql<()> {
        let (folder, worktree) = db::worktree(&self.db, thread)?;
        // The person can have changed what is checked out, or deleted the branch.
        if let (None, Some(worktree)) = (&file, worktree.clone()) {
            self.look_at(thread, worktree);
        }
        self.out.push(Out::Git(Job::Look {
            token,
            folder,
            worktree,
            file,
        }));
        Ok(())
    }

    fn look_at(&mut self, thread: ThreadId, worktree: Worktree) {
        self.looks += 1;
        self.out.push(Out::Git(Job::Head {
            thread,
            look: self.looks,
            worktree,
        }));
    }

    /// The threads in this folder, or below it.
    fn inside(&self, folder: &str) -> Sql<Vec<ThreadId>> {
        let mut inside = self.db.prepare_cached(
            "SELECT id FROM threads WHERE cwd=?1 OR substr(cwd,1,length(?1)+1)=?1||'/'",
        )?;
        let inside = inside.query_map([folder], |r| r.get(0).map(ThreadId))?;
        inside.collect()
    }

    pub(super) fn removing(&self, cwd: &str) -> Sql<bool> {
        for run in self.active.values().filter(|r| r.removing.is_some()) {
            if let (_, Some(tree)) = db::worktree(&self.db, run.row.id)?
                && std::path::Path::new(cwd).starts_with(tree.path)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Where a new shell of this thread starts.
    pub(super) fn folder(&self, id: ThreadId) -> Sql<Result<String, CallError>> {
        let Some(folder) = db::cwd(&self.db, id)? else {
            return Ok(Err(error(ErrorCode::NotFound)));
        };
        if db::thread(&self.db, id)?.is_some_and(|t| t.config.teleport.is_some()) {
            return Ok(Err(busy(
                "Use the remote checkout shown in the Teleport bar.",
            )));
        }
        let goes = self.active.get(&id).is_some_and(|r| r.removing.is_some());
        let gone = db::worktree(&self.db, id)?.1.is_some_and(|w| w.removed);
        Ok(match (goes, gone) {
            (true, _) => Err(busy(GOES)),
            (_, true) => Err(busy(GONE)),
            _ => Ok(folder),
        })
    }
}

/// Several can look at the same time, and one that began earlier can be the last to answer.
pub(super) fn newest(last: &mut HashMap<ThreadId, u64>, thread: ThreadId, look: u64) -> bool {
    let last = last.entry(thread).or_default();
    let newest = look > *last;
    *last = look.max(*last);
    newest
}

fn busy(message: &str) -> CallError {
    CallError {
        code: ErrorCode::Busy,
        message: message.into(),
    }
}

impl Run {
    /// Its agent leaves first. Until the folder is gone, a message waits like it does for an agent that leaves.
    pub(super) fn remove_worktree(
        &mut self,
        c: &mut Core,
        token: Token,
    ) -> Sql<Option<Result<Reply, CallError>>> {
        if self.row.worktree.is_none() {
            return Ok(Some(Err(CallError {
                code: ErrorCode::NotFound,
                message: "This thread has no worktree of its own.".into(),
            })));
        }
        if self.removing.is_some() {
            return Ok(Some(Err(busy(GOES))));
        }
        if self.busy() {
            return Ok(Some(Err(busy(WORKS))));
        }
        self.release(c, Outcome::Stopped, false)?;
        self.removing = Some(token);
        if self.process == Process::None {
            self.left(c)?;
        }
        Ok(None)
    }

    /// Its agent works in the folder no more.
    pub(super) fn left(&mut self, c: &mut Core) -> Sql<()> {
        self.process = Process::None;
        c.keep_what_is_left(Some(self.row.id))?;
        if self.removing.is_some()
            && let (_, Some(worktree)) = db::worktree(&c.db, self.row.id)?
        {
            let inside = c.inside(&worktree.path)?;
            let works = |id| c.active.get(id).is_some_and(Run::busy);
            if !inside.iter().any(works) {
                self.process = Process::Leaving;
                c.out.push(Out::Git(Job::Remove {
                    thread: self.row.id,
                    worktree,
                    inside,
                }));
                return Ok(());
            }
            let token = self.removing.take();
            self.resolved
                .extend(token.map(|token| (token, Err(busy(WORKS)))));
        }
        if self.live.interactive.is_some() || self.waiting().next().is_some() {
            self.start(c)?;
        }
        Ok(())
    }

    pub(super) fn worktree_removed(
        &mut self,
        c: &mut Core,
        head: Option<Head>,
        result: Result<Reply, CallError>,
    ) -> Sql<()> {
        if let Some(head) = head {
            self.set_worktree(c, |worktree| {
                worktree.head = head;
                worktree.removed = true;
            })?;
        }
        let token = self.removing.take();
        self.resolved.extend(token.map(|token| (token, result)));
        self.left(c)
    }

    /// The agent can have checked out something else.
    pub(super) fn look_at_head(&self, c: &mut Core) -> Sql<()> {
        if self.row.worktree.is_some()
            && let (_, Some(worktree)) = db::worktree(&c.db, self.row.id)?
        {
            c.look_at(self.row.id, worktree);
        }
        Ok(())
    }

    /// An agent can make a worktree by itself and go on there. Its edits tell where it works, and what it reads does not.
    pub(super) fn has_edited(&mut self, c: &mut Core, tool: &Tool) -> Sql<()> {
        let folder = match tool.label.ends_with(" files") {
            // Some name no file when there are several.
            true => (tool.detail.rsplit(", ").next())
                .filter(|path| !path.is_empty())
                .map(|path| path.rsplit_once('/').map_or("", |(folder, _)| folder)),
            false => Some(&*tool.detail),
        };
        if let Some(folder) = folder
            && self.edited.as_deref() != Some(folder)
        {
            self.edited = Some(folder.into());
            self.look_for_place(c, Edited::Now(folder.into()))?;
        }
        Ok(())
    }

    /// The worktree can be gone, or have another branch.
    pub(super) fn look_at_place(&mut self, c: &mut Core) -> Sql<()> {
        self.edited = None;
        if let Some(tree) = &self.row.elsewhere {
            self.look_for_place(c, Edited::Before(tree.folder.clone()))?;
        }
        Ok(())
    }

    fn look_for_place(&self, c: &mut Core, edited: Edited) -> Sql<()> {
        let folder = db::cwd(&c.db, self.row.id)?.unwrap_or_default();
        c.looks += 1;
        c.out.push(Out::Git(Job::Place {
            thread: self.row.id,
            look: c.looks,
            folder,
            edited,
        }));
        Ok(())
    }

    pub(super) fn works_in(&mut self, c: &Core, tree: Option<Tree>) -> Sql<()> {
        if self.row.elsewhere != tree {
            db::save_elsewhere(&c.db, self.row.id, tree.as_ref())?;
            self.row.elsewhere = tree;
        }
        Ok(())
    }

    pub(super) fn checked_out(&mut self, c: &mut Core, head: Head, there: bool) -> Sql<()> {
        let removed = self.row.worktree.as_ref().is_some_and(|w| w.removed);
        // It stays so without an agent that brings it back.
        let gone = removed && self.process == Process::None;
        // Then this is from before it was removed, or before it came back.
        if there == gone {
            return Ok(());
        }
        self.set_worktree(c, |worktree| {
            worktree.head = head;
            worktree.removed = gone;
        })
    }

    fn set_worktree(&mut self, c: &Core, set: impl FnOnce(&mut Worktree)) -> Sql<()> {
        let (folder, Some(mut worktree)) = db::worktree(&c.db, self.row.id)? else {
            return Ok(());
        };
        let before = worktree.clone();
        set(&mut worktree);
        if worktree == before {
            return Ok(());
        }
        db::save_worktree(&c.db, self.row.id, &worktree)?;
        self.row.worktree = Some(worktree.shown(folder));
        Ok(())
    }
}
