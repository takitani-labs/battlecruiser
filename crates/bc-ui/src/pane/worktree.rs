use super::{Local, Pane, Showing};
use crate::keys::{self, OpenTab, ShowStarts, StartHere};
use crate::panel::Tab;
use crate::place::Apart;
use crate::store::Store;
use crate::theme::Themed as _;
use crate::widgets::{Type as _, icon, pill, unless_covered};
use bc_proto::{Call, Feature, Place, ProjectId, Reply, ThreadId};
use gpui::{
    App, Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, div, prelude::FluentBuilder as _, px,
};
use gpui_component::native_menu::NativeMenu;
use gpui_component::tooltip::Tooltip;

/// The most that the name of a worktree takes from the settings beside it.
const NAME: f32 = 200.;

pub(super) type Button = Box<dyn Fn(bool, &App) -> Stateful<Div>>;

/// Whether the thread that somebody writes gets a worktree of its own.
#[derive(Default)]
pub(super) struct Start {
    /// Whether the project is in one, once the daemon has said it.
    repository: Option<bool>,
    asked: bool,
}

impl Start {
    /// Nobody has asked the daemon either.
    pub fn is_unknown(&self) -> bool {
        self.repository.is_none() && !self.asked
    }
}

impl Local {
    /// `None` where there is nothing to choose.
    pub(super) fn in_worktree(&self, place: Place, store: &Store) -> Option<bool> {
        let Place::NewIn(project) = place else {
            return None;
        };
        if !store.has(Feature::Worktree)
            || self.chosen.as_ref().is_some_and(|c| c.teleport.is_some())
        {
            return None;
        }
        let (chosen, usual) = (self.draft.worktree, store.starts_in_worktree(project));
        // Until the daemon answers, a wish for a worktree says enough about the project.
        let possible = self.start.repository.unwrap_or(usual || chosen.is_some());
        possible.then(|| chosen.unwrap_or(usual))
    }
}

impl Pane {
    pub(super) fn in_worktree(&self, cx: &App) -> Option<bool> {
        self.current()?
            .in_worktree(self.place()?, self.store.read(cx))
    }

    pub(super) fn look_for_repository(&mut self, cx: &mut Context<Self>) {
        let Some(Showing::New(project)) = self.showing else {
            return;
        };
        if !self.store.read(cx).has(Feature::Worktree) {
            return;
        }
        let place = Place::NewIn(project);
        self.local.entry(place).or_default().start.asked = true;
        let answer = self.call(Call::InRepository { project }, cx);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let Some(local) = this.local.get_mut(&place) else {
                    return;
                };
                local.start.asked = false;
                if let Ok(Reply::InRepository(is)) = answer {
                    local.start.repository = Some(is);
                    this.sync_status(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Where new threads of this project start from now on, and the one that is written here too.
    pub fn start_here(
        &mut self,
        project: ProjectId,
        worktree: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let place = Place::NewIn(project);
        let now = worktree.unwrap_or(self.store.read(cx).in_worktrees());
        if let Some(local) = self.local.get_mut(&place)
            && !local.draft.locked()
        {
            local.draft.choose_worktree(now);
            self.forget_refusal();
            self.sync_draft(place, cx);
            self.sync_status(cx);
            cx.notify();
        }
        let call = Call::StartInWorktree {
            project: Some(project),
            worktree,
        };
        let answer = self.call(call, cx);
        cx.spawn(async move |this, cx| {
            if let Err(why) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    let local = this.local.entry(place).or_default();
                    local.draft.error = Some(format!("That is not kept for new threads. {why}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(place @ Place::NewIn(_)) = self.place()
            && let Some(local) = self.local.get_mut(&place)
            && !local.draft.locked()
            && let Some(now) = local.in_worktree(place, self.store.read(cx))
        {
            local.draft.choose_worktree(!now);
            self.forget_refusal();
            self.sync_draft(place, cx);
            self.sync_status(cx);
            cx.notify();
        }
    }

    pub(super) fn makes_worktree(&self, cx: &App) -> bool {
        let sends = (self.current()).is_some_and(|local| local.draft.sending().is_some());
        sends && self.in_worktree(cx) == Some(true)
    }

    /// Where the next message will run, when nothing else says that in words.
    pub(super) fn starts_elsewhere(&self, cx: &App) -> Option<String> {
        let elsewhere = self.start_is_cut && self.in_worktree(cx) == Some(true);
        elsewhere.then(|| "The next message will run in a new worktree.".into())
    }

    /// The button for the place, with its word and without: where a new thread starts, or the worktree that the open one
    /// works in.
    pub(super) fn start(&self, cx: &Context<Self>) -> Option<Button> {
        match self.showing? {
            Showing::New(project) => self.start_of(project, cx),
            Showing::Thread(id) => self.works_in(id, cx),
        }
    }

    fn start_of(&self, project: ProjectId, cx: &Context<Self>) -> Option<Button> {
        let (path, label) = match self.in_worktree(cx)? {
            true => ("bc/worktree.svg", "New worktree"),
            false => ("icons/folder.svg", "Project folder"),
        };
        let pane = cx.weak_entity();
        let store = self.store.clone();
        Some(Box::new(move |whole, cx: &App| {
            let (pane, store) = (pane.clone(), store.clone());
            let choices = move |menu: NativeMenu, cx: &App| {
                let store = store.read(cx);
                let own = store.project(project).and_then(|p| p.in_worktree);
                let usual = match store.in_worktrees() {
                    true => "New threads here: as in Settings (new worktree)",
                    false => "New threads here: as in Settings (project folder)",
                };
                let choice = |menu: NativeMenu, label: &'static str, to: Option<bool>| {
                    menu.menu_with_check(label, own == to, Box::new(StartHere(project, to)))
                };
                let menu = choice(menu, "New threads here: new worktree", Some(true));
                let menu = choice(menu, "New threads here: project folder", Some(false));
                choice(menu, usual, None)
                    .menu("Worktree settings", Box::new(ShowStarts))
                    .separator()
            };
            pill("start", false, cx)
                .map(|d| crate::features::menu_below(d, Feature::Worktree, choices))
                .debug_selector(|| "start".into())
                .whitespace_nowrap()
                .child(icon(path, 14., cx.palette().text_2))
                .when(whole, |d| {
                    d.child(div().debug_selector(|| "start label".into()).child(label))
                })
                .tooltip(unless_covered(move |window, cx| {
                    let key = keys::called("Ctrl+Shift+W");
                    let text = format!("{label} ({key}). Right-click for this project");
                    Tooltip::new(text).build(window, cx)
                }))
                .on_click(move |_, window, cx| {
                    let _ = pane.update(cx, |this, cx| {
                        this.toggle_worktree(cx);
                        this.focus_composer(window, cx);
                    });
                })
        }))
    }

    fn works_in(&self, id: ThreadId, cx: &Context<Self>) -> Option<Button> {
        let store = self.store.read(cx);
        if !store.has(Feature::Worktree) {
            return None;
        }
        let apart = Apart::of(store.thread(id)?)?;
        let (name, all) = (SharedString::from(apart.name().to_owned()), apart.whole());
        Some(Box::new(move |whole, cx: &App| {
            let (name, all) = (name.clone(), all.clone());
            let p = cx.palette();
            pill("works in", false, cx)
                .map(|d| crate::features::menu(d, Feature::Worktree))
                .debug_selector(|| "works in".into())
                .child(icon("bc/worktree.svg", 14., p.point))
                .when(whole, |d| {
                    let label = div().debug_selector(|| "works in label".into());
                    d.child(label.max_w(px(NAME)).cut().text_color(p.point).child(name))
                })
                .tooltip(unless_covered(move |window, cx| {
                    Tooltip::new(all.clone()).build(window, cx)
                }))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(OpenTab(Tab::Worktrees)), cx);
                })
        }))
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
                    // It says nothing of where an open thread works.
                    if matches!(this.showing, Some(Showing::New(_))) {
                        this.sync_status(cx);
                    }
                });
            });
        }
    }
}
