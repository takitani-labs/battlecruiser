use super::*;
use bc_engine::NewPicture;

/// What the core sees was kept already.
pub(super) fn look(new: NewPicture) -> Look {
    match new {
        NewPicture::Kept(look) => look,
        NewPicture::Sent { .. } | NewPicture::Named(_) => Look {
            kept: Err("The picture was not kept.".into()),
            file: None,
            original: None,
        },
    }
}

impl Core {
    /// Puts the pictures of a stored item into the list of its thread, or takes it out.
    pub(super) fn list_pictures(
        &mut self,
        thread: ThreadId,
        subagent: Option<ItemId>,
        item: &Item,
    ) -> Sql<()> {
        let (tool, looks): (_, Vec<Look>) = match &item.content {
            Content::User(prompt) => (None, prompt.pictures.iter().map(|p| (*p).into()).collect()),
            Content::Tool(tool) => {
                let looks = item.parts.iter().filter_map(|part| part.picture.clone());
                (Some(tool), looks.collect())
            }
            _ => return Ok(()),
        };
        let album = match looks.is_empty() {
            true => None,
            false => Some(Album {
                item: item.id,
                subagent,
                at: item.at,
                call: tool.map(|tool| tool.label.clone()),
                tool: tool.map(|tool| tool.name.clone()),
                turn: db::heading(&self.db, thread, item.id)?,
                looks,
            }),
        };
        if db::save_album(&self.db, item.id, album.as_ref())? {
            self.touched_albums.insert((thread, item.id));
        }
        Ok(())
    }

    /// Brings what became different in the lists of pictures to the windows that have the thread open.
    pub(super) fn publish_albums(&mut self) -> Sql<()> {
        let mut news: BTreeMap<ThreadId, Albums> = BTreeMap::new();
        for (thread, item) in std::mem::take(&mut self.touched_albums) {
            if !self.is_open(thread) {
                continue;
            }
            let news = news.entry(thread).or_insert_with(|| Albums {
                thread,
                changed: vec![],
                removed: vec![],
            });
            match db::album(&self.db, item)? {
                Some(album) => news.changed.push(album),
                None => news.removed.push(item),
            }
        }
        for (thread, news) in news {
            self.send(self.windows_on(thread), ServerMsg::Albums(news));
        }
        Ok(())
    }
}
