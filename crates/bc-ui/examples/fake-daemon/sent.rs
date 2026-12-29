use crate::{World, now};
use bc_proto::*;
use std::collections::BTreeMap;

fn page<K: Copy, T>(
    all: impl Iterator<Item = (K, T)>,
    bytes: impl Fn(&T) -> usize,
) -> (Vec<T>, Option<K>) {
    let mut size = 0;
    let mut page = vec![];
    let mut more = None;
    for (key, item) in all {
        if size >= 1024 * 1024 || page.len() == 50 {
            return (page, more);
        }
        size += bytes(&item);
        page.push(item);
        more = Some(key);
    }
    (page, None)
}

impl World {
    pub fn project_of(&self, place: Place) -> Option<ProjectId> {
        match place {
            Place::Thread(id) => self.threads.get(&id).map(|t| t.project),
            Place::NewIn(id) => self.projects.iter().find(|p| p.id == id).map(|p| p.id),
        }
    }

    pub fn sent(&self, place: Place, after: Option<(u8, i64)>) -> Sent {
        let project = self.project_of(place);
        let mut all: BTreeMap<(u8, i64), &Prompt> = BTreeMap::new();
        for thread in self.threads.values() {
            let Some(t) = self.transcripts.get(&thread.id) else {
                continue;
            };
            if Some(thread.project) != project {
                continue;
            }
            let rank = 2 * u8::from(Place::Thread(thread.id) == place);
            for (id, message) in (0i64..).zip(&t.live.pending) {
                all.insert((rank + 1, (id << 32) + thread.id.0), &message.prompt);
            }
            for item in &t.page.items {
                if let Content::User(prompt) = &item.content {
                    all.insert((rank, item.id.0), prompt);
                }
            }
        }
        for (&at, entries) in &self.unsent {
            if self.project_of(at) == project {
                let rank = 2 * u8::from(at == place);
                for entry in entries {
                    all.insert((rank, entry.id.0), &entry.prompt);
                }
            }
        }
        let rest = all
            .into_iter()
            .rev()
            .filter(|(key, _)| after.is_none_or(|after| *key < after));
        let (prompts, more) = page(rest, |p| p.text.len());
        Sent {
            more,
            prompts: prompts.into_iter().cloned().collect(),
        }
    }

    pub fn prompts(&self, thread: ThreadId, before: Option<ItemId>) -> Prompts {
        let mut all = BTreeMap::new();
        if let Some(t) = self.transcripts.get(&thread) {
            for item in &t.page.items {
                if let Content::User(prompt) = &item.content {
                    all.insert(item.id, (item.at, false, prompt));
                }
            }
        }
        if let Some(entries) = self.unsent.get(&Place::Thread(thread)) {
            for entry in entries {
                all.insert(entry.id, (entry.at, true, &entry.prompt));
            }
        }
        let rest = all
            .into_iter()
            .rev()
            .filter(|(id, _)| before.is_none_or(|before| *id < before));
        let rest = rest.map(|(id, (at, unsent, prompt))| {
            (
                id,
                PromptEntry {
                    id,
                    at,
                    unsent,
                    prompt: prompt.clone(),
                },
            )
        });
        let (entries, more) = page(rest, |e| e.prompt.text.len());
        let mut pending = vec![];
        if before.is_none()
            && let Some(t) = self.transcripts.get(&thread)
            && let Some(row) = self.threads.get(&thread)
        {
            pending.extend(t.live.pending.iter().map(|p| (p.request, row.returned)));
        }
        Prompts {
            pending,
            entries,
            more,
        }
    }

    pub fn update_unsent(&mut self, place: Place, prompt: &Prompt, keep: bool) {
        if prompt.is_blank() {
            return;
        }
        let added = keep.then(|| PromptEntry {
            id: ItemId(self.next_id()),
            at: now(),
            prompt: prompt.clone(),
            unsent: true,
        });
        let mut removed = vec![];
        let all = self.unsent.entry(place).or_default();
        all.retain(|row| {
            if prompt.contains(&row.prompt) {
                removed.push(row.id);
                false
            } else {
                true
            }
        });
        all.extend(added.clone());
        if let Place::Thread(thread) = place
            && (keep || !removed.is_empty())
        {
            self.tell(
                ServerMsg::Unsent(Unsent {
                    thread,
                    added,
                    removed,
                }),
                Some(thread),
            );
        }
    }
}
