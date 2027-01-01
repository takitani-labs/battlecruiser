//! Up in the first line of the composer brings back what was sent before, Down in the last line what came after that,
//! and at last what was being written.

use super::message::{Draft, composing};
use super::tiles::put_first;
use super::{Local, Pane};
use crate::keys;
use crate::store::Answered;
use bc_proto::{Call, ItemId, Place, Prompt, Reply, Unsent};
use gpui::{Context, Task, Window};

/// So many are here before the person gets to them.
const AHEAD: usize = 10;

pub(super) struct History {
    /// First what was being written, then what was sent, the latest first. Whatever is changed here stays so until a
    /// message goes out.
    all: Vec<Prompt>,
    at: usize,
    changed: bool,
    own_kept: bool,
    own_id: Option<ItemId>,
    more: More,
    /// The person wants the next one, and it is not here yet.
    pub waits: bool,
}

enum More {
    /// `Call::Sent` with this has the next ones.
    After(Option<(u8, i64)>),
    Asked(#[expect(dead_code, reason = "it ends with this")] Task<()>),
    None,
}

impl History {
    fn new(own: Prompt) -> Self {
        Self {
            all: vec![own],
            at: 0,
            changed: false,
            own_kept: false,
            own_id: None,
            more: More::After(None),
            waits: false,
        }
    }

    /// What was being written, while an old message is in its place.
    pub fn own(&self) -> Option<&Prompt> {
        (self.at > 0).then(|| &self.all[0])
    }

    pub fn own_kept(&self) -> bool {
        self.own_kept
    }

    pub(super) fn unsent(&mut self, news: &Unsent) {
        if let Some(entry) = &news.added {
            if self.own_kept && entry.prompt == self.all[0] {
                self.own_id = Some(entry.id);
            }
        } else if self.own_id.is_some_and(|id| news.removed.contains(&id)) {
            self.all[0] = Prompt::default();
            self.own_id = None;
        }
    }
}

impl Local {
    /// Whether an old message is there that nobody changed. It is no draft: the daemon keeps what was being written.
    pub fn is_recalled(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|h| h.at > 0 && !self.draft.pending() && self.draft.matches(&h.all[h.at]))
    }

    /// What was being written, when an old message is in its place. The next Up begins again with the latest one.
    pub fn leave_history(&mut self) -> Prompt {
        let history = self.history.take().filter(|h| h.at > 0);
        history.map_or_else(Prompt::default, |mut h| h.all.swap_remove(0))
    }

    /// Whatever comes into the composer goes to what was being written, and not to an old message.
    pub fn put_back(&mut self) {
        if self.is_recalled() && !self.draft.locked() {
            let own = self.leave_history();
            self.draft.put(&own);
        }
    }
}

impl Draft {
    pub fn put(&mut self, prompt: &Prompt) {
        self.text = prompt.text.as_str().into();
        self.tiles.clear();
        put_first(&mut self.tiles, &prompt.pictures);
        self.missing = None;
        self.changed();
        self.settle_dirty();
    }
}

impl Pane {
    /// Whether the person only looks through the old messages: the caret is still where it was put.
    fn is_looking(&self, cx: &Context<Self>) -> bool {
        let field = self.field.read(cx);
        let end = field.text().len();
        field.selected_range() == (end..end) && self.current().is_some_and(Local::is_recalled)
    }

    /// Whether the caret is in the first line, or in the last one.
    pub(super) fn at_edge(&self, first: bool, cx: &Context<Self>) -> bool {
        let field = self.field.read(cx);
        let (caret, edge) = (field.cursor(), if first { 0 } else { field.text().len() });
        caret == edge
            || (field.range_to_bounds(&(edge..edge)))
                .zip(field.range_to_bounds(&(caret..caret)))
                .is_some_and(|(edge, caret)| edge.top() == caret.top())
    }

    pub(super) fn up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if composing(&self.field, window, cx) {
            return;
        }
        if self.move_command(false, window, cx) {
            return cx.stop_propagation();
        }
        if self.dialog_key(bc_proto::terminal::Key::Up, window, cx) {
            return cx.stop_propagation();
        }
        if self.can_restore_clear() && !keys::held(cx) {
            cx.stop_propagation();
            return self.restore_clear(window, cx);
        }
        if !self.is_looking(cx) {
            if self.current().is_some_and(|s| !s.draft.tiles.is_empty()) {
                return self.focus_tiles(true, window, cx);
            }
            // Whoever holds the key to get to the first line wants to stay there.
            let selects = !self.field.read(cx).selected_range().is_empty();
            if selects || keys::held(cx) || !self.at_edge(true, cx) {
                return;
            }
        }
        if self.recall(window, cx) {
            cx.stop_propagation();
        }
    }

    pub(super) fn down(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !composing(&self.field, window, cx)
            && (self.move_command(true, window, cx)
                || self.dialog_key(bc_proto::terminal::Key::Down, window, cx))
        {
            return cx.stop_propagation();
        }
        let at = self
            .current()
            .and_then(|s| s.history.as_ref())
            .map(|h| h.at);
        let Some(at) = at.filter(|at| *at > 0) else {
            return;
        };
        if composing(&self.field, window, cx) || !self.can_change() {
            return;
        }
        let selects = !self.field.read(cx).selected_range().is_empty();
        if self.is_looking(cx) || !selects && !keys::held(cx) && self.at_edge(false, cx) {
            cx.stop_propagation();
            self.go_to(at - 1, window, cx);
        }
    }

    /// Nothing may be on its way: a picture that the daemon does not have yet would be lost.
    fn can_change(&self) -> bool {
        let settled = |draft: &Draft| draft.loaded && !draft.locked() && !draft.pending();
        self.current().is_some_and(|s| settled(&s.draft))
    }

    /// The message before the one that is there. Whether there is one, or may be.
    pub(super) fn recall(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(place) = self.place().filter(|_| self.can_change()) else {
            return false;
        };
        let local = self.local.entry(place).or_default();
        // Something may have been sent since then, also from elsewhere.
        if (local.history.as_ref()).is_some_and(|h| h.at == 0 && !h.changed && !h.waits) {
            local.history = None;
        }
        self.earlier(place, window, cx)
    }

    fn earlier(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let local = self.local.entry(place).or_default();
        let history = local
            .history
            .get_or_insert_with(|| History::new(local.draft.prompt()));
        let next = history.at + 1;
        let here = next < history.all.len();
        history.waits = !here && !matches!(history.more, More::None);
        let any = here || history.waits;
        if here {
            self.go_to(next, window, cx);
        }
        self.ask_for_earlier(place, window, cx);
        any
    }

    fn ask_for_earlier(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let history = (self.local.get(&place)).and_then(|s| s.history.as_ref());
        let Some(history) = history.filter(|h| h.all.len() <= h.at + AHEAD) else {
            return;
        };
        let More::After(after) = history.more else {
            return;
        };
        let answer = self.call(Call::Sent { place, after }, cx);
        let asked = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.earlier_came(place, after, answer, window, cx)
            });
        });
        if let Some(history) = self.local.get_mut(&place).and_then(|s| s.history.as_mut()) {
            history.more = More::Asked(asked);
        }
    }

    fn earlier_came(
        &mut self,
        place: Place,
        after: Option<(u8, i64)>,
        answer: Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let history = self.local.get_mut(&place).and_then(|s| s.history.as_mut());
        let Some(history) = history else { return };
        let waits = std::mem::take(&mut history.waits);
        let Ok(Reply::Sent(sent)) = answer else {
            history.more = More::After(after);
            return;
        };
        for prompt in sent.prompts {
            // Who says "go on" three times wants to get past it with one key.
            if !prompt.is_blank() && history.all.last() != Some(&prompt) {
                history.all.push(prompt);
            }
        }
        history.more = sent.more.map_or(More::None, |more| More::After(Some(more)));
        if waits && self.place() == Some(place) && self.can_change() {
            self.earlier(place, window, cx);
        }
    }

    pub(super) fn before_edit(
        &mut self,
        place: Place,
        text: &gpui_component::input::Rope,
        cx: &mut Context<Self>,
    ) {
        let Some(local) = self.local.get(&place) else {
            return;
        };
        if local.is_recalled() {
            if local.draft.text != *text {
                self.keep_displaced(place, cx);
            }
        } else if super::unsent::replaced(&local.draft.text, text) {
            self.keep_unsent(place, local.draft.capture(), cx);
        }
    }

    pub(super) fn keep_displaced(&mut self, place: Place, cx: &mut Context<Self>) {
        if let Some(h) = self.local.get_mut(&place).and_then(|l| l.history.as_mut())
            && h.at > 0
            && !h.own_kept
        {
            h.own_kept = true;
            let own = h.all[0].clone();
            self.keep_unsent(
                place,
                super::unsent::Capture {
                    prompt: own,
                    ..Default::default()
                },
                cx,
            );
        }
    }

    fn go_to(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        if let Some(local) = self.local.get(&place)
            && local.history.as_ref().is_some_and(|h| h.at > 0)
            && !local.is_recalled()
        {
            self.keep_unsent(place, local.draft.capture(), cx);
        }
        self.debounce = None;
        self.sync_draft(place, cx);
        let local = self.local.entry(place).or_default();
        let Some(history) = &mut local.history else {
            return;
        };
        if !local.draft.matches(&history.all[history.at]) {
            history.changed |= history.at > 0;
            if history.at == 0 {
                history.own_kept = false;
                history.own_id = None;
            }
            history.all[history.at] = local.draft.prompt();
        }
        history.at = at;
        local.draft.put(&history.all[at]);
        let text = local.draft.text.to_string();
        self.sync_draft(place, cx);
        self.clear.first = None;
        self.forget_refusal();
        self.put_text(self.field.clone(), &text, 0, window, cx);
        if self.tile_focus.is_focused(window) {
            self.focus_composer(window, cx);
        }
        self.sync_settings(window, cx);
        cx.notify();
    }

    /// The daemon has room for one draft, and nobody else has what was being written.
    pub(super) fn keep_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for place in self.local.keys().copied().collect::<Vec<_>>() {
            let local = self.local.entry(place).or_default();
            local.put_back();
            let own = local.leave_history();
            self.return_prompt(place, &own, window, cx);
        }
        self.restore_field(window, cx);
    }
}
