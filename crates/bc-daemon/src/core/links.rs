use super::*;
use crate::links::enrich::Enriched;
use crate::links::sync::ImportedLink;
use crate::links::url;

impl Core {
    pub(super) fn links_call(
        &mut self,
        token: Token,
        call: Call,
    ) -> Sql<Option<Result<Reply, CallError>>> {
        if db::off(&self.db)?.contains(&Feature::Links)
            && !matches!(call, Call::LinkSyncSettings | Call::ConfigureLinkSync(_))
        {
            return Ok(Some(Err(error(ErrorCode::Denied))));
        }
        let reply = match call {
            Call::Links => Ok(Reply::Links {
                list: db::links(&self.db)?,
                status: self.link_sync_status.clone(),
            }),
            Call::SaveLink {
                url: raw_url,
                title,
                note,
                source,
            } => self.save_link(&raw_url, title.as_deref(), note.as_deref(), source)?,
            Call::UpdateLink { id, note, archived } => {
                match db::update_link(&self.db, id, note.as_deref(), archived, self.now)? {
                    Some(saved) => {
                        self.out.push(Out::WriteLinkFile(saved.clone()));
                        self.broadcast_link(saved.clone())?;
                        Ok(Reply::Link(saved))
                    }
                    None => Err(error(ErrorCode::NotFound)),
                }
            }
            Call::DeleteLink { id } => {
                if db::delete_link(&self.db, id)? {
                    self.out.push(Out::RemoveLinkFile(id));
                    self.push(None, ServerMsg::LinkGone(id));
                    self.broadcast_inbox_count()?;
                    Ok(Reply::Done)
                } else {
                    Err(error(ErrorCode::NotFound))
                }
            }
            Call::AttachLink { id, thread } => {
                let Some(mut saved) = db::link(&self.db, id)? else {
                    return Ok(Some(Err(error(ErrorCode::NotFound))));
                };
                if let Some(thread) = thread
                    && db::record_link_thread(&self.db, id, thread, self.now)?
                    && let Some(updated) = db::link(&self.db, id)?
                {
                    saved = updated;
                    self.push(None, ServerMsg::Link(saved.clone()));
                }
                self.out.push(Out::AttachLink(token, saved));
                return Ok(None);
            }
            Call::LinkSyncSettings => Ok(Reply::LinkSyncSettings {
                config: db::link_sync(&self.db)?,
                status: self.link_sync_status.clone(),
            }),
            Call::ConfigureLinkSync(mut config) => {
                config.command = config.command.trim().to_owned();
                config.max_items = config.effective_max_items();
                db::set_link_sync(&self.db, &config)?;
                let interval = if !db::off(&self.db)?.contains(&Feature::Links)
                    && config.interval_minutes > 0
                {
                    Some(config.interval_minutes)
                } else {
                    None
                };
                self.out.push(Out::LinkSyncTimer(interval));
                Ok(Reply::Done)
            }
            Call::SyncLinks => {
                self.start_link_sync()?;
                Ok(Reply::Done)
            }
            _ => Err(error(ErrorCode::Internal)),
        };
        Ok(Some(reply))
    }

    fn save_link(
        &mut self,
        raw_url: &str,
        title: Option<&str>,
        note: Option<&str>,
        source: LinkSource,
    ) -> Sql<Result<Reply, CallError>> {
        let Some(norm) = url::normalize(raw_url) else {
            return Ok(Err(CallError {
                code: ErrorCode::Internal,
                message: "Enter a valid http:// or https:// URL.".into(),
            }));
        };
        let title = title.unwrap_or("").trim();
        let note = note.unwrap_or("").trim();
        let (saved, _inserted) = db::upsert_link(
            &self.db,
            &db::NewLink {
                url: &norm.url,
                canonical: &norm.canonical,
                source,
                title,
                author: "",
                body: "",
                expanded_urls: &[],
                note,
                enriched: false,
                at: self.now,
            },
        )?;
        self.out.push(Out::WriteLinkFile(saved.clone()));
        if !saved.enriched {
            self.out.push(Out::EnrichLink(saved.clone()));
        }
        self.broadcast_link(saved.clone())?;
        Ok(Ok(Reply::Link(saved)))
    }

    pub(super) fn start_link_sync(&mut self) -> Sql<()> {
        if self.link_sync_status.syncing || db::off(&self.db)?.contains(&Feature::Links) {
            return Ok(());
        }
        let config = db::link_sync(&self.db)?;
        self.link_sync_status.syncing = true;
        self.link_sync_status.last_error = None;
        self.send(
            self.windows(),
            ServerMsg::LinkSync(self.link_sync_status.clone()),
        );
        self.out.push(Out::SyncLinks(config));
        Ok(())
    }

    pub(super) fn links_synced(&mut self, result: Result<Vec<ImportedLink>, CallError>) -> Sql<()> {
        self.link_sync_status.syncing = false;
        self.link_sync_status.last_at = Some(self.now);
        match result {
            Ok(items) => {
                let mut added = 0u32;
                let mut enriched_budget = 10usize;
                for item in items {
                    let Some(norm) = url::normalize(&item.url) else {
                        continue;
                    };
                    let (saved, inserted) = db::upsert_link(
                        &self.db,
                        &db::NewLink {
                            url: &norm.url,
                            canonical: &norm.canonical,
                            source: LinkSource::Bookmarks,
                            title: &item.title,
                            author: &item.author,
                            body: &item.body,
                            expanded_urls: &item.expanded_urls,
                            note: &item.note,
                            enriched: !item.needs_enrich
                                && (!item.body.is_empty() || !item.title.is_empty()),
                            at: item.created_at.unwrap_or(self.now),
                        },
                    )?;
                    if inserted {
                        added = added.saturating_add(1);
                    }
                    self.out.push(Out::WriteLinkFile(saved.clone()));
                    if !saved.enriched && enriched_budget > 0 {
                        enriched_budget -= 1;
                        self.out.push(Out::EnrichLink(saved.clone()));
                    }
                    self.push(None, ServerMsg::Link(saved));
                }
                self.link_sync_status.last_added = added;
                self.link_sync_status.last_error = None;
                self.broadcast_inbox_count()?;
            }
            Err(error) => {
                self.link_sync_status.last_error = Some(error.message);
            }
        }
        self.send(
            self.windows(),
            ServerMsg::LinkSync(self.link_sync_status.clone()),
        );
        Ok(())
    }

    pub(super) fn link_enriched(&mut self, id: LinkId, enriched: Option<Enriched>) -> Sql<()> {
        let Some(enriched) = enriched else {
            return Ok(());
        };
        if let Some(saved) = db::apply_link_enrichment(
            &self.db,
            id,
            &enriched.title,
            &enriched.author,
            &enriched.body,
            &enriched.expanded_urls,
        )? {
            self.out.push(Out::WriteLinkFile(saved.clone()));
            self.push(None, ServerMsg::Link(saved));
        }
        Ok(())
    }

    pub(super) fn record_prompt_links(&mut self, thread: ThreadId, prompt: &Prompt) -> Sql<()> {
        for (_, number, _) in link_marks(&prompt.text) {
            if let Ok(raw) = i64::try_from(number) {
                let id = LinkId(raw);
                if db::record_link_thread(&self.db, id, thread, self.now)?
                    && let Some(saved) = db::link(&self.db, id)?
                {
                    self.push(None, ServerMsg::Link(saved));
                }
            }
        }
        Ok(())
    }

    fn broadcast_link(&mut self, saved: SavedLink) -> Sql<()> {
        self.push(None, ServerMsg::Link(saved));
        self.broadcast_inbox_count()
    }

    fn broadcast_inbox_count(&mut self) -> Sql<()> {
        let count = db::links_inbox_count(&self.db)?;
        self.push(None, ServerMsg::LinksInbox(count));
        Ok(())
    }
}
