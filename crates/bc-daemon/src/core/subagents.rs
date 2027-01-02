use super::*;
use std::path::Path;

impl Core {
    pub(super) fn is_open(&self, id: ThreadId) -> bool {
        self.clients.values().any(|s| s.open.contains(&id))
    }

    pub(super) fn windows_on(&self, thread: ThreadId) -> Vec<Client> {
        let windows = self.clients.iter();
        let windows = windows.filter(|(_, c)| c.phone.is_none() && c.open.contains(&thread));
        windows.map(|(id, _)| *id).collect()
    }

    /// Brings what became different in the lists of subagents to who has the thread open.
    pub(super) fn publish_subagents(&mut self) -> Sql<()> {
        let mut news: BTreeMap<ThreadId, Subagents> = BTreeMap::new();
        for ((thread, id), mut changed) in std::mem::take(&mut self.touched_subagents) {
            let running = self.streaming(thread);
            if let Some(line) = db::last_line(&self.db, thread, id, running)? {
                changed |= self
                    .db
                    .prepare_cached("UPDATE items SET line=?1 WHERE id=?2 AND line<>?1")?
                    .execute(params![line, id.0])?
                    > 0;
            }
            if !changed || !self.is_open(thread) {
                continue;
            }
            let news = news.entry(thread).or_insert_with(|| Subagents {
                thread,
                changed: vec![],
                removed: vec![],
            });
            match db::subagent(&self.db, id)? {
                Some(entry) => news.changed.push(entry),
                None => news.removed.push(id),
            }
        }
        for (thread, news) in news {
            self.send(self.windows_on(thread), ServerMsg::Subagents(news));
        }
        Ok(())
    }

    /// Whether it asks for what a subagent did, and not for what its thread shows. Also for what a phone cannot ask for.
    pub(super) fn goes_inside(&self, call: &Call) -> Sql<bool> {
        match call {
            Call::Open { thread } | Call::Older { thread, .. } => {
                Ok(self.subagent(*thread)?.is_some())
            }
            Call::Body { item, .. } => db::is_inside(&self.db, *item),
            Call::Watch
            | Call::Close { .. }
            | Call::QuickReplies { .. }
            | Call::Send { by: None, .. }
            | Call::TakeBack { .. }
            | Call::Stop { .. }
            | Call::Answer { .. }
            | Call::Seen { .. }
            | Call::SnoozeThread { .. }
            | Call::UnsnoozeThread { .. }
            | Call::CloseThread { .. }
            | Call::Draft { .. }
            | Call::SaveDraft { .. }
            | Call::Push { .. }
            | Call::WriteDown { .. }
            | Call::Links
            | Call::SaveLink { .. }
            | Call::UpdateLink { .. }
            | Call::DeleteLink { .. }
            | Call::AttachLink { .. }
            // Of those that people sent. Whatever an agent looked at is refused where the file is.
            | Call::Picture { .. } => Ok(false),
            Call::MachineLoad
            | Call::TestDocker { .. }
            | Call::CheckOn { .. }
            | Call::ExportThread { .. }
            | Call::ImportThread { .. }
            | Call::Start { .. }
            | Call::StartInteractive { .. }
            | Call::StartFor { .. }
            | Call::Send { by: Some(_), .. }
            | Call::AnswerFor { .. }
            | Call::Resume { .. }
            | Call::Configure { .. }
            | Call::Rename { .. }
            | Call::ReopenThread { .. }
            | Call::RemoveWorktree { .. }
            | Call::Commands { .. }
            | Call::InRepository { .. }
            | Call::StartInWorktree { .. }
            | Call::Worktrees { .. }
            | Call::Changes { .. }
            | Call::Diff { .. }
            | Call::File { .. }
            | Call::Find { .. }
            | Call::Follow(_)
            | Call::Unfollow(_)
            | Call::QuickReply { .. }
            | Call::Sent { .. }
            | Call::KeepUnsent { .. }
            | Call::DeleteUnsent { .. }
            | Call::Prompts { .. }
            | Call::KeepPicture { .. }
            | Call::KeepSmall { .. }
            | Call::ListFolder { .. }
            | Call::Switch { .. }
            | Call::Choose { .. }
            | Call::SetDefault { .. }
            | Call::LookForAccounts
            | Call::SignIn { .. }
            | Call::Recent
            | Call::AddProject { .. }
            | Call::RemoveProject { .. }
            | Call::Tabs
            | Call::KeepTab { .. }
            | Call::LinkSyncSettings
            | Call::ConfigureLinkSync(_)
            | Call::SyncLinks
            | Call::TriageLink { .. }
            | Call::Listen
            | Call::Hear
            | Call::StopListening { .. }
            | Call::Dictation
            | Call::DictateWith(_)
            | Call::AgentHint
            | Call::SetAgentHint(_)
            | Call::SetSkill(_)
            | Call::SetApproach { .. }
            | Call::Translate { .. }
            | Call::Translation
            | Call::TranslateWith(_)
            | Call::Sessions
            | Call::Continue { .. }
            | Call::Interact { .. }
            | Call::ReturnToNative { .. }
            | Call::AgentTerminal { .. }
            | Call::Terminal { .. }
            | Call::Phone { .. }
            | Call::Away { .. } => Ok(true),
        }
    }

    /// Of a thread, or of a subagent.
    pub(super) fn transcript(&self, id: ThreadId) -> Sql<Option<Transcript>> {
        if self.exists(Place::Thread(id))? {
            return self.snapshot(id).map(Some);
        }
        let Some((thread, call)) = self.subagent(id)? else {
            return Ok(None);
        };
        if db::is_work(&self.db, call.id)? {
            let live = live(&call);
            let mut page = Page::default();
            page.items.push(alone(call));
            return Ok(Some(Transcript {
                page,
                live,
                subagents: vec![],
                albums: vec![],
            }));
        }
        let mut page = self.page_inside(thread, &call, i64::MAX)?;
        page.turns.push(db::turn_inside(&self.db, thread, &call)?);
        Ok(Some(Transcript {
            page,
            live: live(&call),
            subagents: vec![],
            albums: vec![],
        }))
    }

    pub(super) fn older(&self, id: ThreadId, before: i64) -> Sql<Option<Page>> {
        if self.exists(Place::Thread(id))? {
            return self.page(id, before).map(Some);
        }
        match self.subagent(id)? {
            Some((thread, call)) => self.page_inside(thread, &call, before).map(Some),
            None => Ok(None),
        }
    }

    fn subagent(&self, id: ThreadId) -> Sql<Option<(ThreadId, Item)>> {
        let id = ItemId(id.0);
        let Some(thread) = db::thread_of(&self.db, id)? else {
            return Ok(None);
        };
        Ok(db::item(&self.db, id)?.map(|call| (thread, call)))
    }

    fn page_inside(&self, thread: ThreadId, call: &Item, before: i64) -> Sql<Page> {
        let running = self.streaming(thread);
        db::page_inside(&self.db, thread, call, before, self.page_size, running)
    }

    /// The texts of a thread that are not stored yet.
    fn streaming(&self, thread: ThreadId) -> &BTreeMap<ItemId, Item> {
        static NONE: BTreeMap<ItemId, Item> = BTreeMap::new();
        self.active.get(&thread).map_or(&NONE, |r| &r.streaming)
    }
}

/// As the only thing in a transcript.
fn alone(call: Item) -> Item {
    Item { turn: None, ..call }
}

fn live(call: &Item) -> Live {
    Live {
        activity: if call.status == Status::Running {
            Activity::Working
        } else {
            Activity::Resting
        },
        ..Live::default()
    }
}

impl Run {
    /// The change of the subagent `call`, if anybody has it open.
    fn inside(&mut self, c: &Core, call: ItemId) -> Option<&mut Change> {
        let id = ThreadId(call.0);
        c.is_open(id)
            .then(|| self.inside.entry(id).or_insert_with(|| run::change(id)))
    }

    /// Tells everybody who can see it what became of a stored item.
    pub(super) fn show(&mut self, c: &mut Core, parent: Option<ItemId>, item: Item) -> Sql<()> {
        if let Content::Tool(tool) = &item.content
            && c.db
                .prepare_cached(
                    "UPDATE items SET calls=coalesce(calls,0),line=coalesce(line,'')
                     WHERE id=?1 AND (?2 OR calls IS NOT NULL)",
                )?
                .execute(params![item.id.0, tool.kind == ToolKind::Agent])?
                > 0
        {
            c.touched_subagents.insert((self.row.id, item.id), true);
            let thread = self.row.id;
            if let Some(change) = self.inside(c, item.id) {
                change.live = Some(live(&item));
                if db::is_work(&c.db, item.id)? {
                    change.items.push(alone(item.clone()));
                } else {
                    change.turns.push(db::turn_inside(&c.db, thread, &item)?);
                    change.items.extend(db::asked(&c.db, &item)?);
                }
            }
        }
        self.look_at_output(c, &item)?;
        match parent {
            None => self.change.items.push(item),
            Some(call) => {
                c.touched_subagents.entry((self.row.id, call)).or_default();
                if let Some(change) = self.inside(c, call) {
                    change.items.push(item);
                }
            }
        }
        Ok(())
    }

    /// A new item in `call`. That makes it a subagent, whatever it was.
    pub(super) fn count(&self, c: &mut Core, call: ItemId, content: &Content) -> Sql<()> {
        let calls = i64::from(matches!(content, Content::Tool(_)));
        let changed =
            c.db.prepare_cached(
                "UPDATE items SET calls=min(coalesce(calls,0)+?2,4294967295),line=coalesce(line,''),work=NULL
                 WHERE id=?1 AND (?2>0 OR calls IS NULL OR work IS NOT NULL) AND content LIKE '{\"tool\":%'",
            )?
            .execute([call.0, calls])?;
        if changed > 0 {
            c.touched_subagents.insert((self.row.id, call), true);
        }
        Ok(())
    }

    pub(super) fn progress(&self, c: &mut Core, key: Key, calls: u32, line: String) -> Sql<()> {
        if let Some(&id) = self.keys.get(&key) {
            let changed =
                c.db.prepare_cached(
                    "UPDATE items SET calls=?2,line=?3 WHERE id=?1 AND (calls<>?2 OR line<>?3)",
                )?
                .execute(params![id.0, calls, line])?;
            if changed > 0 {
                c.touched_subagents.insert((self.row.id, id), true);
            }
        }
        Ok(())
    }

    /// An agent of its own, which `call` started. That is not listed for itself as long as it runs.
    pub(super) fn outside(&mut self, c: &mut Core, key: Key, call: Key, home: &Path) -> Sql<()> {
        if let Some(&call) = self.keys.get(&call)
            && db::end_work(&c.db, call)?
        {
            c.touched_subagents.insert((self.row.id, call), true);
        }
        let Some(&id) = self.keys.get(&key) else {
            return Ok(());
        };
        let Some(mut item) = db::item(&c.db, id)? else {
            return Ok(());
        };
        if let Content::Tool(tool) = &mut item.content
            && let Some(outside) = &mut tool.outside
        {
            outside.account = db::account_at(&c.db, &outside.engine, home)?;
        }
        self.persist(c, item, None)
    }

    /// The report of a subagent is the last text of its transcript, also when the agent sent it only with the call.
    pub(super) fn report(&mut self, c: &mut Core, call: ItemId, text: String) -> Sql<()> {
        let turn = Some(TurnId(call.0));
        let thread = self.row.id;
        let content = Content::Text(text);
        // Its last words are the report. After a call it can also be something that it said before.
        let said =
            c.db.prepare_cached(
                "SELECT content LIKE '{\"text\":%' OR EXISTS(
                    SELECT 1 FROM items WHERE thread=?1 AND parent=?2 AND content=?3)
                 FROM items WHERE thread=?1 AND parent=?2 ORDER BY id DESC LIMIT 1",
            )?
            .query_row(params![thread.0, call.0, db::json(&content)?], |r| r.get(0))
            .optional()?;
        if said == Some(true) || self.streaming.values().any(|i| i.turn == turn) {
            return Ok(());
        }
        let item = Item {
            id: ItemId(c.id()?),
            turn,
            at: c.now,
            ended: Some(c.now),
            status: Status::Done,
            content,
            parts: vec![],
        };
        self.hidden.insert(item.id, call);
        db::save_item(&c.db, thread, Some(call), None, &item)?;
        self.show(c, Some(call), item)
    }

    pub(super) fn removed(&mut self, c: &mut Core, key: Key) -> Sql<()> {
        let Some(id) = self.keys.remove(&key) else {
            return Ok(());
        };
        let thread = self.row.id;
        let parent = self.hidden.get(&id).copied();
        let mut gone = BTreeSet::from([id]);
        if self.hidden.values().any(|call| *call == id) {
            // What is inside is newer than the call.
            let inside: BTreeMap<_, _> = self.hidden.iter().map(|(i, call)| (*i, *call)).collect();
            for (item, call) in inside {
                if gone.contains(&call) {
                    gone.insert(item);
                }
            }
            self.keys.retain(|_, item| !gone.contains(item));
        }
        for &item in &gone {
            c.stop_following(item);
            c.let_go(item);
            self.streaming.remove(&item);
            self.hidden.remove(&item);
            let row =
                c.db.prepare_cached(
                    "DELETE FROM items WHERE id=?
                     RETURNING calls IS NOT NULL,content LIKE '{\"tool\":%',album IS NOT NULL",
                )?
                .query_row([item.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let (agent, call, album): (bool, bool, bool) = row.unwrap_or_default();
            if album {
                c.touched_albums.insert((thread, item));
            }
            if agent {
                c.touched_subagents.insert((thread, item), true);
            }
            if item == id
                && let Some(parent) = parent
            {
                c.db.prepare_cached(
                    "UPDATE items SET calls=max(calls-?,0),line='' WHERE id=? AND calls IS NOT NULL",
                )?
                .execute([i64::from(call), parent.0])?;
                c.touched_subagents.insert((thread, parent), true);
            }
        }
        match parent {
            None => self.change.removed.push(id),
            Some(call) => {
                if let Some(change) = self.inside(c, call) {
                    change.removed.push(id);
                }
            }
        }
        Ok(())
    }
}
