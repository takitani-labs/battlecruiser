//! A thread that an agent opened stands under the thread of that agent, or only among its subagents.

use super::order::by_hand;
use super::*;
use crate::format::counted;
use crate::shell::view::Opened;
use std::collections::{BTreeSet, HashSet};

#[derive(Default)]
pub(super) struct Families {
    /// Those under the row of another one, and whether they are the last there.
    pub nested: HashMap<ThreadId, bool>,
    /// Those without a row of their own, and the thread that has them among its subagents.
    pub hidden: HashMap<ThreadId, ThreadId>,
    /// How many each one has under it, folded or not.
    pub sizes: HashMap<ThreadId, usize>,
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
        self.sizes.clear();
    }

    /// If it has its place from the thread whose agent opened it.
    pub fn follows(&self, id: ThreadId) -> bool {
        self.nested.contains_key(&id) || self.hidden.contains_key(&id)
    }

    /// Those that have a row.
    pub fn shown<'a>(&'a self, ids: &'a [ThreadId]) -> impl Iterator<Item = ThreadId> + 'a {
        let away = |id: &ThreadId| self.hidden.contains_key(id);
        ids.iter().copied().filter(move |id| !away(id))
    }

    /// In the order that the person gave them, where a family goes with the thread above it.
    pub fn settle_by_hand(
        &mut self,
        ids: &mut Vec<ThreadId>,
        hand: &[ThreadId],
        opened: Opened,
        unfolded: &BTreeSet<ThreadId>,
        store: &Store,
    ) {
        by_hand(ids, hand);
        ids.sort_by_cached_key(|&id| {
            let by = store.thread(id).and_then(|t| opener(t, store));
            by.is_some_and(Thread::is_open)
        });
        self.settle(ids, opened, unfolded, store);
    }

    /// A family stands where the first of its threads was, so that one that needs the person brings the others along.
    pub fn settle(
        &mut self,
        ids: &mut Vec<ThreadId>,
        opened: Opened,
        unfolded: &BTreeSet<ThreadId>,
        store: &Store,
    ) {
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
            if opened == Opened::Nested && !nested.is_empty() {
                self.sizes.insert(head, nested.len());
            }
            let all = unfolded.contains(&head);
            let (shown, away): (Vec<_>, Vec<_>) = nested
                .iter()
                .partition(|&&id| all || thread(id).is_some_and(Thread::needs_you));
            self.hidden.extend(away.into_iter().map(|id| (id, head)));
            let last = shown.last().copied();
            let shown = shown.into_iter().map(|id| (id, Some(id) == last));
            self.nested.extend(shown);
            ids.append(&mut nested);
        }
    }
}

impl Threads {
    fn fold_family(&mut self, head: ThreadId, cx: &mut Context<Self>) {
        let unfolded = &mut Arc::make_mut(&mut self.layout).unfolded_families;
        if !unfolded.remove(&head) {
            unfolded.insert(head);
        }
        self.reorder(cx);
        if self.index(self.cursor).is_none() {
            self.cursor = Some(Row::Thread(head));
        }
    }

    /// Folds and unfolds what stands under this one.
    pub(super) fn family_button(
        &self,
        head: ThreadId,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let count = *self.families.sizes.get(&head)?;
        if self.filtering {
            return None;
        }
        let p = cx.palette();
        let (arrow, verb) = if self.layout.unfolded_families.contains(&head) {
            ("icons/chevron-down.svg", "Hide")
        } else {
            ("icons/chevron-right.svg", "Show")
        };
        let what = counted(count as u64, "thread");
        let (hover, press) = (p.fill_hover, p.edge);
        let button = div()
            // Of each state, or the words of the one before would stay up after a click.
            .id((verb, head.0 as u64))
            .debug_selector(|| format!("family {} {verb} {count}", head.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(1.))
            .h(px(16.))
            .pl(px(2.))
            .pr(px(5.))
            .rounded(px(5.))
            .bg(p.fill)
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(press))
            .figures()
            .text_color(p.text_2)
            .child(icon(arrow, 12., p.text_2))
            .child(count.to_string())
            .tooltip(unless_covered(move |w, cx| {
                Tooltip::new(format!("{verb} {what} opened by its agent")).build(w, cx)
            }))
            // Else a press on it can begin to drag the row.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.fold_family(head, cx);
            }));
        Some(button)
    }
}
