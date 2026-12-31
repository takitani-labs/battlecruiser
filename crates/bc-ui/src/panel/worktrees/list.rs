use crate::names;
use crate::place;
use crate::rank;
use crate::store::Store;
use crate::theme::{CONTROL, GUTTER, Themed as _};
use crate::widgets::{Move, Type as _, icon, ring};
use bc_proto::{State, Thread, ThreadId, Tree};
use gpui::{
    Context, Div, Entity, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollStrategy, Stateful, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::scroll::Scrollbar;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;

const ROW: f32 = 36.;

/// The rows. They draw apart from the field above them.
pub struct List {
    here: ThreadId,
    store: Entity<Store>,
    /// The keyboard is somewhere in the tab.
    focus: FocusHandle,
    trees: Vec<Tree>,
    /// Those that are not closed, each with the folder that it works in, in the order of the sidebar.
    threads: Vec<(ThreadId, String)>,
    query: String,
    lines: Vec<Line>,
    /// How many trees the filter leaves.
    left: usize,
    cursor: usize,
    scroll: UniformListScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Line {
    /// Its place in `trees`.
    Tree(usize),
    Thread(ThreadId, usize),
}

impl List {
    pub fn new(here: ThreadId, store: Entity<Store>, focus: FocusHandle) -> Self {
        Self {
            here,
            store,
            focus,
            trees: vec![],
            threads: vec![],
            query: String::new(),
            lines: vec![],
            left: 0,
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Whether some thread works somewhere else than before.
    pub fn look(&mut self, cx: &mut Context<Self>) -> bool {
        let store = self.store.read(cx);
        let mut open: Vec<_> = store.threads().filter(|t| t.closed.is_none()).collect();
        open.sort_by_cached_key(|thread| thread.order());
        let place = |thread: &Thread| {
            let folder = place::folder(thread, store.project(thread.project))?;
            Some((thread.id, folder.to_owned()))
        };
        let threads: Vec<_> = open.into_iter().filter_map(place).collect();
        let sorted = |threads: &[(ThreadId, String)]| {
            let mut threads = threads.to_vec();
            threads.sort();
            threads
        };
        let moved = self.threads != threads && sorted(&self.threads) != sorted(&threads);
        self.threads = threads;
        self.arrange(cx);
        moved
    }

    pub fn found(&mut self, trees: Vec<Tree>, cx: &mut Context<Self>) {
        self.trees = trees;
        self.arrange(cx);
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        query.clone_into(&mut self.query);
        self.cursor = 0;
        self.arrange(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let marked = self.lines.get(self.cursor).copied();
        let store = self.store.read(cx);
        let places = self.trees.iter().enumerate();
        let places: HashMap<_, _> = places.map(|(at, t)| (Path::new(&t.folder), at)).collect();
        let mut inside = vec![vec![]; self.trees.len()];
        for (id, folder) in &self.threads {
            // One worktree can be inside another.
            let mut around = Path::new(folder).ancestors();
            if let Some(at) = around.find_map(|folder| places.get(folder)) {
                inside[*at].push(*id);
            }
        }
        let query = rank::fold(&self.query);
        let words: Vec<_> = query.split_whitespace().collect();
        let mut lines = vec![];
        self.left = 0;
        for (at, (tree, threads)) in self.trees.iter().zip(inside).enumerate() {
            let branch = tree.branch.as_deref().unwrap_or_default();
            let own = rank::fold(&format!("{} {branch}", place::name(&tree.folder)));
            let whole = rank::has_words(&words, &own);
            let named = |id: &ThreadId| {
                let title = store.thread(*id).map(|thread| rank::fold(&thread.title));
                title.is_some_and(|title| rank::has_words(&words, &format!("{own} {title}")))
            };
            let threads: Vec<_> = (threads.into_iter())
                .filter(|id| whole || named(id))
                .collect();
            if whole || !threads.is_empty() {
                self.left += 1;
                lines.push(Line::Tree(at));
                lines.extend(threads.into_iter().map(|id| Line::Thread(id, at)));
            }
        }
        let same = |line: &Line| match (line, marked) {
            (Line::Thread(id, _), Some(Line::Thread(marked, _))) => *id == marked,
            (line, marked) => Some(*line) == marked,
        };
        let at = lines.iter().position(same).unwrap_or(self.cursor);
        self.cursor = at.min(lines.len().saturating_sub(1));
        self.lines = lines;
        cx.notify();
    }

    /// How many worktrees the filter leaves of how many.
    pub fn count(&self) -> (usize, usize) {
        (self.left, self.trees.len())
    }

    pub fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        self.cursor = to.go(self.cursor, self.lines.len(), ROW, &self.scroll);
        cx.notify();
    }

    /// The marked thread, or the first one in the marked worktree.
    pub fn chosen(&self) -> Option<ThreadId> {
        let mut lines = self.lines.get(self.cursor..)?.iter();
        match (lines.next()?, lines.next()) {
            (Line::Thread(id, _), _) | (Line::Tree(_), Some(Line::Thread(id, _))) => Some(*id),
            _ => None,
        }
    }

    pub fn folder(&self) -> Option<&str> {
        let (Line::Tree(at) | Line::Thread(_, at)) = self.lines.get(self.cursor)?;
        Some(&self.trees.get(*at)?.folder)
    }

    fn tree(&self, at: usize, row: Stateful<Div>, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let p = cx.palette();
        let tree = self.trees.get(at)?;
        let name = place::name(&tree.folder).to_owned();
        let sign = match at {
            0 => "icons/folder.svg",
            _ => "bc/worktree.svg",
        };
        let branch = tree.branch.clone().unwrap_or_else(|| "No branch".into());
        let row = row
            .debug_selector(|| format!("tree {name}"))
            .child(icon(sign, 16., p.text_3))
            .child(div().cut().medium().child(name.clone()))
            // The two are the same for most.
            .when(branch != name, |d| {
                d.child(div().flex_1().cut().t12().text_color(p.point).child(branch))
            });
        Some(row.when(tree.gone, |d| {
            let gone = div().flex_none().ml_auto().t12().text_color(p.fault);
            d.child(gone.child("Folder deleted"))
        }))
    }

    fn thread(
        &self,
        id: ThreadId,
        row: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let p = cx.palette();
        let store = self.store.read(cx);
        let thread = store.thread(id)?;
        let logo = store.account(thread.config.account).and_then(names::logo);
        let note = match thread.state {
            _ if id == self.here => "This thread",
            _ if thread.state == State::Working => "Working",
            _ if thread.needs_you() => "Needs you",
            _ if thread.snoozed.is_some() => "Snoozed",
            _ => "",
        };
        let row = row
            .debug_selector(|| format!("in tree {}", id.0))
            .pl(px(36.))
            .children(logo.map(|path| icon(path, 14., p.agent(path).unwrap_or(p.text_3))))
            .child(div().flex_1().cut().child(thread.title.clone()))
            .child(div().flex_none().t12().text_color(p.text_3).child(note));
        Some(row.on_click(cx.listener(move |_, _, window, cx| {
            window.dispatch_action(Box::new(crate::keys::OpenThread(id)), cx);
        })))
    }

    fn row(
        &self,
        at: usize,
        focused: bool,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = cx.palette();
        let row = div()
            .id(("worktree line", at))
            .w_full()
            .h(px(ROW - 4.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(CONTROL))
            .t13()
            .hover(|d| d.bg(p.panel))
            .when(focused && at == self.cursor, |d| {
                d.shadow(vec![ring(p.focus, 2., true)])
            });
        let row = match *self.lines.get(at)? {
            Line::Tree(tree) => self.tree(tree, row, cx)?,
            Line::Thread(id, _) => self.thread(id, row, cx)?,
        };
        Some(
            div()
                .w_full()
                .h(px(ROW))
                .pl(px(8.))
                .pr(px(GUTTER))
                .child(row),
        )
    }
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.contains_focused(window, cx);
        let rows = uniform_list(
            "worktrees",
            self.lines.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let rows = range.filter_map(|at| this.row(at, focused, cx));
                rows.collect()
            }),
        )
        .size_full()
        .track_scroll(&self.scroll);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(rows)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.scroll)),
            )
    }
}

#[cfg(test)]
impl List {
    /// The name of each worktree, with its threads.
    pub fn rows(&self) -> Vec<(String, Vec<i64>)> {
        let mut rows: Vec<(String, Vec<i64>)> = vec![];
        for line in &self.lines {
            match (line, rows.last_mut()) {
                (Line::Thread(id, _), Some((_, threads))) => threads.push(id.0),
                (Line::Tree(at), _) => {
                    rows.push((place::name(&self.trees[*at].folder).into(), vec![]))
                }
                _ => unreachable!(),
            }
        }
        rows
    }
}
