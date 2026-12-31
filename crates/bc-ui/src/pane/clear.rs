//! Two Escapes at once empty the composer. Undo brings everything back while it is empty.

use super::{Pane, unsent::Capture};
use crate::keys;
use bc_proto::{ItemId, Place, Unsent};
use gpui::{Context, Window};
use gpui_component::input::Rope;
use std::time::{Duration, Instant};

const TWICE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Clear {
    /// The first Escape, until something is typed.
    pub first: Option<Instant>,
    /// What the composer had, and where.
    was: Option<(Place, Capture)>,
    id: Option<ItemId>,
    pub translation: Option<(Rope, Rope)>,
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
        let recalled = local.is_recalled();
        let own = local.leave_history();
        self.clear.first = None;
        let capture = local.draft.capture();
        if !recalled {
            self.keep_unsent(place, capture.clone(), cx);
        }
        self.clear.id = None;
        self.clear.was = Some((place, capture));
        self.local.entry(place).or_default().draft.put(&own);
        self.forget_text(self.field.clone(), window, cx);
        self.restore_field(window, cx);
        self.forget_refusal();
        self.sync_settings(window, cx);
        self.save_tiles(place, cx);
        self.tiles_changed(place, window, cx);
    }

    pub fn discard_new(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(place @ Place::NewIn(_)) = self.place() else {
            return false;
        };
        if self.current().is_some_and(|local| local.draft.locked()) {
            return false;
        }
        if self.dictates_here() {
            self.drop_dictation(cx);
        }
        if self.translates_here() {
            self.translation = None;
        }
        self.debounce = None;
        self.clear = Default::default();
        if let Some(local) = self.local.get_mut(&place) {
            let recalled = local.is_recalled();
            let own_kept = local.history.as_ref().is_some_and(|h| h.own_kept());
            let own = local.leave_history();
            let capture = if recalled {
                (!own_kept).then(|| Capture {
                    prompt: own,
                    ..Default::default()
                })
            } else {
                Some(local.draft.capture())
            };
            let had_work = !local.draft.is_empty()
                || local.draft.worktree.is_some()
                || local.draft.has_stored();
            #[cfg(unix)]
            {
                self.composer_id += 1;
                local.placement = None;
            }
            local.chosen = None;
            local.kept = None;
            local.fallback = None;
            local.removal_error = None;
            local.translated = None;
            local.draft.worktree = None;
            local.draft.error = None;
            local.draft.missing = None;
            local.draft.note = None;
            if had_work {
                local.draft.put(&bc_proto::Prompt::default());
            }
            if let Some(capture) = capture {
                self.keep_unsent(place, capture, cx);
            }
            if had_work {
                self.forget_text(self.field.clone(), window, cx);
                self.forget_refusal();
                self.sync_draft(place, cx);
            }
        }
        true
    }

    pub(super) fn cleared_news(&mut self, news: &Unsent, cx: &mut Context<Self>) {
        if let Some(history) = self
            .local
            .get_mut(&Place::Thread(news.thread))
            .and_then(|s| s.history.as_mut())
        {
            history.unsent(news);
        }
        let Some((place, capture)) = &mut self.clear.was else {
            return;
        };
        if *place != Place::Thread(news.thread) {
            return;
        }
        capture.resolve();
        if let Some(entry) = &news.added
            && entry.prompt == capture.prompt
        {
            self.clear.id = Some(entry.id);
        } else if self.clear.id.is_some_and(|id| news.removed.contains(&id)) {
            self.clear.was = None;
            cx.notify();
        }
    }

    pub(super) fn can_restore_clear(&self) -> bool {
        self.clear.was.as_ref().is_some_and(|(place, capture)| {
            self.place() == Some(*place)
                && (!capture.prompt.is_empty() || !capture.tiles.is_empty())
        }) && self
            .current()
            .is_some_and(|s| s.draft.is_empty() && !s.draft.locked())
    }

    pub(super) fn restore_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((place, mut capture)) = self.clear.was.take() else {
            return;
        };
        capture.resolve();
        if capture.tiles.is_empty() {
            self.return_prompt(place, &capture.prompt, window, cx);
        } else {
            let draft = &mut self.local.entry(place).or_default().draft;
            draft.tiles = capture.tiles;
            draft.text = capture.prompt.text.as_str().into();
            draft.changed();
            self.restore_field(window, cx);
            self.save_tiles(place, cx);
            self.tiles_changed(place, window, cx);
        }
    }

    /// The field has the first word: it knows what was typed and deleted since then.
    pub(super) fn undo_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        if self.current().is_none_or(|s| s.draft.locked()) {
            return;
        }
        let translation = self
            .clear
            .translation
            .take_if(|(_, after)| self.field.read(cx).text() == after);
        if translation.is_none() && !self.can_restore_clear() {
            return;
        }
        cx.defer_in(window, move |this, window, cx| {
            if this.place() != Some(place) || this.current().is_none_or(|s| s.draft.locked()) {
                return;
            }
            if let Some((before, _)) = translation {
                if this.field.read(cx).text() != &before {
                    this.before_edit(place, &before, cx);
                    this.edit(place, before, window, cx);
                    this.restore_field(window, cx);
                }
            } else if this.field.read(cx).text().len() == 0 {
                this.restore_clear(window, cx);
            }
        });
    }
}
