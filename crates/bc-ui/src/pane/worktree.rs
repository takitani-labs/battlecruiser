use super::{Local, Pane, Showing};
use crate::keys;
use crate::store::Store;
use crate::theme::Themed as _;
use crate::widgets::{beside_menu, icon, pill};
use bc_proto::{Call, Feature, Place, Reply};
use gpui::{
    App, Context, Div, InteractiveElement as _, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, div, prelude::FluentBuilder as _,
};
use gpui_component::tooltip::Tooltip;

/// Whether the thread that somebody writes gets a worktree of its own.
#[derive(Default)]
pub(super) struct Start {
    /// What the last thread of the project was when somebody came here. It must not change under the hands of who writes.
    pub(super) last: Option<bool>,
    /// Whether the project is in one, once the daemon has said it.
    repository: Option<bool>,
}

impl Start {
    pub fn is_known(&self) -> bool {
        self.repository.is_some()
    }

    /// Nothing is written here, so the next time it is like the last thread again.
    pub fn forget(&mut self) {
        self.last = None;
    }
}

impl Local {
    /// `None` where there is nothing to choose.
    pub(super) fn in_worktree(&self, store: &Store) -> Option<bool> {
        if !store.has(Feature::Worktree) {
            return None;
        }
        let (chosen, last) = (self.draft.worktree, self.start.last.unwrap_or_default());
        // Until the daemon answers, a choice or a thread that had a worktree says enough about the project.
        let possible = self.start.repository.unwrap_or(last || chosen.is_some());
        possible.then(|| chosen.unwrap_or(last))
    }
}

impl Pane {
    pub(super) fn look_for_repository(&mut self, cx: &mut Context<Self>) {
        let Some(Showing::New(project)) = self.showing else {
            return;
        };
        if !self.store.read(cx).has(Feature::Worktree) {
            return;
        }
        let place = Place::NewIn(project);
        let last = self.store.read(cx).newest(Some(project));
        let last = last.is_some_and(|thread| thread.worktree.is_some());
        let local = self.local.entry(place).or_default();
        local.start.last.get_or_insert(last);
        let answer = self.call(Call::InRepository { project }, cx);
        cx.spawn(async move |this, cx| {
            if let Ok(Reply::InRepository(is)) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(local) = this.local.get_mut(&place) {
                        local.start.repository = Some(is);
                        this.sync_status(cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub fn toggle_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(place @ Place::NewIn(_)) = self.place()
            && let Some(local) = self.local.get_mut(&place)
            && !local.draft.locked()
            && let Some(now) = local.in_worktree(self.store.read(cx))
        {
            local.draft.choose_worktree(!now);
            self.forget_refusal();
            self.sync_draft(place, cx);
            self.sync_status(cx);
            cx.notify();
        }
    }

    pub(super) fn makes_worktree(&self, cx: &App) -> bool {
        let makes = |local: &Local| {
            local.draft.sending().is_some() && local.in_worktree(self.store.read(cx)) == Some(true)
        };
        self.current().is_some_and(makes)
    }

    /// Where the next message will run, when nothing else says that in words.
    pub(super) fn starts_elsewhere(&self, cx: &App) -> Option<String> {
        let elsewhere =
            self.start_is_cut && self.current()?.in_worktree(self.store.read(cx)) == Some(true);
        elsewhere.then(|| "The next message will run in a new worktree.".into())
    }

    /// What the button for the place looks like, with its word and without.
    pub(super) fn start(
        &self,
        cx: &Context<Self>,
    ) -> Option<impl Fn(bool, &App) -> Stateful<Div> + use<>> {
        let (path, label) = match self.current()?.in_worktree(self.store.read(cx))? {
            true => ("bc/worktree.svg", "New worktree"),
            false => ("icons/folder.svg", "Project folder"),
        };
        let pane = cx.weak_entity();
        Some(move |whole, cx: &App| {
            let pane = pane.clone();
            pill("start", false, cx)
                .map(|d| crate::features::menu(d, Feature::Worktree))
                .debug_selector(|| "start".into())
                .whitespace_nowrap()
                .child(icon(path, 14., cx.palette().text_2))
                .when(whole, |d| {
                    d.child(div().debug_selector(|| "start label".into()).child(label))
                })
                .tooltip(beside_menu(move |window, cx| {
                    Tooltip::new(format!("{label} ({})", keys::called("Ctrl+Shift+W")))
                        .build(window, cx)
                }))
                .on_click(move |_, window, cx| {
                    let _ = pane.update(cx, |this, cx| {
                        this.toggle_worktree(cx);
                        this.focus_composer(window, cx);
                    });
                })
        })
    }

    /// Whether that button is there without its word.
    pub(super) fn cut_start(pane: &WeakEntity<Self>, cut: bool, cx: &mut App) {
        let known = pane.read_with(cx, |this, _| this.start_is_cut);
        if known.is_ok_and(|known| known != cut) {
            let pane = pane.clone();
            // The status line is over it, and this frame has that already.
            cx.defer(move |cx| {
                let _ = pane.update(cx, |this, cx| {
                    this.start_is_cut = cut;
                    this.sync_status(cx);
                });
            });
        }
    }
}
