//! What was sent before, in the order of the daemon.

use crate::World;
use bc_proto::{Content, Place, Prompt, Sent};
use std::collections::BTreeMap;

impl World {
    pub fn sent(&self, place: Place, after: Option<(u8, i64)>) -> Sent {
        let (own, project) = match place {
            Place::Thread(id) => (Some(id), self.threads.get(&id).map(|t| t.project)),
            Place::NewIn(id) => (None, Some(id)),
        };
        let mut all: BTreeMap<(u8, i64), &Prompt> = BTreeMap::new();
        for thread in self.threads.values() {
            let Some(t) = self.transcripts.get(&thread.id) else {
                continue;
            };
            if Some(thread.project) != project {
                continue;
            }
            let rank = 2 * u8::from(Some(thread.id) == own);
            for (id, message) in (0..).zip(&t.live.pending) {
                all.insert((rank + 1, id), &message.prompt);
            }
            for item in &t.page.items {
                if let Content::User(prompt) = &item.content {
                    all.insert((rank, item.id.0), prompt);
                }
            }
        }
        let rest = all.into_iter().rev();
        let mut rest = rest.filter(|(key, _)| after.is_none_or(|after| *key < after));
        let page: Vec<_> = rest.by_ref().take(50).collect();
        Sent {
            more: rest.next().and(page.last().map(|(key, _)| *key)),
            prompts: page.into_iter().map(|(_, prompt)| prompt.clone()).collect(),
        }
    }
}
