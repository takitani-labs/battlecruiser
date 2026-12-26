//! What the calls printed that ran on or still run. Their programs write it into files.

use super::*;
use crate::output::{Tail, last_line};
use rusqlite::Error::FromSqlConversionFailure;

/// It always shows what became of its output, also when the agent says nothing about that.
pub(super) fn with_output(parts: &mut Vec<Part>) {
    if parts.iter().all(|part| part.format != Format::Output) {
        parts.push(Part {
            format: Format::Output,
            before: 0,
            bytes: 0,
            total: 0,
            file: None,
            picture: None,
        });
    }
}

fn lost(text: String) -> CallError {
    CallError {
        code: ErrorCode::NotFound,
        message: text,
    }
}

impl Core {
    /// What programs left that are gone, those of one thread or all.
    pub(super) fn keep_what_is_left(&mut self, thread: Option<ThreadId>) -> Sql<()> {
        for item in db::unkept(&self.db, thread)? {
            match db::item(&self.db, item) {
                Ok(Some(item)) if item.status == Status::Running => self.hold(&item),
                Ok(Some(item)) => self.keep_output(&item)?,
                Ok(None) => {}
                Err(FromSqlConversionFailure(..)) => log!("Could not read a stored call"),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn hold(&mut self, item: &Item) {
        let file = item.prints().and_then(|(_, part)| part.file.as_ref());
        if let Some(file) = file.filter(|file| self.held.get(&item.id) != Some(file)) {
            self.held.insert(item.id, file.clone());
            self.out.push(Out::Hold(item.id, file.clone()));
        }
    }

    pub(super) fn let_go(&mut self, item: ItemId) {
        if self.held.remove(&item).is_some() {
            self.out.push(Out::LetGo(item));
        }
    }

    /// The agent may name no file any more, and give less than there is in the one that its program wrote.
    fn keep_output(&mut self, item: &Item) -> Sql<()> {
        if self.reading.contains_key(&item.id) || !db::is_unkept(&self.db, item.id)? {
            return Ok(());
        }
        let named = item.in_file().and_then(|(_, part)| part.file.as_ref());
        if let Some(file) = named.or(self.held.get(&item.id)).cloned() {
            self.reading.insert(item.id, file.clone());
            self.out.push(Out::Read(item.id, file));
        } else {
            db::found(&self.db, item.id)?;
        }
        Ok(())
    }

    /// The end of the file, or nothing when it could not be read.
    pub(super) fn has_read(&mut self, id: ItemId, tail: Option<Tail>) -> Sql<()> {
        let file = self.reading.remove(&id);
        if let Some((thread, parent)) = db::place_of(&self.db, id)? {
            match self.edit(thread, |r, c| r.keep_tail(c, id, parent, file, tail)) {
                Err(FromSqlConversionFailure(..)) => log!("Could not read a stored conversation"),
                other => other?,
            }
        }
        if !self.reading.contains_key(&id) {
            self.let_go(id);
        }
        Ok(())
    }

    pub(super) fn follow(&mut self, client: Client, of: Follow) -> Sql<()> {
        let item = db::item(&self.db, of.item)?;
        if let Some(item) = item.filter(|item| item.status == Status::Running) {
            let follows = &mut self.clients.entry(client).or_default().follows;
            follows.insert(of, None);
            self.show_output(&item);
        }
        Ok(())
    }

    pub(super) fn unfollow(&mut self, client: Client, of: Follow) {
        let state = self.clients.get_mut(&client);
        if state.is_some_and(|c| c.follows.remove(&of).is_some()) {
            self.out.push(Out::Unfollow(client, of));
        }
    }

    /// Brings what the program of a running call prints to who follows it, from the file that it writes now.
    fn show_output(&mut self, item: &Item) {
        let Some(file) = item.prints().and_then(|(_, part)| part.file.as_ref()) else {
            return;
        };
        for (client, state) in &mut self.clients {
            for (of, from) in &mut state.follows {
                if of.item == item.id && from.as_ref() != Some(file) {
                    *from = Some(file.clone());
                    self.out.push(Out::Follow(*client, *of, file.clone()));
                }
            }
        }
    }

    pub(super) fn stop_following(&mut self, item: ItemId) {
        for (client, state) in &mut self.clients {
            for (of, _) in state.follows.extract_if(|of, _| of.item == item) {
                self.out.push(Out::Unfollow(*client, of));
            }
        }
    }

    pub(super) fn printed(&mut self, client: Client, news: Printed) {
        let state = self.clients.get(&client);
        if state.is_some_and(|c| c.follows.contains_key(&news.of)) {
            self.send(vec![client], ServerMsg::Printed(news));
        }
    }

    /// Why there is nothing kept of a part.
    pub(super) fn no_body(&self, item: ItemId, part: u32) -> Sql<CallError> {
        let item = db::item(&self.db, item)?;
        let found = item.as_ref().and_then(|i| i.parts.get(part as usize));
        let (Some(item), Some(part)) = (&item, found) else {
            return Ok(error(ErrorCode::NotFound));
        };
        let is_over = item.status != Status::Running;
        Ok(lost(match &part.file {
            None if is_over => "The agent gave no output.".into(),
            None => "The agent gives no output while this runs.".into(),
            Some(file) if db::is_unkept(&self.db, item.id)? => {
                format!("The output is still only in {file}")
            }
            Some(file) => format!("The output is lost. It was in {file}"),
        }))
    }
}

impl Run {
    pub(super) fn left_running(&mut self, c: &mut Core, key: Key, sort: &Sort) -> Sql<()> {
        let Some(&id) = self.keys.get(&key) else {
            return Ok(());
        };
        let Some(mut item) = db::item(&c.db, id)? else {
            return Ok(());
        };
        db::set_work(&c.db, id, sort)?;
        with_output(&mut item.parts);
        self.persist(c, item, None)
    }

    /// After every change of a stored call.
    pub(super) fn look_at_output(&self, c: &mut Core, item: &Item) -> Sql<()> {
        if item.status == Status::Running {
            c.hold(item);
            c.show_output(item);
            return Ok(());
        }
        c.stop_following(item.id);
        // The programs of an agent that leaves can still print.
        if self.process == Process::Leaving {
            return Ok(());
        }
        c.keep_output(item)
    }

    fn keep_tail(
        &mut self,
        c: &mut Core,
        id: ItemId,
        parent: Option<ItemId>,
        file: Option<String>,
        tail: Option<Tail>,
    ) -> Sql<()> {
        let Some(mut item) = db::item(&c.db, id)? else {
            return Ok(());
        };
        // The agent has named another one meanwhile.
        if item.in_file().is_some_and(|(_, part)| part.file != file) {
            return c.keep_output(&item);
        }
        if !db::found(&c.db, id)? {
            return Ok(());
        }
        let mut parts = (0..).zip(&mut item.parts);
        let part = parts.find(|(_, p)| p.format == Format::Output);
        let is_more = |part: &Part, tail: &Tail| {
            let all = tail.text.trim_end().len() as u64;
            part.bytes == 0 || tail.before > 0 || all > part.bytes
        };
        if let Some(tail) = tail
            && let Some((index, part)) = part
            && is_more(part, &tail)
        {
            part.file = part.file.take().filter(|_| !tail.gone);
            part.before = tail.before;
            part.bytes = tail.text.len() as u64;
            part.total = part.before.saturating_add(part.bytes);
            db::save_body(&c.db, id, index, &tail.text)?;
            db::set_line(&c.db, id, &last_line(&tail.text))?;
            db::save_item(&c.db, self.row.id, parent, None, &item)?;
        }
        self.show(c, parent, item)
    }
}
