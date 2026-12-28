//! Two Escapes at once empty the composer. Undo brings everything back while it is empty.

use super::Pane;
use crate::keys;
use bc_proto::{Place, Prompt};
use gpui::{Context, Window};
use std::time::{Duration, Instant};

const TWICE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Clear {
    /// The first Escape, until something is typed.
    pub first: Option<Instant>,
    /// What the composer had, and where.
    pub was: Option<(Place, Prompt)>,
}

impl Pane {
    /// Whether this Escape was the second one.
    pub(super) fn clear_at_second(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let words = (self.current()).is_some_and(|s| !s.draft.is_empty() && !s.draft.locked());
        if !words || keys::held(cx) {
            return false;
        }
        let now = cx.background_executor().now();
        let first = self.clear.first.replace(now);
        if first.is_none_or(|first| now.duration_since(first) > TWICE) {
            return false;
        }
        self.clear(window, cx);
        true
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        let local = self.local.entry(place).or_default();
        let own = local.leave_history();
        let draft = &mut local.draft;
        // A picture that the daemon does not have yet could not come back.
        draft.arrange(|tiles| tiles.retain(|tile| tile.kept().is_some()));
        self.clear.first = None;
        self.clear.was = Some((place, draft.prompt()));
        draft.put(&own);
        self.forget_text(self.field.clone(), window, cx);
        self.restore_field(window, cx);
        self.forget_refusal();
        self.sync_settings(window, cx);
        self.save_tiles(place, cx);
        self.tiles_changed(place, window, cx);
    }

    /// The field has the first word: it knows what was typed and deleted since then.
    pub(super) fn undo_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = |this: &Self| (this.current()).is_some_and(|s| s.draft.is_empty());
        if self.clear.was.is_none() || !empty(self) {
            return;
        }
        cx.defer_in(window, move |this, window, cx| {
            let locked = this.current().is_none_or(|s| s.draft.locked());
            if this.field.read(cx).text().len() > 0 || locked {
                return;
            }
            if let Some((place, prompt)) = this.clear.was.take() {
                this.return_prompt(place, &prompt, window, cx);
            }
        });
    }
}
