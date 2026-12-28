use super::*;

impl Core {
    pub(super) fn switch(
        &mut self,
        feature: Feature,
        on: bool,
        stop: bool,
    ) -> Sql<Result<Reply, CallError>> {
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
            if feature == Feature::Dictation {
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
            Feature::Terminal => self.out.push(Out::Terminal(on)),
            Feature::Phone if !on => {
                self.allow_phones(false)?;
                self.tell_of_phones()?;
            }
            Feature::Dictation if !on => self.out.push(Out::LeaveMicrophone),
            Feature::BrowserTabs if !on => self.out.push(Out::LeaveBrowser),
            Feature::AutoName | Feature::Highlights if !on => {
                let off = db::off(&self.db)?;
                if off.contains(&Feature::AutoName) && off.contains(&Feature::Highlights) {
                    self.out.push(Out::StopBriefs);
                }
            }
            Feature::Subagents
            | Feature::Background
            | Feature::Changes
            | Feature::File
            | Feature::Pictures
            | Feature::Continue
            | Feature::Worktree
            | Feature::Phone
            | Feature::Dictation
            | Feature::Translate
            | Feature::BrowserTabs
            | Feature::HidePrivateTabs
            | Feature::AutoName
            | Feature::Highlights => {}
        }
        Ok(())
    }

    /// The others are for windows only.
    pub(super) fn off_for_phones(&self) -> Sql<BTreeSet<Feature>> {
        let mut off = db::off(&self.db)?;
        off.retain(|feature| *feature == Feature::Dictation);
        Ok(off)
    }
}
