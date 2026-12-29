use super::accounts::{Accounts, check};
use super::dialog::{Dialog, titled_top};
use super::scribes::Scribes;
use super::shortcuts::Shortcuts;
use super::starts::Starts;
use super::translation::TranslationSettings;
use super::*;
use crate::features::about;
use crate::store::CallFailed;
use crate::theme::{CONTROL, GUTTER};
use crate::widgets::{Focusable as _, button, keycap, keycap_exact, ship};
use bc_proto::{Call, ErrorCode, Reply};
use gpui::{ClickEvent, DismissEvent, ScrollHandle, SharedString, Stateful};
use gpui_component::scroll::ScrollableElement as _;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Accounts,
    Features,
    Worktrees,
    Dictation,
    Translation,
    Shortcuts,
}

pub(super) struct Settings {
    store: Entity<Store>,
    pub accounts: Entity<Accounts>,
    scribes: Entity<Scribes>,
    starts: Entity<Starts>,
    translation: Entity<TranslationSettings>,
    shortcuts: Entity<Shortcuts>,
    section: Section,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    waiting: Option<Task<()>>,
    /// Why this row did not switch.
    error: Option<(usize, SharedString)>,
    question: Option<(Feature, SharedString)>,
    focused: Option<usize>,
}

impl Shell {
    pub(super) fn choose_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = true;
        self.settings(Section::Accounts, None, window, cx);
    }

    pub(super) fn settings(
        &mut self,
        section: Section,
        question: Option<(Feature, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |p, cx| p.close_picker(window, cx));
        let accounts = cx.new(|cx| Accounts::new(self.store.clone(), window, cx));
        let closed = cx.subscribe_in(&accounts, window, |s, view, _: &DismissEvent, w, cx| {
            if view.read(cx).first_saved && s.store.read(cx).projects().next().is_none() {
                s.add_project(w, cx);
            } else {
                s.dismiss(w, cx);
            }
        });
        let scribes = cx.new(|cx| Scribes::new(self.store.clone(), window, cx));
        let translation = cx.new(|cx| TranslationSettings::new(self.store.clone(), window, cx));
        let shortcuts = cx.new(|cx| Shortcuts::new(self.store.clone(), cx));
        let store = self.store.clone();
        let view = cx.new(|cx| {
            let mut settings = Settings::new(
                store,
                accounts,
                scribes,
                translation,
                shortcuts,
                section,
                cx,
            );
            if let Some((feature, why)) = question {
                settings.ask(feature, why);
            }
            settings
        });
        self.present(Dialog::Settings(view, closed), window, cx);
    }

    pub(super) fn turn_off(
        &mut self,
        feature: Feature,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = Call::Switch {
            feature,
            on: false,
            stop: false,
        };
        let answer = self.store.update(cx, |store, _| store.call(call));
        cx.spawn_in(window, async move |this, cx| {
            if let Err(CallFailed::Refused(error)) = answer.await
                && error.code == ErrorCode::Busy
            {
                let _ = this.update_in(cx, |s, w, cx| {
                    if s.layer.is_none() && s.store.read(cx).has(feature) {
                        s.settings(Section::Features, Some((feature, error.message)), w, cx);
                    }
                });
            }
        })
        .detach();
    }
}

impl Settings {
    fn new(
        store: Entity<Store>,
        accounts: Entity<Accounts>,
        scribes: Entity<Scribes>,
        translation: Entity<TranslationSettings>,
        shortcuts: Entity<Shortcuts>,
        section: Section,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = Feature::ALL
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let starts = cx.new(|cx| Starts::new(store.clone(), cx));
        Self {
            store,
            accounts,
            scribes,
            starts,
            translation,
            shortcuts,
            section,
            rows,
            scroll: ScrollHandle::new(),
            waiting: None,
            error: None,
            question: None,
            focused: None,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        match self.section {
            Section::Accounts => {
                drop(self.store.update(cx, |s, _| s.call(Call::LookForAccounts)));
                self.accounts.update(cx, |v, cx| v.focus(window, cx));
            }
            Section::Features => {
                let at = self
                    .question
                    .as_ref()
                    .and_then(|(f, _)| Feature::ALL.iter().position(|row| row == f));
                self.rows[at.unwrap_or_default()].focus(window, cx);
            }
            Section::Worktrees => self.starts.update(cx, |v, cx| v.focus(window, cx)),
            Section::Dictation => self.scribes.update(cx, |v, cx| v.focus(window, cx)),
            Section::Translation => self.translation.update(cx, |v, cx| v.focus(window, cx)),
            Section::Shortcuts => self.shortcuts.update(cx, |v, cx| v.focus(window, cx)),
        }
    }

    pub(super) fn put_away(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .sections(cx)
            .all(|(section, _)| section != self.section)
        {
            self.show(Section::Features, window, cx);
        }
    }

    fn sections(&self, cx: &App) -> impl Iterator<Item = (Section, &'static str)> + use<> {
        let store = self.store.read(cx);
        let own = [
            (Feature::Worktree, Section::Worktrees, "Worktrees"),
            (Feature::Dictation, Section::Dictation, "Dictation"),
            (Feature::Translate, Section::Translation, "Translation"),
        ];
        let own = own.map(|(of, section, name)| store.has(of).then_some((section, name)));
        [
            (Section::Accounts, "Accounts"),
            (Section::Features, "Features"),
        ]
        .into_iter()
        .chain(own.into_iter().flatten())
        .chain([(Section::Shortcuts, "Shortcuts")])
    }

    fn show(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if section != self.section {
            self.question = None;
        }
        self.section = section;
        self.focus(window, cx);
        cx.notify();
    }

    fn ask(&mut self, feature: Feature, why: String) {
        self.question = Some((feature, format!("{why} Press again to turn it off.").into()));
    }

    fn switch(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting.is_some() {
            return;
        }
        self.rows[at].focus(window, cx);
        let feature = Feature::ALL[at];
        let confirm = self.question.take().is_some_and(|(row, _)| row == feature);
        let answer = self.store.update(cx, |s, _| {
            let on = !s.has(feature);
            s.call(Call::Switch {
                feature,
                on,
                stop: confirm && !on,
            })
        });
        self.error = None;
        self.waiting = Some(cx.spawn(async move |this, cx| {
            let result = answer.await;
            let _ = this.update(cx, |s, cx| {
                s.waiting = None;
                s.error = match result {
                    Ok(Reply::Done) => None,
                    Err(CallFailed::Refused(error)) if error.code == ErrorCode::Busy => {
                        if s.section == Section::Features && s.store.read(cx).has(feature) {
                            s.ask(feature, error.message);
                        }
                        None
                    }
                    Err(error) => Some((at, error.to_string().into())),
                    _ => Some((at, "Couldn't change the setting. Try again.".into())),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn header(&self, first: bool, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let line = div().flex_none().flex().gap(px(8.)).items_center();
        let line = if first {
            line.child(ship(40.))
                .child(div().flex_1().t16().child("Choose your accounts"))
        } else {
            line.child(icon("icons/settings.svg", 20., p.text_2))
                .child(div().flex_1().t16().child("Settings"))
        };
        let line = line.child(
            button("close", "Close", Look::Ghost, cx)
                .debug_selector(|| "close settings".into())
                .px(px(6.))
                .child(keycap("Esc", cx))
                .on_click(|_, w, cx| w.dispatch_action(Box::new(keys::Back), cx)),
        );
        let sections = (!first).then(|| {
            let sections = self.sections(cx).map(|(section, name)| {
                button(name, name, Look::Ghost, cx)
                    .debug_selector(|| format!("section {name}"))
                    .px(px(8.))
                    .when(section == self.section, |d| {
                        d.bg(p.selected).text_color(p.text)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.show(section, w, cx)))
            });
            div().flex().flex_wrap().gap(px(4.)).children(sections)
        });
        let column = div().flex_none().flex().flex_col().gap(px(4.));
        column.child(line).children(sections)
    }

    fn row(&self, at: usize, feature: Feature, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let info = about(feature);
        let on = self.store.read(cx).has(feature);
        let fill = p.fill;
        let (text, ink) = match (&self.question, &self.error) {
            (Some((row, why)), _) if *row == feature => (why.clone(), p.text),
            (_, Some((row, why))) if *row == at => (why.clone(), p.fault),
            _ => (info.text.into(), p.text_2),
        };
        div()
            .id(("feature", at))
            .debug_selector(|| format!("feature {}", info.name))
            .flex()
            .items_center()
            .gap(px(12.))
            .p(px(10.))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[at])
            .hover(move |d| d.bg(fill))
            .child(check(usize::from(on), 1, cx).debug_selector(|| format!("{} {on}", info.name)))
            .child(icon(info.icon, 16., p.text_2))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium().child(info.name))
                    .child(
                        div()
                            .t12()
                            .text_color(ink)
                            .debug_selector(|| text.to_string())
                            .child(text),
                    ),
            )
            .when(!info.key.is_empty(), |d| {
                let shown = crate::shortcuts::display_for_default(info.key, cx);
                d.child(keycap_exact(shown, cx))
            })
            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                if click.click_count() < 2
                    || s.question.as_ref().is_none_or(|(row, _)| *row != feature)
                {
                    s.switch(at, w, cx);
                }
            }))
            .on_action(
                cx.listener(move |s, _: &keys::Up, w, cx| {
                    s.rows[at.saturating_sub(1)].focus(w, cx)
                }),
            )
            .on_action(cx.listener(move |s, _: &keys::Down, w, cx| {
                s.rows[(at + 1).min(s.rows.len() - 1)].focus(w, cx)
            }))
            .on_action(cx.listener(|s, _: &keys::First, w, cx| s.rows[0].focus(w, cx)))
            .on_action(
                cx.listener(|s, _: &keys::Last, w, cx| s.rows[s.rows.len() - 1].focus(w, cx)),
            )
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.question.take_if(|(f, _)| !self.store.read(cx).has(*f));
        let features = self.section == Section::Features;
        let first = !features && self.store.read(cx).search().is_none();
        let size = window.viewport_size();
        let p = cx.palette();
        let focused = self.rows.iter().position(|row| row.is_focused(window));
        if focused != self.focused
            && let Some(at) = focused
        {
            self.scroll.scroll_to_item(at + 1);
        }
        self.focused = focused;
        let body = match self.section {
            Section::Accounts => div().id("account settings").child(self.accounts.clone()),
            Section::Worktrees => div().id("worktree settings").child(self.starts.clone()),
            Section::Dictation => div().id("dictation settings").child(self.scribes.clone()),
            Section::Translation => div()
                .id("translation settings")
                .child(self.translation.clone()),
            Section::Shortcuts => div()
                .id("shortcut settings")
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.shortcuts.clone()),
            Section::Features => div()
                .id("features")
                .debug_selector(|| "features".into())
                .key_context(context::FEATURES)
                .track_scroll(&self.scroll)
                .pr(px(GUTTER))
                .child(div().text_color(p.text_2).pb(px(8.)).child("Turn off what you do not use. It leaves the window with its keys, and nothing is deleted."))
                .children(Feature::ALL.iter().enumerate().map(|(at, &feature)| self.row(at, feature, cx))),
        };
        div()
            .debug_selector(|| "settings dialog".into())
            .max_h(size.height - titled_top(window) - px(GUTTER))
            .p(px(GUTTER))
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(!first, |d| {
                d.on_action(cx.listener(|s, _: &keys::ShowSettings, w, cx| {
                    let mut after = s
                        .sections(cx)
                        .skip_while(|(section, _)| *section != s.section);
                    let next = after
                        .nth(1)
                        .map_or(Section::Accounts, |(section, _)| section);
                    s.show(next, w, cx);
                }))
            })
            .child(self.header(first, cx))
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body.min_h_0().overflow_y_scroll())
                    .when(features, |d| d.vertical_scrollbar(&self.scroll)),
            )
    }
}
