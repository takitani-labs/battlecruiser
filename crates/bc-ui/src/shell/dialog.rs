use super::add_project::AddProject;
use super::browser_tabs::BrowserTabs;
use super::closed::{self, Closed};
use super::closing::Refused;
use super::folders::Finder;
use super::phone::PhoneView;
use super::resume::Stopped;
use super::sessions::{self, Next, Sessions};
use super::settings::Settings;
use super::*;
use crate::conflicts::{self, Conflict};
use crate::format::{age, counted, now, short_path};
use crate::link::Down;
use crate::picker::{Choice, Picker, PickerEvent, Symbol};
use crate::rank;
use crate::store::{CallFailed, Link};
use crate::theme::{AROUND, GUTTER};
use crate::widgets::{
    Look, ROW, button, dialog, field, icon, input, keycap, keycap_exact, waiting,
};
use bc_proto::{Call, Reply};
use gpui::{AnyElement, Pixels, ScrollHandle, point};
use gpui_component::{FocusTrapElement as _, input::SelectAll, scroll::ScrollableElement as _};
use std::path::{Path, PathBuf};

/// The height of the title over a search.
const TITLE: f32 = 40.;

pub(super) fn titled_top(window: &Window) -> Pixels {
    let top = (window.viewport_size().height / 8.).min(px(160.));
    (top - px(TITLE)).max(px(16.))
}

pub(super) struct Layer {
    pub content: Dialog,
    pub focus: FocusHandle,
    previous: Option<Keyboard>,
}

/// Where a new thread can run.
#[derive(Clone)]
pub(super) enum Target {
    Project(ProjectId),
    /// It becomes a project.
    Folder(String),
}

pub(super) enum Dialog {
    Projects(Entity<Picker<Target>>, Subscription),
    Add(Entity<AddProject>, Subscription),
    Settings(Entity<Settings>, Subscription),
    Sessions(Entity<Sessions>, Subscription),
    Closed(Entity<Closed>, Subscription),
    BrowserTabs(Entity<BrowserTabs>, Subscription),
    Rename {
        thread: ThreadId,
        field: Entity<InputState>,
        error: Option<String>,
        saving: Option<Task<()>>,
        select: Option<Subscription>,
    },
    Close(Refused),
    Resume(Stopped),
    Keys {
        scroll: ScrollHandle,
        conflicts: Vec<Conflict>,
        _checking: Option<Task<()>>,
    },
    Phone(Entity<PhoneView>, Subscription),
    Releases(super::releases::Notice),
    Pictures(Box<super::pictures::Viewer>),
    Version {
        remote: Option<u32>,
        running: Option<u32>,
        /// Of the data that would be upgraded.
        backup: Option<PathBuf>,
        restarting: bool,
    },
}

impl Shell {
    pub(super) fn present(&mut self, content: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        if self.paused.is_some() {
            return;
        }
        self.clear_picture(window, cx);
        // The others have something for Tab to stop at.
        let focus = cx
            .focus_handle()
            .tab_stop(matches!(content, Dialog::Pictures(_)));
        let previous = self
            .layer
            .take()
            .and_then(|layer| layer.previous)
            .or_else(|| self.keyboard(window, cx));
        match &content {
            Dialog::Projects(picker, _) => picker.update(cx, |picker, cx| picker.focus(window, cx)),
            Dialog::Settings(view, _) => view.update(cx, |v, cx| v.focus(window, cx)),
            Dialog::Add(add, _) => add.update(cx, |add, cx| add.focus(window, cx)),
            Dialog::BrowserTabs(tabs, _) => tabs.update(cx, |tabs, cx| tabs.focus(window, cx)),
            Dialog::Sessions(sessions, _) => {
                sessions.update(cx, |sessions, cx| sessions.focus(window, cx))
            }
            Dialog::Closed(closed, _) => closed.update(cx, |closed, cx| closed.focus(window, cx)),
            Dialog::Rename { field, .. } => {
                let handle = field.focus_handle(cx);
                window.focus(&handle, cx);
            }
            Dialog::Releases(notice) => notice.view.focus_handle(cx).focus(window, cx),
            Dialog::Phone(view, _) => {
                view.update(cx, |view, cx| view.focus(focus.clone(), window, cx))
            }
            Dialog::Pictures(_)
            | Dialog::Keys { .. }
            | Dialog::Close(_)
            | Dialog::Resume(_)
            | Dialog::Version { .. } => focus.focus(window, cx),
        }
        self.layer = Some(Layer {
            content,
            focus,
            previous,
        });
        cx.notify();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.layer.as_ref().map(|l| &l.content) {
            None | Some(Dialog::Version { .. }) => return,
            Some(Dialog::Settings(view, _))
                if view.read(cx).choosing_layout(cx)
                    && self.store.read(cx).projects().next().is_none() =>
            {
                return self.add_project(window, cx);
            }
            _ => {}
        }
        self.close_dialog(window, cx);
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_picture(window, cx);
        match self.layer.take().and_then(|l| l.previous) {
            Some(previous) => self.go_back(previous, window, cx),
            None => self.restore(window, cx),
        }
        self.settle(window, cx);
        self.first_choice(window, cx);
        cx.notify();
    }

    pub(super) fn check_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let version = |remote, running, backup| Dialog::Version {
            remote,
            running,
            backup,
            restarting: false,
        };
        let version = match self.store.read(cx).link() {
            Link::Down(Down::RemoteVersion { daemon }) => Some(version(Some(*daemon), None, None)),
            Link::Down(Down::OldWindow) => Some(version(None, None, None)),
            Link::Down(Down::OtherVersion { running, backup }) => {
                Some(version(None, Some(*running), backup.clone()))
            }
            _ => None,
        };
        match (self.layer.as_mut().map(|l| &mut l.content), version) {
            (Some(dialog @ Dialog::Version { .. }), Some(next)) => *dialog = next,
            (Some(Dialog::Version { .. }), None) => self.close_dialog(window, cx),
            (_, Some(next)) => self.present(next, window, cx),
            _ => {}
        }
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Version { restarting, .. }) =
            self.layer.as_mut().map(|l| &mut l.content)
            && !*restarting
        {
            *restarting = true;
            self.store.read(cx).restart_daemon();
            cx.notify();
        }
    }

    pub(super) fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if let Some(fleet) = self.fleet.clone() {
            let store = self.store.clone();
            window.defer(cx, move |w, cx| {
                let _ = fleet.update(cx, |f, cx| {
                    if store.read(cx).foreground && f.close(w, cx) {
                        w.remove_window()
                    }
                });
            });
            return;
        }
        if self
            .pane
            .update(cx, |pane, cx| pane.should_close(window, cx))
        {
            window.remove_window();
        }
        cx.notify();
    }

    /// The projects by name, and behind them the folders that can become one, the latest first.
    fn places(&self, cx: &App) -> Vec<Choice<Target>> {
        let store = self.store.read(cx);
        let choice = |value, symbol, name: &str, path: &str, note: String| Choice {
            value,
            symbol,
            label: name.to_owned().into(),
            detail: short_path(path).into(),
            note: note.into(),
            action: None,
            current: false,
            off: false,
        };
        let mut projects: Vec<_> = store.projects().collect();
        projects.sort_by_cached_key(|p| rank::fold(&p.name));
        let projects = projects.into_iter().map(|p| {
            let symbol = Symbol::Project(store.tint(p.id));
            let target = Target::Project(p.id);
            choice(target, symbol, &p.name, &p.path, String::new())
        });
        let finder = Finder::new(store.recent().unwrap_or_default(), store.projects());
        let others = finder.all.iter().take(finder.new).map(|k| {
            let note = if k.last > 0 {
                age(now() - k.last)
            } else {
                String::new()
            };
            let symbol = Symbol::Icon(if k.repo {
                "bc/repo.svg"
            } else {
                "icons/folder.svg"
            });
            let target = Target::Folder(k.path.clone());
            choice(target, symbol, &k.name, &k.path, note)
        });
        projects.chain(others).collect()
    }

    /// The daemon looked again while the list is open.
    pub(super) fn refresh_places(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Projects(picker, _)) = self.layer.as_ref().map(|l| &l.content) else {
            return;
        };
        let (picker, places) = (picker.clone(), self.places(cx));
        // Two folders can have one name, but not one path.
        picker.update(cx, |picker, cx| picker.replace(places, |c| &c.detail, cx));
    }

    pub(super) fn choose_project(
        &mut self,
        current: Option<ProjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.read(cx).projects().next().is_none() {
            return self.add_project(window, cx);
        }
        let choices = self.places(cx);
        let here = |c: &Choice<_>| matches!(c.value, Target::Project(id) if Some(id) == current);
        let at = choices.iter().position(here).unwrap_or(0);
        let picker =
            cx.new(|cx| Picker::new("New thread in project", 558., choices, at, window, cx));
        let sub = cx.subscribe_in(&picker, window, |this, _, event, window, cx| match event {
            PickerEvent::SetDefault(_) | PickerEvent::ResetDefault => {}
            PickerEvent::Closed | PickerEvent::ChooseAccounts => this.dismiss(window, cx),
            PickerEvent::Picked(target) => {
                this.layer = None;
                match target {
                    Target::Project(id) if this.store.read(cx).project(*id).is_some() => {
                        return this.open(Showing::New(*id), window, cx);
                    }
                    Target::Project(_) => {}
                    Target::Folder(path) => this.adopt(path.clone(), window, cx),
                }
                this.restore(window, cx);
                cx.notify();
            }
        });
        self.store.update(cx, |store, _| store.look_for_projects());
        self.present(Dialog::Projects(picker, sub), window, cx);
    }

    /// Makes a project of the folder, for a new thread in it.
    fn adopt(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let call = Call::AddProject { path: path.clone() };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let open = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Ok(Reply::Project(id)) = answer {
                    return this.open(Showing::New(id), window, cx);
                }
                // There it can fail in sight. To add one again changes nothing.
                this.add_project(window, cx);
                if let Some(Dialog::Add(add, _)) = this.layer.as_ref().map(|l| &l.content) {
                    add.update(cx, |add, cx| add.add(path, cx));
                }
            });
        });
        open.detach();
    }

    pub(super) fn add_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let add = cx.new(|cx| AddProject::new(self.store.clone(), window, cx));
        let sub = cx.subscribe_in(&add, window, |this, _, project: &ProjectId, window, cx| {
            let newest = this.store.read(cx).newest(Some(*project));
            let what = newest.map_or(Showing::New(*project), |t| Showing::Thread(t.id));
            this.layer = None;
            this.open(what, window, cx);
        });
        self.present(Dialog::Add(add, sub), window, cx);
    }

    /// To go on with one that an agent has on disk. Nobody reads them before the person chose an account.
    pub(super) fn sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if !store.has(Feature::Continue) {
            cx.propagate();
            return;
        }
        if store.accounts().any(|a| a.present) && !store.accounts().any(|a| a.in_use()) {
            return self.choose_accounts(window, cx);
        }
        let sessions = cx.new(|cx| Sessions::new(self.store.clone(), window, cx));
        let sub = cx.subscribe_in(&sessions, window, |this, _, next, window, cx| match next {
            Next::Thread(id) => {
                this.layer = None;
                this.open(Showing::Thread(*id), window, cx);
            }
            Next::Accounts => this.choose_accounts(window, cx),
        });
        self.present(Dialog::Sessions(sessions, sub), window, cx);
    }

    pub(super) fn closed_threads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value();
        let (store, threads) = (self.store.clone(), self.threads.clone());
        let closed = cx.new(|cx| Closed::new(store, threads, query, window, cx));
        let sub = cx.subscribe_in(&closed, window, |this, _, id: &ThreadId, window, cx| {
            this.open(Showing::Thread(*id), window, cx)
        });
        self.present(Dialog::Closed(closed, sub), window, cx);
    }

    pub(super) fn browser_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).has(Feature::BrowserTabs) {
            cx.propagate();
            return;
        }
        let pane = self.pane.read(cx);
        if !pane.can_add_tabs(cx) {
            return;
        }
        let place = pane.showing();
        let tabs = cx.new(|cx| BrowserTabs::new(self.store.clone(), window, cx));
        let sub = cx.subscribe_in(&tabs, window, move |this, _, added, window, cx| {
            let pane = this.pane.read(cx);
            if pane.showing() != place || !pane.can_add_tabs(cx) {
                return;
            }
            if !added.marks.is_empty() {
                this.pane
                    .update(cx, |pane, cx| pane.write_tags(&added.marks, window, cx));
            }
            if added.done {
                this.dismiss(window, cx);
                this.overlay = false;
                this.uncover(window, cx);
                this.focus_main(window, cx);
            }
        });
        self.present(Dialog::BrowserTabs(tabs, sub), window, cx);
    }

    pub(super) fn keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let off = conflicts::off_features(self.store.read(cx));
        let task = conflicts::detect_for(off, cx);
        let checking = cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(Dialog::Keys { conflicts, .. }) =
                    s.layer.as_mut().map(|l| &mut l.content)
                {
                    *conflicts = found;
                    cx.notify();
                }
            });
        });
        self.present(
            Dialog::Keys {
                scroll: ScrollHandle::new(),
                conflicts: vec![],
                _checking: Some(checking),
            },
            window,
            cx,
        );
    }

    /// Moves the list of keys, as far as it goes.
    fn scroll_keys(&mut self, down: Pixels, cx: &mut Context<Self>) {
        if let Some(Dialog::Keys { scroll, .. }) = self.layer.as_ref().map(|l| &l.content) {
            let y = (scroll.offset().y - down).clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(point(px(0.), y));
            cx.notify();
        }
    }

    pub(super) fn rename(
        &mut self,
        target: Option<ThreadId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = target.or_else(|| match self.pane.read(cx).showing() {
            Some(Showing::Thread(id)) => Some(id),
            _ => None,
        }) else {
            return;
        };
        let Some(title) = self.store.read(cx).thread(thread).map(|t| t.title.clone()) else {
            return;
        };
        let field = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let select = cx.on_focus(&field.focus_handle(cx), window, |this, window, cx| {
            if let Some(Dialog::Rename { select, .. }) = this.layer.as_mut().map(|l| &mut l.content)
            {
                *select = None;
                window.dispatch_action(Box::new(SelectAll), cx);
            }
        });
        self.present(
            Dialog::Rename {
                thread,
                field,
                error: None,
                saving: None,
                select: Some(select),
            },
            window,
            cx,
        );
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Rename {
            thread,
            field,
            saving,
            ..
        }) = self.layer.as_mut().map(|l| &mut l.content)
        else {
            return;
        };
        if saving.is_some() {
            return;
        }
        let title = field.read(cx).value().trim().to_owned();
        if title.is_empty() {
            return self.dismiss(window, cx);
        }
        let call = Call::Rename {
            thread: *thread,
            title,
        };
        let reply = self.store.update(cx, |store, _| store.call(call));
        *saving = Some(cx.spawn_in(window, async move |this, cx| {
            let result = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if matches!(result, Ok(Reply::Done)) {
                    this.dismiss(window, cx);
                } else if let Some(Dialog::Rename { saving, error, .. }) =
                    this.layer.as_mut().map(|l| &mut l.content)
                {
                    *error = Some(match result {
                        Err(CallFailed::Refused(err)) => err.message,
                        _ => "Couldn't save the title. Try again.".into(),
                    });
                    *saving = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn dialog(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let layer = self.layer.as_ref()?;
        let p = cx.palette();
        let (width, content) = match &layer.content {
            Dialog::Projects(picker, _sub) => {
                // A repository that an agent just made is missing until then.
                let looking = picker.read(cx).is_empty() && self.store.read(cx).is_looking();
                let line = looking.then(|| {
                    waiting("Looking where your agents worked")
                        .debug_selector(|| "looking".into())
                        .h(px(ROW))
                        .px(px(12.))
                        .text_color(p.text_2)
                });
                let content = div().p(px(8.)).child(picker.clone()).children(line);
                (576., content)
            }
            Dialog::Settings(view, _sub) => {
                let width = if view.read(cx).has_sections(cx) {
                    860.
                } else {
                    640.
                };
                (width, div().child(view.clone()))
            }
            Dialog::Add(add, _sub) => (
                640.,
                titled("bc/folder-plus.svg", "Add project", cx).child(add.clone()),
            ),
            Dialog::BrowserTabs(tabs, _sub) => (
                sessions::WIDTH,
                titled("bc/browser-tabs.svg", "Chrome tabs", cx).child(tabs.clone()),
            ),
            Dialog::Sessions(sessions, _sub) => (
                sessions::WIDTH,
                titled("bc/continue.svg", "Continue a session", cx).child(sessions.clone()),
            ),
            Dialog::Closed(closed, _sub) => (
                closed::frame(window).0,
                self.on_closed(div(), cx).child(closed.clone()),
            ),
            Dialog::Rename {
                field: title,
                error,
                saving,
                ..
            } => {
                let form = div()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .key_context(context::RENAME)
                    .on_action(cx.listener(|s, _: &keys::Pick, w, cx| s.save(w, cx)))
                    .child(div().t16().child("Rename thread"))
                    .child(
                        field(title.focus_handle(cx).is_focused(window), cx)
                            .debug_selector(|| "new title".into())
                            .bg(p.display)
                            .px(px(8.))
                            .py(px(6.))
                            .child(input(title, saving.is_some(), cx).t14()),
                    )
                    .children(
                        error
                            .as_ref()
                            .map(|s| div().text_color(p.fault).child(s.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                button("cancel", "Cancel", Look::Ghost, cx)
                                    .on_click(cx.listener(|s, _, w, cx| s.dismiss(w, cx))),
                            )
                            .child(
                                button("save", "Save", Look::Primary, cx)
                                    .on_click(cx.listener(|s, _, w, cx| s.save(w, cx))),
                            ),
                    );
                (480., form)
            }
            Dialog::Releases(notice) => (800., self.release_dialog(notice, window, cx)),
            Dialog::Close(refused) => (480., self.close_form(refused, cx)),
            Dialog::Resume(stopped) => (640., self.resume_form(stopped, window, cx)),
            Dialog::Pictures(viewer) => {
                return Some(self.picture_dialog(viewer, &layer.focus, window, cx));
            }
            Dialog::Phone(view, _sub) => (576., div().child(view.clone())),
            Dialog::Keys {
                scroll, conflicts, ..
            } => (888., self.key_sheet(scroll, conflicts, window, cx)),
            Dialog::Version {
                remote,
                running,
                backup,
                restarting,
            } => {
                let (title, message) = match remote {
                    Some(daemon) => (
                        "The remote daemon uses a different protocol",
                        remote_version(*daemon),
                    ),
                    None => {
                        let (title, mut message) = version(*running, backup.as_deref());
                        if let (None, Step::Failed(why)) = (running, &self.reload.at) {
                            message = why.clone();
                        }
                        (title, message)
                    }
                };
                let (restart, restarts) = match backup {
                    Some(_) => ("Upgrade", "Upgrading"),
                    None => ("Restart daemon", "Restarting daemon"),
                };
                let buttons = div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .when(running.is_some(), |d| {
                        d.child(if *restarting {
                            button("restart", restarts, Look::Off, cx)
                        } else {
                            button("restart", restart, Look::Secondary, cx)
                                .debug_selector(|| "restart".into())
                                .on_click(cx.listener(|s, _, _, cx| s.restart(cx)))
                        })
                    })
                    .when(remote.is_none() && running.is_none(), |d| {
                        d.child(if matches!(self.reload.at, Step::Rest | Step::Failed(_)) {
                            button("reload", "Reload", Look::Secondary, cx)
                                .debug_selector(|| "reload".into())
                                .on_click(cx.listener(|s, _, window, cx| s.reload(window, cx)))
                        } else {
                            button("reload", "Reloading", Look::Off, cx)
                        })
                    })
                    .child(
                        button("quit", "Quit", Look::Primary, cx)
                            .debug_selector(|| "quit".into())
                            .on_click(cx.listener(|s, _, window, cx| s.quit(window, cx))),
                    );
                (
                    480.,
                    div()
                        .key_context(context::VERSION)
                        .on_action(cx.listener(|s, _: &keys::Pick, w, cx| s.quit(w, cx)))
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(div().t16().child(title))
                        .child(
                            div()
                                .t14()
                                .debug_selector(|| message.clone())
                                .child(message),
                        )
                        .children(
                            self.pane
                                .read(cx)
                                .refusal(cx)
                                .map(|s| div().t14().text_color(p.fault).child(s)),
                        )
                        .child(buttons),
                )
            }
        };
        let trap = content
            .focus_trap("dialog", &layer.focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.dismiss(w, cx)));
        let top = match layer.content {
            Dialog::Projects(..) => Some((window.viewport_size().height / 8.).min(px(160.))),
            Dialog::Add(..)
            | Dialog::Settings(..)
            | Dialog::Sessions(..)
            | Dialog::BrowserTabs(..) => Some(titled_top(window)),
            Dialog::Phone(..) => Some(super::phone::top(window)),
            Dialog::Closed(..) => Some(px(closed::frame(window).2)),
            _ => None,
        };
        Some(dialog(width, top, trap, cx).into_any_element())
    }

    fn key_sheet(
        &self,
        scroll: &ScrollHandle,
        conflicts: &[Conflict],
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = cx.palette();
        let height = (window.viewport_size().height - px(AROUND)).max(px(96.));
        let wide = !narrow(window);
        let store = self.store.read(cx);
        let active_conflicts = conflicts::filter_active(conflicts, &conflicts::off_features(store));
        let shown = |key| {
            !Feature::ALL
                .iter()
                .any(|&f| crate::features::about(f).key == key && !store.has(f))
        };
        let tab_switch = self.threads.read(cx).layout.tab_switch;
        let group = |title: &'static str, bindings: &[(&'static str, &'static str)]| {
            div()
                .flex_none()
                .pb(px(16.))
                .debug_selector(|| format!("group {title}"))
                .child(div().t14().bold().mb(px(8.)).child(title))
                .children(
                    bindings
                        .iter()
                        .filter(|(key, _)| shown(*key))
                        .map(|(key, label)| {
                            let actual = crate::shortcuts::display_for_default(key, cx);
                            let label = match (title, *key) {
                                ("Threads", "Ctrl+Tab") => tab_switch.key_label(true),
                                ("Threads", "Ctrl+Shift+Tab") => tab_switch.key_label(false),
                                _ => *label,
                            };
                            div()
                                .debug_selector(|| format!("key {key}"))
                                .flex()
                                .gap(px(12.))
                                .py(px(3.))
                                .items_start()
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(136.))
                                        .flex()
                                        .child(keycap_exact(actual, cx)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .debug_selector(move || format!("key label {label}"))
                                        .child(keys::called(label)),
                                )
                        }),
                )
        };
        let groups = |column: &'static [keys::Group]| {
            column
                .iter()
                .filter(|g| g.of.is_empty() || g.of.iter().any(|&f| store.has(f)))
                .map(|g| group(g.title, g.keys))
        };
        let [left, right] = keys::SHORTCUTS;
        let tabs: Vec<_> = self
            .panel
            .tabs()
            .map(|(about, _)| (about.key, about.name))
            .collect();
        div()
            .key_context(context::KEYS)
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.scroll_keys(px(-20.), cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.scroll_keys(px(20.), cx)))
            .on_action(cx.listener(move |s, _: &keys::PageUp, _, cx| s.scroll_keys(-height, cx)))
            .on_action(cx.listener(move |s, _: &keys::PageDown, _, cx| s.scroll_keys(height, cx)))
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.scroll_keys(px(-1e6), cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.scroll_keys(px(1e6), cx)))
            .px(px(20.))
            .pt(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(12.))
                    .pb(px(8.))
                    .border_b_1()
                    .border_color(p.line)
                    .gap(px(8.))
                    .child(icon("bc/keyboard.svg", 20., p.text_2))
                    .child(div().flex_1().t16().child("Keys"))
                    .child(
                        button("close", "Close", Look::Ghost, cx)
                            .px(px(6.))
                            .gap(px(8.))
                            .child(keycap("Esc", cx))
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss(w, cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .id("shortcuts")
                            .track_scroll(scroll)
                            .max_h(height)
                            .overflow_y_scroll()
                            .pr(px(GUTTER))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .children(conflicts::banner(&active_conflicts, None, cx))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(16.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .children(groups(left))
                                            .when(!wide, |d| d.children(groups(right)))
                                            .when(!tabs.is_empty(), |d| {
                                                d.child(group("Panel", &tabs))
                                            }),
                                    )
                                    .when(wide, |d| {
                                        d.child(div().flex_1().children(groups(right)))
                                    }),
                            ),
                    )
                    .vertical_scrollbar(scroll),
            )
    }
}

/// What stands over a search.
pub(super) fn titled(symbol: &'static str, title: impl IntoElement, cx: &App) -> Div {
    let line = div()
        .h(px(TITLE))
        .px(px(12.))
        .flex()
        .gap(px(8.))
        .items_center()
        .child(icon(symbol, 20., cx.palette().text_2))
        .child(div().t16().child(title));
    div().p(px(8.)).child(line)
}

pub(super) fn remote_version(daemon: u32) -> String {
    use bc_proto::PROTO;
    let action = if daemon > PROTO {
        "Update battlecruiser on this computer."
    } else {
        "Update battlecruiserd on the remote computer."
    };
    format!("This window uses protocol {PROTO}. The remote daemon uses protocol {daemon}. {action}")
}

pub(super) fn version(running: Option<u32>, backup: Option<&Path>) -> (&'static str, String) {
    let Some(running) = running else {
        return (
            "This window is older than the daemon",
            "Reload it, or quit and open it again. What is running keeps running.".into(),
        );
    };
    let threads = counted(running.into(), "thread");
    let Some(backup) = backup else {
        let stops = match running {
            0 => "Nothing is running.".into(),
            _ => format!("Something runs in {threads}. Restarting the daemon stops it."),
        };
        return (
            "The daemon is a different version",
            format!("{stops} Conversations are kept."),
        );
    };
    let folder = backup.parent().unwrap_or(backup).to_string_lossy();
    let name = backup.file_name().unwrap_or_default().to_string_lossy();
    let mut upgrade = format!(
        "This build upgrades the data in {}. The version that wrote it cannot open it afterwards; a copy stays in {name}.",
        short_path(&folder)
    );
    if running > 0 {
        upgrade += &format!(" Something runs in {threads}. The upgrade stops it.");
    }
    ("The data is from an older version", upgrade)
}
