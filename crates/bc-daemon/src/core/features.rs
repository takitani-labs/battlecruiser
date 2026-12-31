use super::*;

fn on_phone(feature: Feature) -> bool {
    matches!(
        feature,
        Feature::Dictation | Feature::QuickReplies | Feature::NextPrompt | Feature::Links
    )
}

impl Core {
    pub(super) fn switch(
        &mut self,
        feature: Feature,
        on: bool,
        stop: bool,
    ) -> Sql<Result<Reply, CallError>> {
        if feature == Feature::Terminal
            && !on
            && self.active.values().any(|r| r.live.interactive.is_some())
        {
            return Ok(Err(CallError {
                code: ErrorCode::Denied,
                message: "Return all interactive agents to Native before turning off Terminal."
                    .into(),
            }));
        }
        if feature == Feature::Terminal
            && !on
            && !stop
            && self.open_shells > 0
            && !db::off(&self.db)?.contains(&feature)
        {
            let message = match self.open_shells {
                1 => "1 thread has an open shell, which would end with all that runs in it.".into(),
                n => format!(
                    "{n} threads have open shells, which would end with all that runs in them."
                ),
            };
            return Ok(Err(CallError {
                code: ErrorCode::Busy,
                message,
            }));
        }
        let sql = if on {
            "DELETE FROM off WHERE name=?"
        } else {
            "INSERT INTO off(name) VALUES(?) ON CONFLICT DO NOTHING"
        };
        if self.db.execute(sql, [db::json(&feature)?])? != 0 {
            self.turned(feature, on)?;
            self.send(self.windows(), ServerMsg::Off(db::off(&self.db)?));
            if on_phone(feature) {
                let phones = self.clients.iter();
                let phones = phones.filter(|(_, c)| c.watching && c.phone.is_some());
                let phones = phones.map(|(id, _)| *id).collect();
                self.send(phones, ServerMsg::Off(self.off_for_phones()?));
            }
        }
        Ok(Ok(Reply::Done))
    }

    fn turned(&mut self, feature: Feature, on: bool) -> Sql<()> {
        match feature {
            Feature::Releases => self.out.push(Out::Releases(on)),
            Feature::Terminal => self.out.push(Out::Terminal(on)),
            Feature::Phone if !on => {
                self.allow_phones(false)?;
                self.tell_of_phones()?;
            }
            Feature::Dictation if !on => {
                for client in self.clients.values_mut() {
                    client.listening = None;
                }
                self.out.push(Out::LeaveMicrophone);
            }
            Feature::BrowserTabs if !on => self.out.push(Out::LeaveBrowser),
            Feature::Links => {
                if on {
                    let sync = db::link_sync(&self.db)?;
                    if sync.interval_minutes > 0 {
                        self.out
                            .push(Out::LinkSyncTimer(Some(sync.interval_minutes)));
                    }
                } else {
                    self.link_sync_status.syncing = false;
                    self.out.push(Out::StopLinkSync);
                }
            }
            Feature::AutoName | Feature::Highlights | Feature::NextPrompt if !on => {
                if feature == Feature::NextPrompt {
                    self.pending_suggestions.clear();
                    self.db.execute("UPDATE threads SET suggestion_turn=NULL,suggestion_text=NULL WHERE suggestion_turn IS NOT NULL", [])?;
                    let mut changed = Vec::new();
                    for r in self.active.values_mut() {
                        if r.row.suggestion.take().is_some() {
                            changed.push(r.row.clone());
                        }
                    }
                    for row in changed {
                        self.push(None, ServerMsg::Thread(row));
                    }
                }
                let off = db::off(&self.db)?;
                if off.contains(&Feature::AutoName)
                    && off.contains(&Feature::Highlights)
                    && off.contains(&Feature::NextPrompt)
                {
                    self.out.push(Out::StopBriefs);
                }
            }
            Feature::Subagents
            | Feature::Background
            | Feature::Agents
            | Feature::Changes
            | Feature::File
            | Feature::HtmlInBrowser
            | Feature::Pictures
            | Feature::Prompts
            | Feature::Continue
            | Feature::Machines
            | Feature::Worktree
            | Feature::Phone
            | Feature::Dictation
            | Feature::Translate
            | Feature::BrowserTabs
            | Feature::HidePrivateTabs
            | Feature::AutoName
            | Feature::Highlights
            | Feature::QuickReplies
            | Feature::NextPrompt
            | Feature::Resume => {}
        }
        Ok(())
    }

    /// The others are for windows only.
    pub(super) fn off_for_phones(&self) -> Sql<BTreeSet<Feature>> {
        let mut off = db::off(&self.db)?;
        off.retain(|feature| on_phone(*feature));
        Ok(off)
    }
}
