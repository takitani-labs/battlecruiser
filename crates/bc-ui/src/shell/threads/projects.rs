use super::*;
use crate::format::counted;
use crate::keys;
use gpui::{Div, Stateful};
use gpui_component::tooltip::Tooltip;

const STATES: [Mark; 7] = [
    Mark::Approval,
    Mark::Question,
    Mark::Failed,
    Mark::Limit,
    Mark::Working,
    Mark::Background,
    Mark::Done,
];

#[derive(Default)]
pub(super) struct Stack {
    pub threads: Vec<ThreadId>,
    unread: bool,
    counts: [usize; STATES.len()],
    limits: Vec<Millis>,
}

impl Stack {
    fn add(&mut self, thread: &Thread) {
        self.threads.push(thread.id);
        self.unread |= unread(thread);
        if let State::Limited { until: Some(at) } = thread.state {
            self.limits.push(at);
        } else if let Some(sign) = state(thread, 0)
            && let Some(at) = STATES.iter().position(|&m| m == sign)
        {
            self.counts[at] += 1;
        }
    }

    fn counts(&self, now: Millis) -> impl Iterator<Item = (Mark, usize)> {
        STATES
            .into_iter()
            .zip(self.counts)
            .filter_map(move |(sign, mut n)| {
                if sign == Mark::Limit {
                    n += self.limits.len() - self.limits.partition_point(|&at| at <= now);
                }
                (n > 0).then_some((sign, n))
            })
    }

    pub fn ticking(&self, now: Millis) -> bool {
        self.limits.last().is_some_and(|&at| at > now)
    }
}

impl Threads {
    pub(super) fn arrange(&mut self, store: &Store) {
        self.stacks.clear();
        self.projects.clear();
        if self.compact() {
            for &id in &self.order[..self.open] {
                if let Some(t) = store.thread(id) {
                    self.stacks.entry(t.project).or_default().add(t);
                }
            }
            let mut names = Vec::with_capacity(self.stacks.len());
            for (&id, stack) in &mut self.stacks {
                stack.limits.sort_unstable();
                if let Some(p) = store.project(id) {
                    names.push((id, rank::fold(&p.name)));
                }
            }
            names.sort_unstable_by(|(a, x), (b, y)| rank::natural(x, y).then(a.cmp(b)));
            self.projects.extend(names.into_iter().map(|(id, _)| id));
        }
        self.arrange_tabs(store);
    }

    pub(super) fn arrange_tabs(&mut self, store: &Store) {
        self.tabs.clear();
        if !self.layout.tabs {
            return;
        }
        if let Some(stack) = self.project.and_then(|p| self.stacks.get(&p)) {
            self.tabs.extend_from_slice(&stack.threads);
        }
        if let Some(id) = self.selected
            && store.thread(id).is_some()
            && !self.tabs.contains(&id)
        {
            self.tabs.push(id);
        }
        self.tabs.sort_unstable();
    }

    pub(super) fn project_thread(&self, project: ProjectId) -> Option<ThreadId> {
        let ids = &self.stacks.get(&project)?.threads;
        let last = self.layout.last.get(&project);
        last.filter(|id| ids.contains(id))
            .or_else(|| ids.first())
            .copied()
    }

    pub(in crate::shell) fn fold(
        &mut self,
        project: Option<ProjectId>,
        fold: bool,
        cx: &mut Context<Self>,
    ) {
        let folded = &mut Arc::make_mut(&mut self.layout).folded;
        if let Some(project) = project {
            self.cursor = Some(Row::Project(project));
            if fold {
                folded.insert(project);
            } else {
                folded.remove(&project);
            }
        } else if fold {
            folded.extend(&self.projects);
        } else {
            folded.clear();
        }
        self.rebuild("");
        if let Some(i) = self.index(self.cursor) {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub(super) fn project_row(
        &self,
        id: ProjectId,
        now: Millis,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let store = self.store.read(cx);
        let stack = self.stacks.get(&id)?;
        let first = store.thread(*stack.threads.first()?)?;
        let name = &store.project(id)?.name;
        let tint = store.tint(id);
        let p = cx.palette();
        let arrow = if self.layout.folded.contains(&id) {
            "icons/chevron-right.svg"
        } else {
            "icons/chevron-down.svg"
        };
        let top = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(self.layout.grouped, |d| d.child(icon(arrow, 14., p.text_2)))
            .child(avatar(name, tint, 20., cx))
            .child(
                div()
                    .flex_1()
                    .cut()
                    .text_color(p.project(tint).0)
                    .when(stack.unread, |d| d.bold())
                    .child(name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .t12()
                    .figures()
                    .text_color(p.text_3)
                    .child(label(first, now).time),
            );
        let counts = stack.counts(now).collect::<Vec<_>>();
        let digits: usize = counts.iter().map(|(_, n)| n.ilog10() as usize + 1).sum();
        let tight = counts.len() * 22 + digits * 8 > 152;
        let total = counted(stack.threads.len() as u64, "open thread");
        let bottom = div()
            .t12()
            .flex()
            .items_center()
            .text_color(p.text_2)
            .gap(px(if tight { 2. } else { 6. }))
            .when(tight, |d| d.text_size(px(10.)))
            .child(
                div()
                    .id("total")
                    .flex_1()
                    .whitespace_nowrap()
                    .child(if tight {
                        stack.threads.len().to_string()
                    } else {
                        total.clone()
                    })
                    .tooltip(move |w, cx| Tooltip::new(total.clone()).build(w, cx)),
            )
            .children(counts.into_iter().map(|(sign, n)| {
                let word = word(sign);
                div()
                    .id(word)
                    .flex()
                    .flex_none()
                    .items_center()
                    .when(!tight, |d| d.gap(px(2.)))
                    .debug_selector(|| format!("{word} {n}"))
                    .text_color(sign.color(p))
                    .child(mark(sign, cx))
                    .child(n.to_string())
                    .tooltip(move |w, cx| Tooltip::new(word).build(w, cx))
            }));
        Some(div().flex().flex_col().gap(px(2.)).child(top).child(bottom))
    }

    pub(super) fn project_card(
        &self,
        card: Stateful<Div>,
        id: ProjectId,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        card.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, w, cx| {
                let mut menu =
                    NativeMenu::new().menu("New thread", Box::new(keys::NewInProject(id)));
                if this.layout.grouped {
                    let fold = !this.layout.folded.contains(&id);
                    let name = if fold { "Fold all" } else { "Unfold all" };
                    menu = menu.menu(name, Box::new(keys::FoldAll(fold)));
                }
                this.cursor = Some(Row::Project(id));
                cx.notify();
                menu = menu.separator().menu("Layout", Box::new(keys::ShowLayout));
                open_menu(menu, &this.focus, event.position, w, cx);
            }),
        )
    }
}
