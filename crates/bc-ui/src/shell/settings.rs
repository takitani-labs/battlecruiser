mod agents;
mod links;
mod skills;
mod themes;

use super::accounts::{Accounts, check};
use super::dialog::{Dialog, titled_top};
use super::scribes::Scribes;
use super::shortcuts::Shortcuts;
use super::starts::Starts;
use super::translation::TranslationSettings;
use super::view::{Layout, Opened, TabSwitch};
use super::*;
use crate::features::{About, about};
use crate::login::Login;
use crate::pane::AgentView;
use crate::picker::{Choice, Picker, PickerEvent, Symbol};
use crate::store::CallFailed;
use crate::theme::{self, CARD, CONTROL, Fonts, GUTTER, Messages, Scheme, Width};
use crate::widgets::{Focusable as _, button, keycap, keycap_exact, keycap_on_primary, ring, ship};
use agents::AgentSettings;
use bc_proto::{Call, ErrorCode, Reply};
use gpui::{
    ClickEvent, DismissEvent, RenderImage, ScrollHandle, SharedString, Stateful, WeakEntity, img,
};
use gpui_component::{Theme, scroll::ScrollableElement as _};
use links::LinkSettings;
use skills::SkillSettings;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Section {
    Accounts,
    Features,
    Layout,
    Themes,
    Worktrees,
    Dictation,
    Translation,
    Links,
    Agents,
    Skills,
    #[cfg(unix)]
    Machines,
    Shortcuts,
}

impl Section {
    const fn name(self) -> &'static str {
        match self {
            Self::Accounts => "Accounts",
            Self::Features => "Features",
            Self::Layout => "Layout",
            Self::Themes => "Themes",
            Self::Worktrees => "Worktrees",
            Self::Dictation => "Dictation",
            Self::Translation => "Translation",
            Self::Links => "Inbox",
            Self::Agents => "Agents",
            Self::Skills => "Skills",
            #[cfg(unix)]
            Self::Machines => "Machines",
            Self::Shortcuts => "Shortcuts",
        }
    }

    const fn icon(self) -> &'static str {
        match self {
            Self::Accounts => "icons/user.svg",
            Self::Features => "icons/settings-2.svg",
            Self::Layout => "icons/layout-dashboard.svg",
            Self::Themes => "icons/palette.svg",
            Self::Worktrees => "bc/worktree.svg",
            Self::Dictation => "bc/microphone.svg",
            Self::Translation => "bc/translate.svg",
            Self::Links => "bc/inbox.svg",
            Self::Agents => "bc/branches.svg",
            Self::Skills => "bc/yamato.svg",
            #[cfg(unix)]
            Self::Machines => "icons/network.svg",
            Self::Shortcuts => "bc/keyboard.svg",
        }
    }

    fn is_form(self) -> bool {
        !matches!(
            self,
            Self::Accounts | Self::Features | Self::Layout | Self::Themes | Self::Shortcuts
        )
    }
}

/// Logical groups for `Feature::ALL`, matching its contiguous order.
const FEATURE_GROUPS: [(&str, std::ops::Range<usize>); 4] = [
    ("Thread panel", 0..8),
    ("Workflow and tools", 8..18),
    ("Threads and suggestions", 18..23),
    ("Updates", 23..Feature::ALL.len()),
];

/// Direct-child index of feature row `at` inside the scrollable Features list (intro + group headers + rows).
fn feature_scroll_index(at: usize) -> usize {
    let headers = FEATURE_GROUPS
        .iter()
        .filter(|(_, range)| range.start <= at)
        .count();
    1 + headers + at
}

const fn is_sub_feature(feature: Feature) -> bool {
    matches!(feature, Feature::HtmlInBrowser | Feature::HidePrivateTabs)
}

/// Switch to a compact top strip when the sidebar or its last row would not fit.
const SIDEBAR_MIN_WIDTH: f32 = 760.;
const SIDEBAR_MIN_HEIGHT: f32 = 460.;

const LAYOUT: [About; 2] = [
    About {
        name: "Group by project",
        icon: "icons/folder.svg",
        key: "",
        text: "Click a project in the sidebar to fold or unfold its open threads. Drag to reorder.",
    },
    About {
        name: "Tabs",
        icon: "icons/gallery-vertical-end.svg",
        key: "",
        text: "Show the current project's threads as tabs above the conversation. Drag to reorder.",
    },
];

#[derive(Clone, Copy, PartialEq)]
enum Use {
    Text,
    Code,
}

impl Use {
    fn name(self) -> &'static str {
        match self {
            Self::Text => "Text font",
            Self::Code => "Code font",
        }
    }

    fn own(self) -> &'static str {
        match self {
            Self::Text => theme::UI_FONT,
            Self::Code => theme::MONO_FONT,
        }
    }

    fn of(self, fonts: &mut Fonts) -> &mut Option<SharedString> {
        match self {
            Self::Text => &mut fonts.text,
            Self::Code => &mut fonts.code,
        }
    }
}

/// `None` is our own.
type FontPicker = Picker<Option<SharedString>>;

struct Examples {
    dark: bool,
    pictures: [Option<Arc<RenderImage>>; 2],
    _load: Task<()>,
}

pub(super) struct Settings {
    shell: WeakEntity<Shell>,
    store: Entity<Store>,
    pub accounts: Entity<Accounts>,
    scribes: Entity<Scribes>,
    starts: Entity<Starts>,
    translation: Entity<TranslationSettings>,
    links: Entity<LinkSettings>,
    agents: Entity<AgentSettings>,
    skills: Entity<SkillSettings>,
    #[cfg(unix)]
    machines: Option<Entity<machines::MachineSettings>>,
    shortcuts: Entity<Shortcuts>,
    section: Section,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    waiting: Option<Task<()>>,
    /// Why this row did not switch.
    error: Option<(usize, SharedString)>,
    question: Option<(Feature, SharedString)>,
    focused: Option<usize>,
    examples: Option<Examples>,
    /// Stands in place of the layout while somebody chooses a font.
    picker: Option<(Entity<FontPicker>, Subscription)>,
    /// With whether it is on.
    login: Option<(Login, bool)>,
    login_error: Option<String>,
}

impl Shell {
    pub(super) fn choose_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = true;
        self.settings(Section::Accounts, None, window, cx);
    }

    pub(super) fn settings(
        &mut self,
        section: Section,
        refusal: Option<(Feature, bc_proto::CallError)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |p, cx| p.close_picker(window, cx));
        let (shell, store) = (cx.weak_entity(), self.store.clone());
        let view = cx.new(|cx| {
            let mut settings = Settings::new(shell, store, section, window, cx);
            settings.login = self.login.clone().map(|login| {
                let on = login.is_on();
                (login, on)
            });
            #[cfg(unix)]
            if !settings.store.read(cx).is_remote()
                && let Some(fleet) = self.fleet.clone()
            {
                settings.machines =
                    Some(cx.new(|cx| machines::MachineSettings::new(fleet, window, cx)));
            }
            if let Some((feature, error)) = refusal {
                if error.code == ErrorCode::Busy {
                    settings.ask(feature, error.message);
                } else if let Some(at) = Feature::ALL.iter().position(|f| *f == feature) {
                    settings.error = Some((at, error.message.into()));
                }
            }
            settings
        });
        let settings = view.clone();
        let closed = cx.subscribe_in(
            &view.read(cx).accounts.clone(),
            window,
            move |s, accounts, _: &DismissEvent, w, cx| {
                if accounts.read(cx).first_saved {
                    settings.update(cx, |v, cx| v.show(Section::Layout, w, cx));
                } else {
                    s.dismiss(w, cx);
                }
            },
        );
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
                && (error.code == ErrorCode::Busy
                    || (feature == Feature::Terminal && error.code == ErrorCode::Denied))
            {
                let _ = this.update_in(cx, |s, w, cx| {
                    if s.layer.is_none() && s.store.read(cx).has(feature) {
                        s.settings(Section::Features, Some((feature, error)), w, cx);
                    }
                });
            }
        })
        .detach();
    }
}

impl Settings {
    fn new(
        shell: WeakEntity<Shell>,
        store: Entity<Store>,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = (0..Feature::ALL.len().max(LAYOUT.len()).max(Scheme::ALL.len()))
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let scroll = ScrollHandle::new();
        cx.on_release(|s, cx| s.clear_examples(None, cx)).detach();
        let starts = cx.new(|cx| Starts::new(store.clone(), cx));
        Self {
            accounts: cx.new(|cx| Accounts::new(store.clone(), window, cx)),
            scribes: cx.new(|cx| Scribes::new(store.clone(), window, cx)),
            translation: cx.new(|cx| TranslationSettings::new(store.clone(), window, cx)),
            links: cx.new(|cx| LinkSettings::new(store.clone(), window, cx)),
            agents: cx.new(|cx| AgentSettings::new(store.clone(), window, cx)),
            skills: cx.new(|cx| SkillSettings::new(store.clone(), scroll.clone(), cx)),
            #[cfg(unix)]
            machines: None,
            shortcuts: cx.new(|cx| Shortcuts::new(shell.clone(), store.clone(), cx)),
            shell,
            store,
            starts,
            section,
            rows,
            scroll,
            waiting: None,
            error: None,
            question: None,
            focused: None,
            examples: None,
            picker: None,
            login: None,
            login_error: None,
        }
    }

    fn clear_examples(&mut self, mut window: Option<&mut Window>, cx: &mut App) {
        if let Some(examples) = self.examples.take() {
            for picture in examples.pictures.into_iter().flatten() {
                cx.drop_image(picture, window.as_deref_mut());
            }
        }
    }

    fn update_examples(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = Theme::global(cx).mode.is_dark();
        let show = self.section == Section::Layout;
        if self.examples.as_ref().map(|e| e.dark) == show.then_some(dark) {
            return;
        }
        self.clear_examples(Some(window), cx);
        if !show {
            return;
        }
        let files: [&[u8]; 2] = if dark {
            [
                include_bytes!("../../assets/layout/group-dark.png"),
                include_bytes!("../../assets/layout/tabs-dark.png"),
            ]
        } else {
            [
                include_bytes!("../../assets/layout/group-light.png"),
                include_bytes!("../../assets/layout/tabs-light.png"),
            ]
        };
        let decode = cx.background_spawn(async move {
            files.map(|file| {
                image::load_from_memory(file)
                    .ok()
                    .map(crate::picture::drawable)
            })
        });
        self.examples = Some(Examples {
            dark,
            pictures: [None, None],
            _load: cx.spawn(async move |this, cx| {
                let pictures = decode.await;
                let _ = this.update(cx, |s, cx| {
                    if let Some(examples) = &mut s.examples {
                        examples.pictures = pictures;
                        cx.notify();
                    }
                });
            }),
        });
    }

    pub(super) fn choosing_layout(&self, cx: &App) -> bool {
        self.accounts.read(cx).first_saved
    }

    pub(super) fn has_sections(&self, cx: &App) -> bool {
        let switches = matches!(
            self.section,
            Section::Features | Section::Layout | Section::Themes
        );
        !(self.choosing_layout(cx) || !switches && self.store.read(cx).search().is_none())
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
                    .and_then(|(f, _)| Feature::ALL.iter().position(|row| row == f))
                    .or_else(|| self.error.as_ref().map(|(at, _)| *at));
                self.rows[at.unwrap_or_default()].focus(window, cx);
            }
            Section::Layout => self.rows[0].focus(window, cx),
            Section::Themes => {
                let at = Scheme::ALL.iter().position(|&s| s == cx.palette().scheme);
                self.rows[at.unwrap_or_default()].focus(window, cx);
            }
            Section::Worktrees => self.starts.update(cx, |v, cx| v.focus(window, cx)),
            Section::Dictation => self.scribes.update(cx, |v, cx| v.focus(window, cx)),
            Section::Translation => self.translation.update(cx, |v, cx| v.focus(window, cx)),
            Section::Links => self.links.update(cx, |v, cx| v.focus(window, cx)),
            Section::Agents => self.agents.update(cx, |v, cx| v.focus(window, cx)),
            Section::Skills => self.skills.update(cx, |v, cx| v.focus(window, cx)),
            #[cfg(unix)]
            Section::Machines => {
                if let Some(machines) = &self.machines {
                    machines.update(cx, |v, cx| v.focus(window, cx));
                }
            }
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
            (Feature::Agents, Section::Agents, "Agents"),
            (Feature::Agents, Section::Skills, "Skills"),
            #[cfg(unix)]
            (Feature::Machines, Section::Machines, "Machines"),
            (Feature::Links, Section::Links, "Inbox"),
        ];
        let own = own.map(|(of, section, name)| {
            #[cfg(unix)]
            if of == Feature::Machines && self.machines.is_none() {
                return None;
            }
            store.has(of).then_some((section, name))
        });
        [
            (Section::Accounts, "Accounts"),
            (Section::Features, "Features"),
            (Section::Layout, "Layout"),
            (Section::Themes, "Themes"),
        ]
        .into_iter()
        .chain(own.into_iter().flatten())
        .chain([(Section::Shortcuts, "Shortcuts")])
    }

    fn show(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if section != self.section {
            #[cfg(unix)]
            if self.section == Section::Machines
                && let Some(view) = &self.machines
            {
                view.update(cx, |v, _| v.cancel_test());
            }
            self.question = None;
            self.scroll.set_offset(Default::default());
        }
        self.section = section;
        self.picker = None;
        self.focused = None;
        self.focus(window, cx);
        cx.notify();
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sections: Vec<_> = self.sections(cx).map(|(section, _)| section).collect();
        let Some(at) = sections.iter().position(|section| *section == self.section) else {
            return;
        };
        let next = if forward {
            (at + 1) % sections.len()
        } else {
            (at + sections.len() - 1) % sections.len()
        };
        self.show(sections[next], window, cx);
    }

    fn ask(&mut self, feature: Feature, why: String) {
        self.question = Some((feature, format!("{why} Press again to turn it off.").into()));
    }

    fn last(&self) -> usize {
        if self.section == Section::Layout {
            LAYOUT.len() - 1
        } else {
            Feature::ALL.len() - 1
        }
    }

    fn switch(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.section == Section::Layout {
            self.rows[at].focus(window, cx);
            let change = |layout: &mut Layout| {
                if at == 0 {
                    layout.grouped = !layout.grouped;
                } else {
                    layout.tabs = !layout.tabs;
                }
            };
            return self.list_again(change, window, cx);
        }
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

    fn agent_views(&self, now: AgentView, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let choices = AgentView::ALL.map(|view| {
            let name = view.name();
            button(name, name, Look::Secondary, cx)
                .debug_selector(|| format!("default {name} {}", view == now))
                .when(view == now, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, w, cx| {
                    let _ = s.shell.update(cx, |shell, cx| {
                        shell.threads.update(cx, |list, _| {
                            Arc::make_mut(&mut list.layout).agent_view = view;
                        });
                        shell.pane.update(cx, |pane, cx| {
                            pane.default_view = view;
                            cx.notify();
                        });
                        shell.save_view_now(w, cx);
                    });
                    cx.notify();
                }))
        });
        Self::option(
            "Default agent view",
            format!("For new threads. {}", now.description()),
            div().children(choices),
            cx,
        )
    }

    fn list_again(
        &mut self,
        change: impl FnOnce(&mut Layout),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.shell.update(cx, |s, cx| {
            let query = s.filter.read(cx).value();
            let showing = s.pane.read(cx).showing();
            s.threads.update(cx, |list, cx| {
                change(Arc::make_mut(&mut list.layout));
                list.sync(&query, cx);
                list.select(showing, true, cx);
            });
            s.save_view_now(window, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn opened(&self, now: Opened, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let choices = Opened::ALL.map(|opened| {
            let name = opened.name();
            button(name, name, Look::Secondary, cx)
                .debug_selector(|| format!("opened {name} {}", opened == now))
                .when(opened == now, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.list_again(|layout| layout.opened = opened, w, cx)
                }))
        });
        let choices = div().children(choices);
        Self::option("Threads opened by agents", now.description(), choices, cx)
    }

    fn choose_width(&mut self, width: Width, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |s, cx| {
            s.threads.update(cx, |list, _| {
                Arc::make_mut(&mut list.layout).width = width;
            });
            cx.set_global(width);
            s.save_view_now(window, cx);
        });
        // The conversation behind it is drawn from a cache.
        cx.refresh_windows();
    }

    fn widths(&self, now: Width, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let choices = Width::ALL.map(|width| {
            let name = width.name();
            button(name, name, Look::Secondary, cx)
                .debug_selector(|| format!("width {name} {}", width == now))
                .when(width == now, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, w, cx| s.choose_width(width, w, cx)))
        });
        let about = "Full uses all the room beside the sidebar.";
        Self::option("Conversation width", about, div().children(choices), cx)
    }

    fn choose_messages(&mut self, how: Messages, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.shell.update(cx, |s, cx| {
            s.threads.update(cx, |list, _| {
                Arc::make_mut(&mut list.layout).messages = how;
            });
            cx.set_global(how);
            s.save_view_now(window, cx);
        });
        cx.refresh_windows();
    }

    fn messages(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let now = Messages::now(cx);
        let choices = Messages::ALL.map(|how| {
            let name = how.name();
            button(name, name, Look::Secondary, cx)
                .debug_selector(|| format!("messages {name} {}", how == now))
                .when(how == now, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, w, cx| s.choose_messages(how, w, cx)))
        });
        let about = "Full width fills the row and starts at the left.";
        Self::option("Your messages", about, div().children(choices), cx)
    }

    fn open_at_login(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some((login, now)) = &mut self.login {
            self.login_error = login.set(on).err().map(|e| e.to_string());
            *now = login.is_on();
            cx.notify();
        }
    }

    fn at_login(&self, cx: &Context<Self>) -> Option<Div> {
        let p = cx.palette();
        let now = self.login.as_ref()?.1;
        let choices = [(true, "On"), (false, "Off")].map(|(on, name)| {
            button(("at-login", usize::from(on)), name, Look::Secondary, cx)
                .debug_selector(|| format!("at login {name} {}", on == now))
                .when(on == now, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, _, cx| s.open_at_login(on, cx)))
        });
        let about = match &self.login_error {
            Some(why) => format!("Couldn't change this: {why}"),
            None => "Opens this window when you log in. The daemon starts with it, so your phone gets through after a reboot.".into(),
        };
        let choices = div().children(choices);
        Some(Self::option("Open at login", about, choices, cx))
    }

    fn fonts(&self, cx: &App) -> Fonts {
        let shell = self.shell.upgrade();
        shell.map_or_else(Fonts::default, |s| {
            s.read(cx).threads.read(cx).layout.fonts.clone()
        })
    }

    fn set_fonts(&mut self, mut fonts: Fonts, window: &mut Window, cx: &mut Context<Self>) {
        theme::set_fonts(&mut fonts, cx);
        let _ = self.shell.update(cx, |s, cx| {
            s.threads.update(cx, |list, _| {
                Arc::make_mut(&mut list.layout).fonts = fonts;
            });
            s.save_view_now(window, cx);
        });
        cx.refresh_windows();
    }

    fn pick_font(&mut self, of: Use, window: &mut Window, cx: &mut Context<Self>) {
        let now = of.of(&mut self.fonts(cx)).clone();
        let choice = |value: Option<SharedString>| Choice {
            symbol: Symbol::None,
            label: value.clone().unwrap_or(of.own().into()),
            detail: if value.is_none() { "Default" } else { "" }.into(),
            note: SharedString::default(),
            action: None,
            current: value == now,
            off: false,
            value,
        };
        // Those with a dot are names that only GPUI knows.
        let others = cx.text_system().all_font_names().into_iter();
        let others = others.filter(|name| !name.starts_with('.') && name != of.own());
        let choices: Vec<_> = std::iter::once(None)
            .chain(others.map(|name| Some(name.into())))
            .map(choice)
            .collect();
        let at = choices.iter().position(|c| c.current).unwrap_or(0);
        let picker = cx.new(|cx| Picker::new(of.name(), 608., choices, at, window, cx));
        picker.update(cx, |picker, cx| picker.focus(window, cx));
        let told = cx.subscribe_in(&picker, window, move |s, picker, event, w, cx| {
            if let PickerEvent::Picked(name) = event {
                if let (Use::Code, Some(name)) = (of, name)
                    && !theme::is_even(name, cx)
                {
                    let why = format!("The letters of {name} are not all equally wide. Code needs a monospaced font.");
                    return picker.update(cx, |picker, cx| picker.set_note(why, cx));
                }
                let mut fonts = s.fonts(cx);
                *of.of(&mut fonts) = name.clone();
                s.set_fonts(fonts, w, cx);
            }
            s.picker = None;
            s.focus(w, cx);
            cx.notify();
        });
        self.picker = Some((picker, told));
        cx.notify();
    }

    fn option(
        name: impl Into<SharedString>,
        text: impl Into<SharedString>,
        control: Div,
        cx: &App,
    ) -> Div {
        div()
            .p(px(10.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child(div().medium().child(name.into()))
                    .child(
                        div()
                            .t12()
                            .text_color(cx.palette().text_2)
                            .child(text.into()),
                    ),
            )
            .child(control.flex().items_center().gap(px(4.)))
    }

    fn font_rows(&self, cx: &Context<Self>) -> [Div; 3] {
        let mut fonts = self.fonts(cx);
        let font = |of: Use, text, fonts: &mut Fonts| {
            let name = of.of(fonts).clone().unwrap_or(of.own().into());
            let control = button(of.name(), name.clone(), Look::Secondary, cx)
                .debug_selector(|| format!("{} {name}", of.name()))
                .on_click(cx.listener(move |s, _, w, cx| s.pick_font(of, w, cx)));
            Self::option(of.name(), text, div().child(control), cx)
        };
        let step = |up: bool, sign| {
            let size = fonts.step(up);
            button(sign, sign, Look::Secondary, cx)
                .debug_selector(|| format!("text size {sign}"))
                .when(size.is_none(), |d| d.text_color(cx.palette().text_3))
                .on_click(cx.listener(move |s, _, w, cx| {
                    let mut fonts = s.fonts(cx);
                    if let Some(size) = fonts.step(up) {
                        fonts.size = size;
                        s.set_fonts(fonts, w, cx);
                    }
                }))
        };
        let size = div()
            .debug_selector(|| format!("text size {}", fonts.size))
            .w(px(48.))
            .text_center()
            .figures()
            .child(format!("{} px", fonts.size));
        let size = div()
            .child(step(false, "−"))
            .child(size)
            .child(step(true, "+"));
        let about = "For the conversation, code, changes and the terminal.";
        [
            font(Use::Text, "For the whole window.", &mut fonts),
            font(Use::Code, "Also for the terminal.", &mut fonts),
            Self::option("Text size", about, size, cx),
        ]
    }

    fn close_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        button("close", "Close", Look::Ghost, cx)
            .debug_selector(|| "close settings".into())
            .px(px(6.))
            .child(keycap("Esc", cx))
            .on_click(|_, w, cx| w.dispatch_action(Box::new(keys::Back), cx))
    }

    fn nav_item(&self, section: Section, name: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let active = section == self.section;
        let fill = p.fill;
        let text = p.text;
        div()
            .id(name)
            .debug_selector(|| format!("section {name}"))
            .h(px(34.))
            .w_full()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(CONTROL))
            .t13()
            .focus_stop(cx)
            .when(active, |d| d.bg(p.selected).text_color(p.text).medium())
            .when(!active, |d| {
                d.text_color(p.text_2)
                    .hover(move |s| s.bg(fill).text_color(text))
            })
            .child(icon(
                section.icon(),
                16.,
                if active { p.text } else { p.text_3 },
            ))
            .child(div().cut().child(name))
            .on_click(cx.listener(move |s, _, w, cx| s.show(section, w, cx)))
    }

    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let sections: Vec<_> = self.sections(cx).collect();
        let divider = || div().my(px(6.)).mx(px(4.)).h(px(1.)).bg(p.line);
        let mut items = Vec::new();
        let mut separated_tools = false;
        for (section, name) in sections {
            let tool = section.is_form();
            if matches!(section, Section::Shortcuts) || (tool && !separated_tools) {
                items.push(divider().into_any_element());
                separated_tools |= tool;
            }
            items.push(self.nav_item(section, name, cx).into_any_element());
        }
        div()
            .debug_selector(|| "settings sidebar".into())
            .w(px(200.))
            .flex_none()
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.line)
            .rounded_tl(px(CARD - 1.))
            .rounded_bl(px(CARD - 1.))
            .p(px(12.))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(12.))
                    .child(icon("icons/settings.svg", 18., p.text_2))
                    .child(div().t16().child("Settings")),
            )
            .child(
                div()
                    .id("settings navigation")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(px(2.)).children(items)),
            )
            .child(
                div()
                    .flex_none()
                    .pt(px(12.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .t12()
                    .text_color(p.text_3)
                    .child(keycap("Ctrl+Tab", cx))
                    .child("Switch tab"),
            )
    }

    fn header(&self, first: bool, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let line = div().flex_none().flex().gap(px(8.)).items_center();
        if self.choosing_layout(cx) {
            return line.child(ship(40.)).child(
                div().child(div().t16().child("Choose your layout")).child(
                    div()
                        .t12()
                        .text_color(p.text_2)
                        .child("You can change both options later in Settings."),
                ),
            );
        }
        let line = if first {
            line.child(ship(40.))
                .child(div().flex_1().t16().child("Choose your accounts"))
        } else {
            line.child(icon("icons/settings.svg", 20., p.text_2))
                .child(div().flex_1().t16().child("Settings"))
        };
        let line = line.child(self.close_button(cx));
        let sections = (!first).then(|| {
            let sections = self.sections(cx).map(|(section, name)| {
                button(name, name, Look::Ghost, cx)
                    .debug_selector(|| format!("section {name}"))
                    .px(px(6.))
                    .when(section == self.section, |d| {
                        d.bg(p.selected).text_color(p.text)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.show(section, w, cx)))
            });
            div().flex().flex_wrap().gap(px(2.)).children(sections)
        });
        let column = div().flex_none().flex().flex_col().gap(px(4.));
        column.child(line).children(sections)
    }

    fn row(&self, at: usize, info: &About, on: bool, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        let kind = if self.section == Section::Layout {
            "layout"
        } else {
            "feature"
        };
        let fill = p.fill;
        let (text, ink) = match (&self.question, &self.error) {
            (Some((row, why)), _) if *row == Feature::ALL[at] => (why.clone(), p.text),
            (_, Some((row, why))) if self.section == Section::Features && *row == at => {
                (why.clone(), p.fault)
            }
            _ => (info.text.into(), p.text_2),
        };
        let label = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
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
            });
        let indented = self.section == Section::Features && is_sub_feature(Feature::ALL[at]);
        div()
            .id((kind, at))
            .debug_selector(|| format!("{kind} {}", info.name))
            .px(px(10.))
            .py(px(if self.section == Section::Features {
                7.
            } else {
                10.
            }))
            .when(indented, |d| d.ml(px(20.)))
            .rounded(px(CONTROL))
            .focus_stop(cx)
            .track_focus(&self.rows[at])
            .hover(move |d| d.bg(fill))
            .child(label)
            .when_some(self.examples.as_ref(), |d, examples| {
                let mut area = div()
                    .relative()
                    .w_full()
                    .rounded(px(CONTROL))
                    .shadow(vec![ring(p.line, 1., false)]);
                area.style().aspect_ratio = Some(560. / 176.);
                let look = if examples.dark { "dark" } else { "light" };
                let picture = examples.pictures[at].as_ref().map(|picture| {
                    img(picture.clone())
                        .debug_selector(|| format!("{} {look} preview", info.name))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded(px(CONTROL))
                });
                d.flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .py(px(12.))
                    .child(div().w(px(560.)).max_w_full().child(area.children(picture)))
            })
            .on_click(cx.listener(move |s, click: &ClickEvent, w, cx| {
                let asked = s.question.as_ref().map(|(row, _)| *row);
                if click.click_count() < 2 || asked != Some(Feature::ALL[at]) {
                    s.switch(at, w, cx);
                }
            }))
            .on_action(
                cx.listener(move |s, _: &keys::Up, w, cx| {
                    s.rows[at.saturating_sub(1)].focus(w, cx)
                }),
            )
            .on_action(cx.listener(move |s, _: &keys::Down, w, cx| {
                s.rows[(at + 1).min(s.last())].focus(w, cx)
            }))
            .on_action(cx.listener(|s, _: &keys::First, w, cx| s.rows[0].focus(w, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, w, cx| s.rows[s.last()].focus(w, cx)))
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.question.take_if(|(f, _)| !self.store.read(cx).has(*f));
        self.update_examples(window, cx);
        let choosing = self.choosing_layout(cx);
        let switches = matches!(
            self.section,
            Section::Features | Section::Layout | Section::Themes
        );
        let first = choosing || !switches && self.store.read(cx).search().is_none();
        let size = window.viewport_size();
        let focused = self.rows.iter().position(|row| row.is_focused(window));
        if focused != self.focused
            && let Some(at) = focused
        {
            let item = match self.section {
                Section::Themes => at / themes::COLUMNS,
                Section::Features => feature_scroll_index(at),
                // The first focusable row comes after the font and width controls.
                Section::Layout if self.focused.is_none() => 0,
                _ => at + usize::from(!choosing),
            };
            self.scroll.scroll_to_item(item);
            // Before its first frame the list has no size, and it does not scroll.
            if self.scroll.bounds().is_empty() {
                cx.defer_in(window, move |s, _, cx| {
                    s.scroll.scroll_to_item(item);
                    cx.notify();
                });
            }
        }
        self.focused = focused;
        let p = cx.palette();
        let body = match self.section {
            Section::Accounts => div().id("account settings").child(self.accounts.clone()),
            Section::Layout if let Some((picker, _)) = &self.picker => {
                div().id("fonts").child(picker.clone())
            }
            Section::Layout => {
                let shell = self.shell.upgrade();
                let layout = shell.as_ref().map(|s| &s.read(cx).threads.read(cx).layout);
                let on = layout.map_or([false; 2], |l| [l.grouped, l.tabs]);
                let width = layout.map_or(Width::default(), |l| l.width);
                let opened = layout.map_or(Opened::default(), |l| l.opened);
                let store = self.store.read(cx);
                let agents = store.has(Feature::Agents) && store.has(Feature::Subagents);
                div()
                    .id("layout")
                    .debug_selector(|| "layout".into())
                    .key_context(context::FEATURES)
                    .track_scroll(&self.scroll)
                    .pr(px(GUTTER))
                    .when(!choosing, |d| {
                        d.child(
                            div()
                                .when(self.store.read(cx).has(Feature::Terminal), |d| {
                                    d.child(self.agent_views(
                                        layout.map(|l| l.agent_view).unwrap_or_default(),
                                        cx,
                                    ))
                                })
                                .children(self.font_rows(cx))
                                .child(self.widths(width, cx))
                                .child(self.messages(cx))
                                .child(tab_switch_option(self.shell.clone(), cx))
                                .when(agents, |d| d.child(self.opened(opened, cx)))
                                .children(self.at_login(cx)),
                        )
                    })
                    .children(
                        LAYOUT
                            .iter()
                            .enumerate()
                            .map(|(at, info)| self.row(at, info, on[at], cx)),
                    )
            }
            Section::Themes => self.themes(cx),
            Section::Worktrees => div().id("worktree settings").child(self.starts.clone()),
            Section::Dictation => div().id("dictation settings").child(self.scribes.clone()),
            Section::Translation => div()
                .id("translation settings")
                .child(self.translation.clone()),
            Section::Links => div().id("links settings").child(self.links.clone()),
            Section::Agents => div().id("agent settings").child(self.agents.clone()),
            Section::Skills => div().id("skill settings").child(self.skills.clone()),
            #[cfg(unix)]
            Section::Machines => div().id("machine settings").children(self.machines.clone()),
            Section::Shortcuts => div()
                .id("shortcut settings")
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.shortcuts.clone()),
            Section::Features => {
                let store = self.store.read(cx);
                let mut children = Vec::new();
                children.push(
                    div()
                        .text_color(p.text_2)
                        .pb(px(6.))
                        .child("Turn off what you do not use. It leaves the window with its keys, and nothing is deleted.")
                        .into_any_element(),
                );
                for (group_index, (title, range)) in FEATURE_GROUPS.iter().enumerate() {
                    let total = range.len();
                    let enabled = Feature::ALL[range.clone()]
                        .iter()
                        .filter(|&&f| store.has(f))
                        .count();
                    let heading = div()
                        .debug_selector(move || format!("feature group {title}"))
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.))
                        .pt(px(if group_index == 0 { 4. } else { 12. }))
                        .pb(px(4.))
                        .when(group_index > 0, |d| {
                            d.mt(px(10.)).border_t_1().border_color(p.line)
                        })
                        .child(div().t12().bold().text_color(p.text_2).child(*title))
                        .child(
                            div()
                                .t12()
                                .figures()
                                .text_color(p.text_3)
                                .child(format!("{enabled} of {total} on")),
                        );
                    children.push(heading.into_any_element());
                    for at in range.clone() {
                        let feature = Feature::ALL[at];
                        children.push(
                            self.row(at, &about(feature), store.has(feature), cx)
                                .into_any_element(),
                        );
                    }
                }
                div()
                    .id("features")
                    .debug_selector(|| "features".into())
                    .key_context(context::FEATURES)
                    .track_scroll(&self.scroll)
                    .pr(px(GUTTER))
                    .children(children)
            }
        };
        let form = self.section.is_form();
        let body = body.when(form, |d| d.track_scroll(&self.scroll).pr(px(GUTTER)));
        let avail = size.height - titled_top(window) - px(GUTTER);
        let wide = !first && size.width >= px(SIDEBAR_MIN_WIDTH) && avail >= px(SIDEBAR_MIN_HEIGHT);
        let root = div()
            .debug_selector(|| "settings dialog".into())
            .max_h(avail)
            .when(choosing, |d| {
                d.key_context(context::CHOOSE_LAYOUT)
                    .on_action(|_: &keys::Pick, w, cx| {
                        if !keys::held(cx) {
                            w.dispatch_action(Box::new(keys::Back), cx);
                        }
                    })
            })
            .when(!first, |d| {
                d.on_action(cx.listener(|s, _: &keys::ShowSettings, w, cx| s.step(true, w, cx)))
                    .on_action(cx.listener(|s, _: &keys::NextThread, w, cx| s.step(true, w, cx)))
                    .on_action(
                        cx.listener(|s, _: &keys::PreviousThread, w, cx| s.step(false, w, cx)),
                    )
            });
        let content = div()
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .child(body.min_h_0().overflow_y_scroll())
            .when((switches || form) && self.picker.is_none(), |d| {
                d.vertical_scrollbar(&self.scroll)
            });
        if wide {
            let section_bar = div()
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .px(px(20.))
                .py(px(12.))
                .border_b_1()
                .border_color(p.line)
                .child(div().t16().child(self.section.name()))
                .child(self.close_button(cx));
            root.min_h(avail.min(px(620.)))
                .flex()
                .child(self.sidebar(cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(section_bar)
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .px(px(20.))
                                .py(px(14.))
                                .child(content.flex_1()),
                        ),
                )
        } else {
            root.p(px(GUTTER))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(self.header(first, cx))
                .child(content)
                .when(choosing, |d| {
                    d.child(
                        div().flex_none().flex().justify_end().child(
                            button("continue", "Continue", Look::Primary, cx)
                                .debug_selector(|| "continue layout".into())
                                .child(keycap_on_primary("Ctrl+Enter", true, cx))
                                .on_click(|_, w, cx| w.dispatch_action(Box::new(keys::Back), cx)),
                        ),
                    )
                })
        }
    }
}

pub(super) fn tab_switch_option<V: 'static>(shell: WeakEntity<Shell>, cx: &Context<V>) -> Div {
    let p = cx.palette();
    let now = shell.upgrade().map_or_else(TabSwitch::default, |s| {
        s.read(cx).threads.read(cx).layout.tab_switch
    });
    let key = crate::shortcuts::key_of(crate::shortcuts::Command::NextThread, cx);
    let choices = TabSwitch::ALL.into_iter().enumerate().map(|(at, mode)| {
        let name = mode.name();
        let shell = shell.clone();
        button(("tab-switch", at), name, Look::Secondary, cx)
            .debug_selector(|| format!("tab switch {name} {}", mode == now))
            .when(mode == now, |d| d.bg(p.selected).text_color(p.text))
            .on_click(cx.listener(move |_, _, w, cx| {
                let _ = shell.update(cx, |s, cx| s.set_tab_switch(mode, w, cx));
                cx.notify();
            }))
    });
    Settings::option(
        format!("{key} behavior"),
        now.description(),
        div().children(choices),
        cx,
    )
}

#[cfg(test)]
mod tests;
