use super::*;
use crate::links::enrich::Enriched;
use crate::links::sync::ImportedLink;
use crate::links::triage::{TriageJob, TriageOutcome};
use crate::links::url;
use std::collections::BTreeSet;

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
                project,
            } => self.save_link(&raw_url, title.as_deref(), note.as_deref(), source, project)?,
            Call::UpdateLink {
                id,
                note,
                archived,
                project,
                clear_project,
                noise,
            } => {
                let prev = db::link(&self.db, id)?;
                match db::update_link(
                    &self.db,
                    id,
                    db::LinkPatch {
                        note: note.as_deref(),
                        archived,
                        project,
                        clear_project,
                        noise,
                    },
                    self.now,
                )? {
                    Some(saved) => {
                        self.out.push(Out::WriteLinkFile(saved.clone()));
                        if let Some(old_proj) = prev.and_then(|p| p.project)
                            && Some(old_proj) != saved.project
                        {
                            self.maybe_mirror_project(old_proj)?;
                        }
                        if let Some(proj) = saved.project {
                            self.maybe_mirror_project(proj)?;
                        }
                        self.broadcast_link(saved.clone())?;
                        Ok(Reply::Link(saved))
                    }
                    None => Err(error(ErrorCode::NotFound)),
                }
            }
            Call::DeleteLink { id } => {
                let prev_project = db::link(&self.db, id)?.and_then(|l| l.project);
                if db::delete_link(&self.db, id)? {
                    self.out.push(Out::RemoveLinkFile(id));
                    if let Some(proj) = prev_project {
                        self.maybe_mirror_project(proj)?;
                    }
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
                let prev = db::link_sync(&self.db)?;
                config.command = config.command.trim().to_owned();
                config.triage_model = config.triage_model.trim().to_owned();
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
                if config.mirror_to_project && !prev.mirror_to_project {
                    self.mirror_all_projects()?;
                }
                Ok(Reply::Done)
            }
            Call::SyncLinks => {
                self.start_link_sync()?;
                Ok(Reply::Done)
            }
            Call::TriageLink { id } => {
                self.trigger_triage(id)?;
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
        project: Option<ProjectId>,
    ) -> Sql<Result<Reply, CallError>> {
        let Some(norm) = url::normalize(raw_url) else {
            return Ok(Err(CallError {
                code: ErrorCode::Internal,
                message: "Enter a valid http:// or https:// URL.".into(),
            }));
        };
        let config = db::link_sync(&self.db)?;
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
                project,
                enriched: false,
                at: self.now,
            },
        )?;
        self.out.push(Out::WriteLinkFile(saved.clone()));
        if let Some(proj) = saved.project {
            self.maybe_mirror_project(proj)?;
        }
        let needs_enrich = !saved.enriched || (config.save_content && !saved.content_saved);
        if needs_enrich {
            self.out.push(Out::EnrichLink {
                link: saved.clone(),
                save_content: config.save_content,
                force_triage: false,
            });
        } else {
            self.maybe_triage(&saved, false)?;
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
        let config = db::link_sync(&self.db)?;
        match result {
            Ok(items) => {
                let mut added = 0u32;
                let mut enriched_budget = 10usize;
                let mut triage_budget = 10usize;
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
                            project: None,
                            enriched: !item.needs_enrich
                                && (!item.body.is_empty() || !item.title.is_empty()),
                            at: item.created_at.unwrap_or(self.now),
                        },
                    )?;
                    if inserted {
                        added = added.saturating_add(1);
                    }
                    self.out.push(Out::WriteLinkFile(saved.clone()));
                    let needs_enrich =
                        !saved.enriched || (config.save_content && !saved.content_saved);
                    if needs_enrich && enriched_budget > 0 {
                        enriched_budget -= 1;
                        self.out.push(Out::EnrichLink {
                            link: saved.clone(),
                            save_content: config.save_content,
                            force_triage: false,
                        });
                    } else if !saved.triaged
                        && !saved.archived
                        && triage_budget > 0
                        && self.maybe_triage(&saved, false)?
                    {
                        triage_budget -= 1;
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

    pub(super) fn link_enriched(
        &mut self,
        id: LinkId,
        enriched: Option<Enriched>,
        content_saved: bool,
        force_triage: bool,
    ) -> Sql<()> {
        let saved = if let Some(enriched) = enriched {
            db::apply_link_enrichment(
                &self.db,
                id,
                &enriched.title,
                &enriched.author,
                &enriched.body,
                &enriched.expanded_urls,
                content_saved,
            )?
        } else {
            db::link(&self.db, id)?
        };
        if let Some(saved) = saved {
            self.out.push(Out::WriteLinkFile(saved.clone()));
            if let Some(proj) = saved.project {
                self.maybe_mirror_project(proj)?;
            }
            self.push(None, ServerMsg::Link(saved.clone()));
            self.maybe_triage(&saved, force_triage)?;
        }
        Ok(())
    }

    pub(super) fn link_triaged(&mut self, id: LinkId, outcome: Option<TriageOutcome>) -> Sql<()> {
        self.link_sync_status.triaging = self.link_sync_status.triaging.saturating_sub(1);
        self.send(
            self.windows(),
            ServerMsg::LinkSync(self.link_sync_status.clone()),
        );
        let Some(outcome) = outcome else {
            return Ok(());
        };
        if let Some(saved) = db::apply_link_triage(
            &self.db,
            id,
            &outcome.summary,
            outcome.project,
            outcome.noise,
            &outcome.noise_reason,
        )? {
            self.out.push(Out::WriteLinkFile(saved.clone()));
            if let Some(proj) = saved.project {
                self.maybe_mirror_project(proj)?;
            }
            self.push(None, ServerMsg::Link(saved));
        }
        Ok(())
    }

    fn trigger_triage(&mut self, id: Option<LinkId>) -> Sql<()> {
        let config = db::link_sync(&self.db)?;
        if let Some(id) = id {
            let Some(saved) = db::link(&self.db, id)? else {
                return Ok(());
            };
            self.out.push(Out::EnrichLink {
                link: saved,
                save_content: config.save_content,
                force_triage: true,
            });
            return Ok(());
        }
        let mut enrich_budget = 10usize;
        let mut triage_budget = 20usize;
        for saved in db::links(&self.db)? {
            if saved.archived {
                continue;
            }
            let needs_enrich = !saved.enriched
                || (config.save_content && !saved.content_saved)
                || (url::x_status_id(&saved.url).is_some() && saved.expanded_urls.is_empty());
            if needs_enrich && enrich_budget > 0 {
                enrich_budget -= 1;
                self.out.push(Out::EnrichLink {
                    link: saved,
                    save_content: config.save_content,
                    force_triage: true,
                });
            } else if !saved.triaged && triage_budget > 0 && self.maybe_triage(&saved, true)? {
                triage_budget -= 1;
            }
        }
        Ok(())
    }

    fn maybe_triage(&mut self, saved: &SavedLink, force: bool) -> Sql<bool> {
        if db::off(&self.db)?.contains(&Feature::Links) || saved.archived {
            return Ok(false);
        }
        let config = db::link_sync(&self.db)?;
        let Some(account_id) = config.triage_account else {
            return Ok(false);
        };
        if !force && (!config.triage_auto || saved.triaged) {
            return Ok(false);
        }
        let Some(account) = db::account(&self.db, account_id)? else {
            return Ok(false);
        };
        if !account.present {
            return Ok(false);
        }
        let model = if !config.triage_model.trim().is_empty() {
            Some(config.triage_model.trim().to_owned())
        } else {
            account.default_model_id().map(str::to_owned)
        };
        let projects: Vec<(ProjectId, String)> = db::projects(&self.db, None)?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        self.link_sync_status.triaging = self.link_sync_status.triaging.saturating_add(1);
        self.send(
            self.windows(),
            ServerMsg::LinkSync(self.link_sync_status.clone()),
        );
        self.out.push(Out::TriageLink(TriageJob {
            link: saved.clone(),
            engine: account.engine,
            home: account.home,
            model,
            projects,
        }));
        Ok(true)
    }

    fn maybe_mirror_project(&mut self, project_id: ProjectId) -> Sql<()> {
        if !db::link_sync(&self.db)?.mirror_to_project {
            return Ok(());
        }
        let Some(project) = db::projects(&self.db, Some(project_id))?.into_iter().next() else {
            return Ok(());
        };
        let links = db::links_for_project(&self.db, project_id)?;
        self.out.push(Out::SyncProjectMirror {
            project_name: project.name,
            project_path: project.path,
            links,
        });
        Ok(())
    }

    fn mirror_all_projects(&mut self) -> Sql<()> {
        let mut seen = BTreeSet::new();
        for link in db::links(&self.db)? {
            if let Some(proj) = link.project {
                seen.insert(proj);
            }
        }
        for proj in seen {
            self.maybe_mirror_project(proj)?;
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
