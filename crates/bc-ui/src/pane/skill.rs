//! Whether the thread works with a skill of ours: the button for it beside the model, and its command in the `/` menu.

use super::{Local, Pane, worktree::Button};
use crate::keys::{ShowSkills, WorkWith};
use crate::store::Store;
use crate::theme::Themed as _;
use crate::widgets::{icon, open_menu, pill, unless_covered};
use bc_proto::{Approach, Call, Place, SkillSetup, SlashCommand, slug};
use gpui::{
    App, Context, Focusable as _, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_component::native_menu::NativeMenu;
use gpui_component::tooltip::Tooltip;

fn on(store: &Store) -> impl Iterator<Item = &SkillSetup> {
    store.skills().iter().filter(|setup| setup.on)
}

/// The name of the line-up only where there are several.
fn label(setup: &SkillSetup, lineup: u16) -> String {
    let name = setup.skill.name();
    match setup.lineup(lineup) {
        Some(lineup) if setup.lineups.len() > 1 => format!("{name}: {}", lineup.name),
        _ => name.into(),
    }
}

impl Local {
    /// `None` where there is nothing to choose: no skill is on, or the agent cannot open threads.
    pub(super) fn approach(&self, place: Place, store: &Store) -> Option<Approach> {
        on(store).next()?;
        let usual = || on(store).map(SkillSetup::approach).find(|a| !a.is_alone());
        let (approach, config) = match place {
            Place::NewIn(_) => {
                let chosen = self.approach.or_else(usual).unwrap_or_default();
                (chosen, self.chosen.as_ref())
            }
            Place::Thread(id) => {
                let thread = store.thread(id)?;
                if thread.opened_by.is_some() {
                    return None;
                }
                (thread.approach, Some(&thread.config))
            }
        };
        if config.is_some_and(|c| c.teleport.is_some()) {
            return None;
        }
        // One that was switched off since does nothing.
        Some(match approach {
            Approach::With(skill, _) if !on(store).any(|s| s.skill == skill) => Approach::Alone,
            approach => approach,
        })
    }
}

impl Pane {
    fn approach(&self, cx: &App) -> Option<Approach> {
        let place = self.place()?;
        self.current()?.approach(place, self.store.read(cx))
    }

    pub fn work_with(&mut self, approach: Approach, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        let Place::Thread(thread) = place else {
            let local = self.local.entry(place).or_default();
            if !local.draft.locked() {
                local.approach = Some(approach);
                cx.notify();
            }
            return;
        };
        let answer = self.call(Call::SetApproach { thread, approach }, cx);
        cx.spawn(async move |this, cx| {
            if let Err(why) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    let local = this.local.entry(place).or_default();
                    local.draft.error = Some(why.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn approach_menu(&self, now: Approach, cx: &App) -> NativeMenu {
        let store = self.store.read(cx);
        let alone = Box::new(WorkWith(Approach::Alone));
        let mut menu = NativeMenu::new().menu_with_check("Without a skill", now.is_alone(), alone);
        for setup in on(store) {
            for lineup in &setup.lineups {
                let to = Approach::With(setup.skill, lineup.id);
                let is = match now {
                    Approach::With(skill, id) => {
                        skill == setup.skill
                            && setup.lineup(id).is_some_and(|now| now.id == lineup.id)
                    }
                    Approach::Alone => false,
                };
                menu = menu.menu_with_check(label(setup, lineup.id), is, Box::new(WorkWith(to)));
            }
        }
        menu.separator()
            .menu("Skill settings", Box::new(ShowSkills))
    }

    /// The button, with its word and without.
    pub(super) fn skill(&self, cx: &Context<Self>) -> Option<Button> {
        let now = self.approach(cx)?;
        let store = self.store.read(cx);
        let setup = match now {
            Approach::With(skill, _) => on(store).find(|s| s.skill == skill),
            Approach::Alone => on(store).next(),
        }?;
        let name = setup.skill.name();
        let (words, told) = match now {
            Approach::With(_, id) => {
                let words = label(setup, id);
                let told = format!("The agent does the work of this thread with {words}");
                (words, told)
            }
            Approach::Alone => (
                format!("{name} off"),
                format!("Type /{} to use {name} for one task", setup.skill.id()),
            ),
        };
        let (words, told) = (SharedString::from(words), SharedString::from(told));
        let pane = cx.weak_entity();
        Some(Box::new(move |whole, cx: &App| {
            let (pane, words, told) = (pane.clone(), words.clone(), told.clone());
            let p = cx.palette();
            let ink = if now.is_alone() { p.text_2 } else { p.point };
            let state = match now {
                Approach::Alone => "skill off",
                Approach::With(..) => "skill on",
            };
            pill("skill", false, cx)
                .debug_selector(|| state.into())
                .whitespace_nowrap()
                .text_color(ink)
                .child(icon("bc/yamato.svg", 14., ink))
                .when(whole, |d| {
                    d.child(div().debug_selector(|| "skill label".into()).child(words))
                })
                .tooltip(unless_covered(move |window, cx| {
                    Tooltip::new(told.clone()).build(window, cx)
                }))
                .on_click(move |click, window, cx| {
                    let _ = pane.update(cx, |this, cx| {
                        let menu = this.approach_menu(now, cx);
                        let focus = this.field.focus_handle(cx);
                        open_menu(menu, &focus, click.position(), window, cx);
                    });
                })
        }))
    }

    /// What a message here can begin with besides the commands of the agent.
    pub(super) fn own_commands(&self, cx: &App) -> Vec<SlashCommand> {
        let store = self.store.read(cx);
        if self.approach(cx).is_none() {
            return vec![];
        }
        let commands = on(store).flat_map(|setup| {
            let id = setup.skill.id();
            let rest = setup.lineups.iter().skip(1).map(move |lineup| {
                let who = format!("With the line-up {}", lineup.name);
                (format!("/{id} {}", slug(&lineup.name)), who)
            });
            let about = setup.skill.about().to_owned();
            std::iter::once((format!("/{id}"), about)).chain(rest)
        });
        commands
            .map(|(name, description)| SlashCommand {
                name,
                description,
                aliases: vec![],
            })
            .collect()
    }
}
