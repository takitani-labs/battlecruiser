//! A thread that an agent opened stands under the thread of that agent, or only among its subagents.

use super::order::by_hand;
use super::*;
use crate::shell::view::Opened;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Families {
    /// Those under the row of another one, and whether they are the last there.
    pub nested: HashMap<ThreadId, bool>,
    /// Those without a row of their own, and the thread that has them among its subagents.
    pub hidden: HashMap<ThreadId, ThreadId>,
}

/// An agent that another one opened opens none itself, so nothing goes deeper than this.
fn opener<'a>(thread: &Thread, store: &'a Store) -> Option<&'a Thread> {
    let by = store.thread(thread.opened_by?)?;
    let has_it = by.closed.is_none() && by.opened_by.is_none() && by.project == thread.project;
    has_it.then_some(by)
}

impl Families {
    pub fn clear(&mut self) {
        self.nested.clear();
        self.hidden.clear();
    }

    /// If it has its place from the thread whose agent opened it.
    pub fn follows(&self, id: ThreadId) -> bool {
        self.nested.contains_key(&id) || self.hidden.contains_key(&id)
    }

    /// In the order that the person gave them, where a family goes with the thread above it.
    pub fn settle_by_hand(
        &mut self,
        ids: &mut Vec<ThreadId>,
        hand: &[ThreadId],
        opened: Opened,
        store: &Store,
    ) {
        by_hand(ids, hand);
        ids.sort_by_cached_key(|&id| {
            let by = store.thread(id).and_then(|t| opener(t, store));
            by.is_some_and(Thread::is_open)
        });
        self.settle(ids, opened, store);
    }

    /// A family stands where the first of its threads was, so that one that needs the person brings the others along.
    pub fn settle(&mut self, ids: &mut Vec<ThreadId>, opened: Opened, store: &Store) {
        let thread = |id| store.thread(id);
        if !ids
            .iter()
            .any(|&id| thread(id).is_some_and(|t| t.opened_by.is_some()))
        {
            return;
        }
        let mut heads = Vec::with_capacity(ids.len());
        let mut seen = HashSet::with_capacity(ids.len());
        let mut under: HashMap<ThreadId, Vec<ThreadId>> = HashMap::new();
        for id in ids.drain(..) {
            let by = thread(id).and_then(|t| Some((opener(t, store)?, t.needs_you())));
            let head = match by {
                Some((by, false)) if opened == Opened::Hidden => {
                    self.hidden.insert(id, by.id);
                    continue;
                }
                Some((by, _)) if by.is_open() => {
                    under.entry(by.id).or_default().push(id);
                    by.id
                }
                _ => id,
            };
            if seen.insert(head) {
                heads.push(head);
            }
        }
        for head in heads {
            ids.push(head);
            let mut nested = under.remove(&head).unwrap_or_default();
            nested.sort_unstable();
            let last = nested.last().copied();
            self.nested
                .extend(nested.iter().map(|&id| (id, Some(id) == last)));
            ids.append(&mut nested);
        }
    }
}
