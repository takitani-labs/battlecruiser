use super::order::by_hand;
use super::*;
use crate::format::counted;
use crate::keys;
use crate::shell::strip;
use crate::shell::view::Opened;
use gpui::{Div, Stateful};
use gpui_component::tooltip::Tooltip;

const ARROW: f32 = 14.;
const TILE: f32 = 20.;
const GAP: f32 = 6.;
pub(super) const INDENT: f32 = ARROW + GAP + TILE + GAP;
const GUIDE: f32 = INDENT - GAP - TILE / 2.;
const CENTER: f32 = 4. + TILE / 2.;
/// Where the line below the sign of a project is.
pub(super) const BRANCH: f32 = 2. * INSET + GUIDE;

/// From the line at `left` to the row, which begins `INSET` further on.
pub(super) fn guide(left: f32, height: f32, last: bool, cx: &App) -> Div {
    div()
        .absolute()
        .left(px(left))
        .top_0()
        .w(px(INSET))
        .h(px(if last { CENTER + 1. } else { height }))
        .border_l_1()
        .border_color(cx.palette().line)
        .when(last, |d| d.border_b_1().rounded_bl(px(5.)))
        .when(!last, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(CENTER))
                    .w_full()
                    .h(px(1.))
                    .bg(cx.palette().line),
            )
        })
}

/// The line goes by a row on its way to the next branch.
pub(super) fn rail(left: f32, cx: &App) -> Div {
    div()
        .absolute()
        .left(px(left))
        .top_0()
        .w(px(1.))
        .h_full()
        .bg(cx.palette().line)
}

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
    /// The one that comes first when nobody has moved any.
    pub first: Option<ThreadId>,
    /// The last one that stands under no other.
    pub last: Option<ThreadId>,
    unread: bool,
    counts: [usize; STATES.len()],
    limits: Vec<Millis>,
}

impl Stack {
    fn add(&mut self, thread: &Thread) {
        self.threads.push(thread.id);
        self.first.get_or_insert(thread.id);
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
        self.families.clear();
        // Without that tab no other list leads to them.
        let opened = if store.has(Feature::Subagents) {
            self.layout.opened
        } else {
            Opened::Nested
        };
        self.flat.clear();
        self.flat.extend_from_slice(&self.order[..self.open]);
        let unfolded = &self.layout.unfolded_families;
        self.families
            .settle(&mut self.flat, opened, unfolded, store);
        if self.compact() {
            for id in self.flat.drain(..) {
                if let Some(t) = store.thread(id) {
                    self.stacks.entry(t.project).or_default().add(t);
                }
            }
            let mut names = Vec::with_capacity(self.stacks.len());
            for (&id, stack) in &mut self.stacks {
                stack.limits.sort_unstable();
                if let Some(hand) = self.layout.threads.get(&id) {
                    stack.threads.sort_unstable();
                    self.families
                        .settle_by_hand(&mut stack.threads, hand, opened, unfolded, store);
                }
                let mut heads = stack.threads.iter().rev();
                stack.last = heads.find(|&&id| !self.families.follows(id)).copied();
                if let Some(p) = store.project(id) {
                    names.push((id, rank::fold(&p.name)));
                }
            }
            names.sort_unstable_by(|(a, x), (b, y)| rank::natural(x, y).then(a.cmp(b)));
            self.projects.extend(names.into_iter().map(|(id, _)| id));
            by_hand(&mut self.projects, &self.layout.projects);
        }
        self.arrange_tabs(store);
    }

    pub(super) fn arrange_tabs(&mut self, store: &Store) {
        self.tabs.clear();
        if !self.layout.tabs {
            self.tab_edges.clear();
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
        if let Some(hand) = self.project.and_then(|p| self.layout.threads.get(&p)) {
            let unfolded = &self.layout.unfolded_families;
            Families::default().settle_by_hand(
                &mut self.tabs,
                hand,
                Opened::Nested,
                unfolded,
                store,
            );
        }
        strip::place_tabs(&mut self.tab_edges, &self.tabs, store);
    }

    pub(super) fn project_thread(&self, project: ProjectId) -> Option<ThreadId> {
        let stack = self.stacks.get(&project)?;
        let last = self.layout.last.get(&project).copied();
        last.filter(|id| stack.threads.contains(id)).or(stack.first)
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
        let first = store.thread(stack.first?)?;
        let name = &store.project(id)?.name;
        let tint = store.tint(id);
        let p = cx.palette();
        let expanded = self.layout.grouped && !self.layout.folded.contains(&id);
        let summary = !expanded || stack.threads.len() > 1;
        let arrow = if expanded {
            "icons/chevron-down.svg"
        } else {
            "icons/chevron-right.svg"
        };
        let top = div()
            .flex()
            .items_center()
            .gap(px(GAP))
            .when(self.layout.grouped, |d| {
                d.child(icon(arrow, ARROW, p.text_2))
            })
            .child(avatar(name, tint, TILE, cx))
            .child(
                div()
                    .debug_selector(|| format!("project name {}", id.0))
                    .flex_1()
                    .cut()
                    .t14()
                    .medium()
                    .text_color(p.project(tint).0)
                    .when(stack.unread, |d| d.bold())
                    .child(name.clone()),
            )
            .when(summary, |d| {
                d.child(
                    div()
                        .flex_none()
                        .t12()
                        .figures()
                        .text_color(p.text_3)
                        .child(label(first, now).time),
                )
            });
        let counts = stack.counts(now).filter(|_| summary).collect::<Vec<_>>();
        let digits: usize = counts.iter().map(|(_, n)| n.ilog10() as usize + 1).sum();
        let indent = if self.layout.grouped {
            INDENT
        } else {
            TILE + GAP
        };
        let tight = counts.len() * 22 + digits * 8 > 152 - indent as usize;
        let total = counted(stack.threads.len() as u64, "open thread");
        let bottom = div()
            .t12()
            .flex()
            .items_center()
            .pl(px(indent))
            .text_color(p.text_3)
            .gap(px(if tight { 2. } else { 6. }))
            .when(tight, |d| d.text_size(px(10.)))
            .child(
                div()
                    .id("total")
                    .debug_selector(|| format!("project total {}", id.0))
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
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(top)
                .child(bottom)
                .when(expanded, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(GUIDE))
                            .top(px(TILE + 4.))
                            .w(px(1.))
                            .h(px(COMPACT - TILE - 8.))
                            .bg(p.line),
                    )
                }),
        )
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
                let mut menu = NativeMenu::new()
                    .menu("New thread", Box::new(keys::NewInProject(id)))
                    .menu("Snooze project", Box::new(keys::SnoozeProject(id)));
                if !this.in_project(id, true, cx).is_empty() {
                    menu = menu.menu("Unsnooze project", Box::new(keys::UnsnoozeProject(id)));
                }
                if this.layout.grouped {
                    let fold = !this.layout.folded.contains(&id);
                    let name = if fold { "Fold all" } else { "Unfold all" };
                    menu = menu.menu(name, Box::new(keys::FoldAll(fold)));
                }
                if this.layout.threads.contains_key(&id) {
                    menu = menu.menu(
                        "Sort threads automatically",
                        Box::new(keys::SortAgain(Some(id))),
                    );
                }
                if !this.layout.projects.is_empty() {
                    menu = menu.menu("Sort projects by name", Box::new(keys::SortAgain(None)));
                }
                this.cursor = Some(Row::Project(id));
                cx.notify();
                menu = menu.separator().menu("Layout", Box::new(keys::ShowLayout));
                open_menu(menu, &this.focus, event.position, w, cx);
            }),
        )
    }
}
