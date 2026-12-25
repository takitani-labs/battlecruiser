use super::{Pane, Showing};
use crate::theme::Themed as _;
use crate::widgets::{fitted, icon, pill};
use bc_proto::{Call, Place, Reply};
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_component::tooltip::Tooltip;

/// Whether the thread that somebody writes gets a worktree of its own.
#[derive(Default)]
pub(super) struct Start {
    chosen: Option<bool>,
    /// What the last thread of the project was when somebody came here. It must not change under the hands of who writes.
    last: Option<bool>,
    /// Whether the project is in one, once the daemon has said it.
    repository: Option<bool>,
}

impl Start {
    pub fn is_known(&self) -> bool {
        self.repository.is_some()
    }

    /// `None` where there is nothing to choose.
    pub fn in_worktree(&self) -> Option<bool> {
        let last = self.last.unwrap_or_default();
        // Until the daemon answers, a thread that had a worktree says enough about the project.
        let possible = self.repository.unwrap_or(last);
        possible.then(|| self.chosen.unwrap_or(last))
    }

    /// Nothing is written here, so the next time it is like the last thread again.
    pub fn forget(&mut self) {
        self.chosen = None;
        self.last = None;
    }
}

impl Pane {
    pub(super) fn look_for_repository(&mut self, cx: &mut Context<Self>) {
        let Some(Showing::New(project)) = self.showing else {
            return;
        };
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
            && let Some(now) = local.start.in_worktree()
        {
            local.start.chosen = Some(!now);
            cx.notify();
        }
    }

    pub(super) fn makes_worktree(&self) -> bool {
        let makes = |local: &super::Local| {
            local.draft.sending().is_some() && local.start.in_worktree() == Some(true)
        };
        matches!(self.showing, Some(Showing::New(_))) && self.current().is_some_and(makes)
    }

    pub(super) fn start(&self, cx: &Context<Self>) -> Option<Div> {
        let Some(Showing::New(_)) = self.showing else {
            return None;
        };
        let (path, label) = match self.current()?.start.in_worktree()? {
            true => ("bc/worktree.svg", "New worktree"),
            false => ("icons/folder.svg", "Project folder"),
        };
        let pane = cx.weak_entity();
        Some(fitted(move |whole, cx| {
            let pane = pane.clone();
            pill("start", false, cx)
                .debug_selector(|| "start".into())
                .whitespace_nowrap()
                .child(icon(path, 14., cx.palette().text_2))
                .when(whole, |d| {
                    d.child(div().debug_selector(|| "start label".into()).child(label))
                })
                .tooltip(move |window, cx| {
                    Tooltip::new(format!("{label} (Ctrl+Shift+W)")).build(window, cx)
                })
                .on_click(move |_, window, cx| {
                    let _ = pane.update(cx, |this, cx| {
                        this.toggle_worktree(cx);
                        this.focus_composer(window, cx);
                    });
                })
        }))
    }
}
