use super::*;

impl Core {
    pub(super) fn switch(&mut self, feature: Feature, on: bool) -> Sql<()> {
        let sql = if on {
            "DELETE FROM off WHERE name=?"
        } else {
            "INSERT INTO off(name) VALUES(?) ON CONFLICT DO NOTHING"
        };
        if self.db.execute(sql, [db::json(&feature)?])? != 0 {
            if !on {
                self.turn_off(feature)?;
            }
            self.send(self.windows(), ServerMsg::Off(db::off(&self.db)?));
        }
        Ok(())
    }

    fn turn_off(&mut self, feature: Feature) -> Sql<()> {
        match feature {
            Feature::Pictures | Feature::HidePrivateTabs => Ok(()),
            Feature::Phone => {
                self.allow_phones(false)?;
                self.tell_of_phones()
            }
            Feature::BrowserTabs => {
                self.out.push(Out::LeaveBrowser);
                Ok(())
            }
        }
    }
}
