use super::*;
use crate::output::{PART, last_line};
use bc_engine::NewPart;

/// An output without a text is in its file, or nobody said what became of it.
fn parts(new: Vec<NewPart>, status: Status) -> (Vec<Part>, Vec<Option<String>>) {
    new.into_iter()
        .map(|mut p| {
            let is_open = p.file.is_some() || status == Status::Stopped;
            let is_unsaid = p.format == Format::Output && p.text.is_empty() && is_open;
            let total = p.total.unwrap_or_default().max(p.text.len() as u64);
            p.text.truncate(p.text.floor_char_boundary(PART));
            (
                Part {
                    format: p.format,
                    before: 0,
                    bytes: p.text.len() as u64,
                    total: if is_unsaid { 0 } else { total },
                    file: p.file,
                    picture: p.picture.map(albums::look),
                },
                (!is_unsaid).then_some(p.text),
            )
        })
        .unzip()
}

/// What a subagent that is done came back with.
fn report(item: &Item, new: Option<&[NewPart]>) -> Option<String> {
    let Content::Tool(tool) = &item.content else {
        return None;
    };
    let [_, .., report] = new? else { return None };
    (tool.kind == ToolKind::Agent
        && item.status == Status::Done
        && report.format == Format::Markdown)
        .then(|| report.text.clone())
}

impl Run {
    fn new_item(&self, c: &mut Core, status: Status, content: Content) -> Sql<Item> {
        Ok(Item {
            id: ItemId(c.id()?),
            turn: self.turn.as_ref().map(|t| t.id),
            at: c.now,
            ended: (status != Status::Running).then_some(c.now),
            status,
            content,
            parts: vec![],
        })
    }

    pub(super) fn insert(
        &mut self,
        c: &mut Core,
        content: Content,
        request: Option<RequestId>,
    ) -> Sql<()> {
        let item = self.new_item(c, Status::Done, content)?;
        db::save_item(&c.db, self.row.id, None, request, &item)?;
        c.list_pictures(self.row.id, None, &item)?;
        self.change.items.push(item);
        Ok(())
    }

    pub(super) fn item(
        &mut self,
        c: &mut Core,
        key: Key,
        parent: Option<Key>,
        status: Status,
        content: Content,
        new: Option<Vec<NewPart>>,
    ) -> Sql<()> {
        let mut item = if let Some(&id) = self.keys.get(&key) {
            let old = match self.streaming.remove(&id) {
                Some(i) => Some(i),
                None => db::item(&c.db, id)?,
            };
            let Some(mut i) = old else { return Ok(()) };
            i.ended = (status != Status::Running).then_some(c.now);
            i.status = status;
            let before = std::mem::replace(&mut i.content, content);
            if let (Content::Tool(before), Content::Tool(tool)) = (before, &mut i.content)
                && let (Some(before), Some(outside)) = (before.outside, &mut tool.outside)
            {
                outside.account = before.account;
            }
            i
        } else {
            let mut i = self.new_item(c, status, content)?;
            if let Some(k) = parent {
                let Some(&parent_id) = self.keys.get(&k) else {
                    return Ok(());
                };
                self.hidden.insert(i.id, parent_id);
                i.turn = Some(TurnId(parent_id.0));
                self.count(c, parent_id, &i.content)?;
            }
            self.keys.insert(key, i.id);
            i
        };
        if let Content::Tool(tool) = &item.content
            && (tool.kind, item.status) == (ToolKind::Edit, Status::Done)
            && !self.hidden.contains_key(&item.id)
        {
            self.has_edited(c, tool)?;
        }
        if item.status == Status::Running
            && matches!(item.content, Content::Text(_) | Content::Thinking(_))
        {
            self.streaming.insert(item.id, item.clone());
            let parent = self.hidden.get(&item.id).copied();
            self.show(c, parent, item)?;
        } else {
            let id = item.id;
            let report = report(&item, new.as_deref());
            let is_work = db::is_work(&c.db, id)?;
            let bodies = new.map(|new| {
                let (meta, bodies) = parts(new, status);
                item.parts = meta;
                if is_work {
                    outputs::with_output(&mut item.parts);
                }
                bodies
            });
            self.persist(c, item, bodies)?;
            if let Some(text) = report {
                self.report(c, id, text)?;
            }
        }
        Ok(())
    }

    pub(super) fn persist(
        &mut self,
        c: &mut Core,
        item: Item,
        bodies: Option<Vec<Option<String>>>,
    ) -> Sql<()> {
        let parent = self.hidden.get(&item.id).copied();
        db::save_item(&c.db, self.row.id, parent, None, &item)?;
        if bodies.is_some() || matches!(&item.content, Content::User(p) if !p.pictures.is_empty()) {
            c.list_pictures(self.row.id, parent, &item)?;
        }
        if let Some(bodies) = bodies {
            db::save_bodies(&c.db, item.id, &bodies, item.in_file().is_some())?;
            let mut parts = item.parts.iter().zip(&bodies);
            if let Some((_, Some(text))) = parts.find(|(p, _)| p.format == Format::Output) {
                db::set_line(&c.db, item.id, &last_line(text))?;
            }
        }
        self.show(c, parent, item)
    }

    pub(super) fn append(&mut self, c: &mut Core, key: Key, text: String) {
        let Some(&item) = self.keys.get(&key) else {
            return;
        };
        let Some(i) = self.streaming.get_mut(&item) else {
            return;
        };
        let (Content::Text(current) | Content::Thinking(current)) = &mut i.content else {
            return;
        };
        let at = current.len() as u64;
        current.push_str(&text);
        let mut thread = self.row.id;
        if let Some(call) = self.hidden.get(&item) {
            c.touched_subagents.entry((thread, *call)).or_default();
            thread = ThreadId(call.0);
        }
        c.push(
            Some(thread),
            ServerMsg::Append(Append {
                thread,
                item,
                at,
                text,
            }),
        );
    }

    pub(super) fn stop_items(&mut self, c: &mut Core) -> Sql<()> {
        for (_, mut item) in std::mem::take(&mut self.streaming) {
            item.status = Status::Stopped;
            item.ended = Some(c.now);
            self.persist(c, item, None)?;
        }
        let id = self.row.id;
        let running =
            c.db.prepare_cached(
                "SELECT id,parent FROM items WHERE thread=? AND ended IS NULL
                 AND (NOT json_valid(content) OR content->>'$.tool.outside.thread' IS NULL)",
            )?
            .query_map([id.0], |r| {
                let parent = r.get::<_, Option<i64>>(1)?;
                Ok((ItemId(r.get(0)?), parent.map(ItemId)))
            })?
            .collect::<Sql<Vec<_>>>()?;
        c.db.prepare_cached(
            "UPDATE items SET status=?,ended=? WHERE thread=? AND ended IS NULL
             AND (NOT json_valid(content) OR content->>'$.tool.outside.thread' IS NULL)",
        )?
        .execute(params![db::json(&Status::Stopped)?, c.now, id.0])?;
        for (id, parent) in running {
            if let Some(i) = db::item(&c.db, id)? {
                self.show(c, parent, i)?;
            }
        }
        Ok(())
    }
}
