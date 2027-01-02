//! The person drags a thread or a project to where they want it. The sidebar and the tabs show the same order.

use super::*;
use crate::keys;
use gpui::{AppContext as _, SharedString, Subscription, point};
use std::hash::Hash;

/// What the person has moved comes first. The rest follows in the order it has.
pub(super) fn by_hand<T: Copy + Eq + Hash>(ids: &mut [T], hand: &[T]) {
    let places: HashMap<_, _> = hand.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    ids.sort_by_key(|id| places.get(id).copied().unwrap_or(usize::MAX));
}

/// With `id` before the one that is now at `to`. `None` if it is there already.
pub(super) fn moved<T: Copy + PartialEq>(ids: &[T], id: T, to: usize) -> Option<Vec<T>> {
    let from = ids.iter().position(|&one| one == id)?;
    if to == from || to == from + 1 || to > ids.len() {
        return None;
    }
    let mut ids = ids.to_vec();
    ids.remove(from);
    ids.insert(if to > from { to - 1 } else { to }, id);
    Some(ids)
}

/// Where something held at `y` would come among blocks of so many rows each, and above which row the line for it stands.
fn between(y: f32, first: usize, blocks: impl Iterator<Item = usize>) -> (usize, usize) {
    let (mut place, mut top) = ((0, first), first);
    for (i, rows) in blocks.enumerate() {
        if y > top as f32 + rows as f32 / 2. {
            place = (i + 1, top + rows);
        }
        top += rows;
    }
    place
}

/// How far a list goes on with each frame while something is held near one of its ends.
pub fn pull(at: Pixels, length: Pixels) -> Pixels {
    const NEAR: Pixels = px(32.);
    let past = (at - (length - NEAR)).max(px(0.)) - (NEAR - at).max(px(0.));
    past / 3.
}

/// What letting go would do.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Threads(ProjectId, Vec<ThreadId>),
    Projects(Vec<ProjectId>),
}

pub struct Held {
    row: Row,
    _escape: Subscription,
}

/// Follows the pointer.
pub struct Ghost {
    name: SharedString,
    at: Point<Pixels>,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let name = div()
            .debug_selector(|| "held".into())
            .max_w(px(220.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(CONTROL))
            .border_1()
            .border_color(p.edge)
            .bg(p.raised)
            .t13()
            .text_color(p.text)
            .cut()
            .child(self.name.clone());
        div()
            .pl(self.at.x + px(12.))
            .pt(self.at.y + px(8.))
            .child(name)
    }
}

/// For `on_drag`.
pub fn hold(
    list: Entity<Threads>,
) -> impl Fn(&Row, Point<Pixels>, &mut Window, &mut App) -> Entity<Ghost> {
    move |&row, at, _, cx| {
        // Else the key would also reach whatever has the focus, and stop a turn there.
        let escape = cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
                keys::stepped(cx);
                cx.stop_propagation();
            }
        });
        let name = list.update(cx, |list, cx| {
            list.held = Some(Held {
                row,
                _escape: escape,
            });
            let store = list.store.read(cx);
            match row {
                Row::Thread(id) => store.thread(id).map(|t| t.title.clone()),
                Row::Project(id) => store.project(id).map(|p| p.name.clone()),
            }
        });
        let name = name.unwrap_or_default().into();
        cx.new(|_| Ghost { name, at })
    }
}

impl Threads {
    pub fn holds(&self, row: Row) -> bool {
        self.held.as_ref().is_some_and(|held| held.row == row)
    }

    /// Dragging one that follows another would change nothing.
    pub fn draggable(&self, id: ThreadId) -> bool {
        !self.families.follows(id)
    }

    /// If the tab that is held would come before the one at `to`.
    pub fn tab_order(&self, to: usize) -> Option<Order> {
        let id = self.held.as_ref()?.row.thread()?;
        Some(Order::Threads(self.project?, moved(&self.tabs, id, to)?))
    }

    /// What letting go here would do, and above which row the line for it stands.
    pub(super) fn aim(&self, window: &Window, cx: &App) -> Option<(usize, Order)> {
        let held = self.held.as_ref()?.row;
        let list = self.scroll.0.borrow().base_handle.clone();
        let (bounds, at) = (list.bounds(), window.mouse_position());
        if !bounds.contains(&at) {
            return None;
        }
        let y = (at.y - bounds.top() - list.offset().y) / px(COMPACT);
        match held {
            Row::Thread(id) => {
                self.index(Some(held))?;
                let project = self.store.read(cx).thread(id)?.project;
                let first = self.index(Some(Row::Project(project)))? + 1;
                let ids = &self.stacks.get(&project)?.threads;
                let families: Vec<_> = ids.chunk_by(|_, &id| self.families.follows(id)).collect();
                let held = *families.iter().find(|family| family[0] == id)?;
                let rows = families.iter().map(|f| self.families.shown(f).count());
                let (to, line) = between(y, first, rows);
                let ids = moved(&families, held, to)?.concat();
                Some((line, Order::Threads(project, ids)))
            }
            Row::Project(id) => {
                let blocks = self.projects.iter().map(|one| {
                    let unfolded = self.layout.grouped && !self.layout.folded.contains(one);
                    let threads = self.stacks.get(one).filter(|_| unfolded);
                    1 + threads.map_or(0, |s| self.families.shown(&s.threads).count())
                });
                let (to, line) = between(y, 0, blocks);
                Some((line, Order::Projects(moved(&self.projects, id, to)?)))
            }
        }
    }

    /// The list scrolls while something is held near its top or its bottom.
    pub(super) fn go_along(&self, window: &Window) {
        let list = self.scroll.0.borrow().base_handle.clone();
        let (bounds, at) = (list.bounds(), window.mouse_position());
        if self.held.is_none() || !bounds.contains(&at) {
            return;
        }
        let offset = list.offset();
        let end = px(COMPACT * self.rows.len() as f32) - bounds.size.height;
        let step = pull(at.y - bounds.top(), bounds.size.height);
        let y = (offset.y - step).clamp(-end.max(px(0.)), px(0.));
        if y != offset.y {
            list.set_offset(point(offset.x, y));
            window.request_animation_frame();
        }
    }

    pub fn put(&mut self, order: Order, cx: &mut Context<Self>) {
        let layout = Arc::make_mut(&mut self.layout);
        match order {
            Order::Threads(project, ids) => {
                layout.threads.insert(project, ids);
            }
            Order::Projects(ids) => layout.projects = ids,
        }
        self.reorder(cx);
    }

    pub fn sort_again(&mut self, of: Option<ProjectId>, cx: &mut Context<Self>) {
        let layout = Arc::make_mut(&mut self.layout);
        if let Some(project) = of {
            layout.threads.remove(&project);
        } else {
            layout.projects.clear();
        }
        self.reorder(cx);
    }

    pub(super) fn reorder(&mut self, cx: &mut Context<Self>) {
        self.arrange(self.store.clone().read(cx));
        // A tab can be dragged while the list shows what a filter finds.
        if !self.filtering {
            self.rebuild("");
        }
        cx.notify();
    }
}
