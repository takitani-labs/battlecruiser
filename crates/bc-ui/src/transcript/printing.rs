//! What programs print whose calls are open: while they run it comes by itself, and afterwards the daemon has kept it.

use super::Transcript;
use super::body::Body;
use super::rows::{Key, PartId};
use super::update::item;
use crate::output::Output;
use crate::theme::code_line;
use bc_proto::{Follow, Item, ItemId, Status};
use gpui::{AppContext as _, Context, Entity, ListOffset, Pixels, Subscription, Task, px};

/// More than somebody reads while a program goes on. A quarter of a megabyte can hold a hundred times as many.
const LINES: usize = 5000;

pub(super) struct Printing {
    output: Entity<Output>,
    _news: Subscription,
    parsing: Option<Task<()>>,
    /// Something came while it was parsing.
    more: bool,
    /// What it had last was drawn.
    drawn: bool,
}

fn latest(mut text: String, before: u64) -> Body {
    if let Some((end, _)) = text.trim_end().rmatch_indices('\n').nth(LINES - 1) {
        text.drain(..=end);
        return Body::tail(text, before.saturating_add(end as u64 + 1));
    }
    Body::tail(text, before)
}

impl Transcript {
    /// Follows the output whose end is in sight and lets go of any other. That keeps the text that it has.
    pub(super) fn look_at_output(&mut self, cx: &mut Context<Self>) {
        let mut seen = vec![];
        let mut old = vec![];
        let mut pushed = None;
        let mut far_below = None;
        let top = self.list.logical_scroll_top().item_ix;
        let open = self.conversation().map(|open| open.read(cx));
        if let Some(page) = open.and_then(|open| Some(&open.transcript()?.page)) {
            let calls = self.model.open.iter().filter_map(|key| match *key {
                Key::Call(id) => item(page, id),
                _ => None,
            });
            for call in calls {
                if let Some((n, _)) = call.prints() {
                    let id = (call.id, n);
                    let is_new = self.printing.get(&id).is_some_and(|p| !p.drawn);
                    match self.end_below(call.id) {
                        Some(far) if far <= px(1.) => seen.push(id),
                        // The person was at the end when this came, so they are again.
                        Some(far) if is_new => {
                            pushed = Some(far);
                            seen.push(id);
                        }
                        // So many lines came that the last one has no place yet.
                        None if is_new && self.last_row(call.id) > Some(top) => {
                            far_below = self.last_row(call.id);
                            seen.push(id);
                        }
                        _ => {}
                    }
                } else if let Some((id, part)) = self.is_behind(call)
                    && self.end_below(call.id).is_some_and(|far| far <= px(1.))
                {
                    old.push((id, part.clone()));
                }
            }
        }
        if let Some(far) = pushed {
            self.list.scroll_by(far);
            cx.notify();
        } else if let Some(row) = far_below {
            let lines = (self.list.viewport_bounds().size.height / px(code_line())) as usize;
            self.list.scroll_to(ListOffset {
                item_ix: (row + 2).saturating_sub(lines),
                offset_in_item: px(0.),
            });
            cx.notify();
        }
        self.printing.retain(|id, _| seen.contains(id));
        for id in seen {
            let known = self.printing.get_mut(&id);
            if let Some(known) = known {
                known.drawn = true;
            } else {
                self.follow(id, cx);
            }
        }
        for (id, part) in old {
            self.request_part(id, part, cx);
        }
    }

    /// The output that is over and of which this has only what it followed.
    fn is_behind<'a>(&self, call: &'a Item) -> Option<(PartId, &'a bc_proto::Part)> {
        let mut parts = (0..).zip(&call.parts).map(|(n, part)| ((call.id, n), part));
        parts.find(|(id, part)| {
            let stored = self.model.bodies.get(id);
            call.status != Status::Running && stored.is_some_and(|(stored, _)| stored != *part)
        })
    }

    /// A call that opens again does not show how far its program was when it closed.
    pub(super) fn forget_printed(&mut self, call: ItemId, cx: &Context<Self>) {
        let open = self.conversation().map(|open| open.read(cx));
        let page = open.and_then(|open| Some(&open.transcript()?.page));
        let Some(call) = page.and_then(|page| item(page, call)) else {
            return;
        };
        let prints = call.prints().map(|(n, _)| n);
        self.model.bodies.retain(|&(id, n), (stored, _)| {
            id != call.id || Some(n) != prints && call.parts.get(n as usize) == Some(stored)
        });
    }

    /// How far below the lower edge a call ends, if its last row has a place there or on the screen.
    fn end_below(&self, call: ItemId) -> Option<Pixels> {
        let end = self.list.bounds_for_item(self.last_row(call)?)?.bottom();
        let view = self.list.viewport_bounds();
        (end > view.top()).then(|| end - view.bottom())
    }

    fn last_row(&self, call: ItemId) -> Option<usize> {
        let mut rows = self.rows.iter();
        rows.rposition(|row| row.call() == Some(call))
    }

    pub(super) fn follow(&mut self, id: PartId, cx: &mut Context<Self>) {
        let of = Follow {
            item: id.0,
            whole: true,
        };
        let output = self.store.update(cx, |store, cx| store.output(of, cx));
        let news = cx.observe(&output, move |this, _, cx| this.printed(id, cx));
        let new = Printing {
            output,
            _news: news,
            parsing: None,
            more: false,
            drawn: true,
        };
        self.printing.insert(id, new);
        // Another view may have it already.
        self.printed(id, cx);
    }

    fn printed(&mut self, id: PartId, cx: &mut Context<Self>) {
        let Some(printing) = self.printing.get_mut(&id) else {
            return;
        };
        if printing.parsing.is_some() {
            printing.more = true;
            return;
        }
        // Nobody sees a window that does not draw. The next frame follows it again.
        if !printing.drawn {
            self.printing.remove(&id);
            return;
        }
        let output = printing.output.read(cx);
        let Some(text) = output.printed.clone() else {
            return;
        };
        let (before, gone) = (output.before, output.gone);
        printing.more = false;
        let parse = cx.background_spawn(async move { latest(text, before) });
        printing.parsing = Some(cx.spawn(async move |view, cx| {
            let mut body = parse.await;
            body.gone = gone;
            let _ = view.update(cx, |this, cx| {
                this.show_printed(id, body, cx);
                if let Some(printing) = this.printing.get_mut(&id) {
                    printing.parsing = None;
                    printing.drawn = printing.more;
                    if printing.more {
                        this.printed(id, cx);
                    }
                }
            });
        }));
    }

    fn show_printed(&mut self, id: PartId, mut body: Body, cx: &mut Context<Self>) {
        // Somebody has scrolled up since the last frame.
        if self.end_below(id.0).is_some_and(|far| far > px(1.)) {
            self.printing.remove(&id);
            return;
        }
        let Some(open) = self.conversation().cloned() else {
            return;
        };
        let page = open.read(cx).transcript().map(|t| &t.page);
        let Some(call) = page.and_then(|page| item(page, id.0)) else {
            return;
        };
        let Some(part) = call.parts.get(id.1 as usize) else {
            return;
        };
        if let Some((_, Some(Ok(old)))) = self.model.bodies.get(&id) {
            body.go_on_from(old);
        }
        let body = (part.clone(), Some(Ok(body)));
        self.model.bodies.insert(id, body);
        let was_last = self.is_marked_last();
        let ours = |row: &super::Row| match row.key {
            Key::Body(of, _) | Key::More(of, _) | Key::Hint(of) => of == id,
            _ => false,
        };
        if let Some(start) = self.rows.iter().position(ours) {
            let count = self.rows[start..]
                .iter()
                .take_while(|row| ours(row))
                .count();
            let mut rows = vec![];
            self.model.part(call, id.1, &mut rows);
            self.replace(start..start + count, rows);
        } else {
            self.build(call.turn, cx);
        }
        if was_last {
            self.cursor = self.last_line();
        }
        cx.notify();
    }

    /// In an entry the mark stays at the end with who is there.
    pub(super) fn is_marked_last(&self) -> bool {
        self.model.alone && self.cursor == self.last_line()
    }

    pub(super) fn last_line(&self) -> Option<Key> {
        let last = self.rows.iter().rfind(|row| row.actionable());
        last.map(|row| row.key)
    }
}
