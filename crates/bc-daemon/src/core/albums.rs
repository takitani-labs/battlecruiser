use super::*;
use bc_engine::{NewPicture, system::native};

const MISSING: &str = "The picture was not kept.";

/// What the core sees was kept already.
pub(super) fn look(new: NewPicture) -> Look {
    match new {
        NewPicture::Kept(look) => look,
        NewPicture::Sent { .. } | NewPicture::Named(_) => Look {
            kept: Err(MISSING.into()),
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

// Older terminal sessions stored a placeholder before the daemon could keep the embedded image.
fn missing(look: &Look) -> bool {
    look.kept.as_ref().is_err_and(|error| error == MISSING)
}

type Read = (String, String);

pub struct Recovery {
    thread: ThreadId,
    home: PathBuf,
    cwd: PathBuf,
    session: String,
    wanted: HashMap<Read, Vec<ItemId>>,
}

impl Recovery {
    pub fn run(self, pictures: &crate::pictures::Pictures) -> Input {
        let mut found: HashMap<Read, Option<Look>> = HashMap::new();
        let result = bc_engine_claude::Claude::saved_records(
            &self.home,
            &self.cwd,
            &self.session,
            |event| {
                let Event::Item {
                    parent: None,
                    content: Content::Tool(tool),
                    parts: Some(parts),
                    ..
                } = event
                else {
                    return;
                };
                let key = (tool.label, tool.detail);
                if tool.name != "Read" || !self.wanted.contains_key(&key) {
                    return;
                }
                for picture in parts.into_iter().filter_map(|p| p.picture) {
                    // Never re-read a path named by an old tool call. It may have changed.
                    if let NewPicture::Sent { .. } = picture {
                        let look = pictures.look(picture);
                        found
                            .entry(key.clone())
                            .and_modify(|previous| {
                                if previous.as_ref() != Some(&look) {
                                    *previous = None;
                                }
                            })
                            .or_insert(Some(look));
                    }
                }
            },
        );
        let mut kept = vec![];
        if result.is_ok() {
            for (key, ids) in self.wanted {
                if let Some(Some(look)) = found.remove(&key)
                    && look.kept.is_ok()
                {
                    kept.extend(ids.into_iter().map(|id| (id, look.clone())));
                }
            }
        }
        Input::Recovered(self.thread, kept)
    }
}

impl Core {
    pub(super) fn recover_pictures(&mut self, thread: ThreadId, albums: &[Album]) -> Sql<()> {
        if self.checked_pictures.contains(&thread) {
            return Ok(());
        }
        let mut candidates = albums
            .iter()
            .filter(|a| {
                a.subagent.is_none()
                    && a.tool.as_deref() == Some("Read")
                    && matches!(a.looks.as_slice(), [look] if missing(look))
            })
            .peekable();
        if candidates.peek().is_none() {
            return Ok(());
        }
        let Some((account, home, cwd, session)) = self
            .db
            .prepare_cached(
                "SELECT s.account, a.home, t.cwd, s.session FROM sessions s
             JOIN accounts a ON a.id=s.account JOIN threads t ON t.id=s.thread
             WHERE s.thread=? AND s.engine='claude' AND s.copy_of IS NULL",
            )?
            .query_row([thread.0], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get(3)?,
                ))
            })
            .optional()?
        else {
            return Ok(());
        };
        let mut item = self.db.prepare_cached(
            "SELECT i.content FROM items i JOIN turns t ON t.id=i.turn
             WHERE i.id=? AND i.thread=? AND i.parent IS NULL AND t.account=?",
        )?;
        let mut wanted = HashMap::<Read, Vec<ItemId>>::new();
        for album in candidates {
            let content = item
                .query_row(params![album.item.0, thread.0, account], |r| db::read(r, 0))
                .optional()?;
            if let Some(Content::Tool(tool)) = content {
                wanted
                    .entry((tool.label, tool.detail))
                    .or_default()
                    .push(album.item);
            }
        }
        if !wanted.is_empty() {
            self.checked_pictures.insert(thread);
            self.out.push(Out::RecoverPictures(Box::new(Recovery {
                thread,
                home: native(&home),
                cwd: native(&cwd),
                session,
                wanted,
            })));
        }
        Ok(())
    }

    pub(super) fn recovered(&mut self, thread: ThreadId, pictures: Vec<(ItemId, Look)>) -> Sql<()> {
        if pictures.is_empty() || db::cwd(&self.db, thread)?.is_none() {
            return Ok(());
        }
        self.edit(thread, |r, c| {
            for (id, look) in pictures {
                if db::place_of(&c.db, id)? != Some((thread, None)) {
                    continue;
                }
                let Some(mut item) = db::item(&c.db, id)? else {
                    continue;
                };
                let mut looks = item.parts.iter_mut().filter_map(|p| p.picture.as_mut());
                if let Some(old) = looks.next()
                    && missing(old)
                    && looks.next().is_none()
                {
                    *old = look;
                    db::save_item(&c.db, thread, None, None, &item)?;
                    c.list_pictures(thread, None, &item)?;
                    r.change.items.push(item);
                }
            }
            Ok(())
        })
    }
}
