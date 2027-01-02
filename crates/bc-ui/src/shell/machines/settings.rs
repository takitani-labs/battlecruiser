use super::*;
use crate::picker::{Choice as Item, Picker, PickerEvent, Symbol};
use crate::shell::accounts::check;
use crate::theme::CONTROL;
use crate::widgets::{Focusable as _, field, input, waiting};
use bc_proto::machines::check_target;
use gpui::WeakEntity;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::Path;

enum Change {
    AutoChecks(bool),
    Preference(usize, Option<String>, Option<Preference>),
    Docker(usize, Option<String>, Option<bool>),
    Add(Host),
    Replace(usize, Host),
    Remove(usize),
}

fn persist(home: &Path, old: &Machines, next: &Machines) -> io::Result<()> {
    let bytes = next.encode()?;
    let mut file = tempfile::NamedTempFile::new_in(home)?;
    file.write_all(&bytes)?;
    let current = Machines::read(home)
        .map_err(|e| io::Error::other(format!("Check machines.json before saving. {e}")))?;
    if &current != old {
        return Err(io::Error::other(
            "machines.json changed outside this window. Reopen the window before editing.",
        ));
    }
    file.persist(home.join("machines.json"))?;
    Ok(())
}

impl Fleet {
    fn save_machines(
        &mut self,
        change: Change,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        if !self.enabled(cx)
            || self.active != 0
            || self.busy
            || self.machines.len() != self.config.hosts.len() + 1
        {
            return Err(io::Error::other(
                "Wait for placement to finish and edit Machines in the local window.",
            ));
        }
        let mut config = self.config.clone();
        let removed = || io::Error::other("This machine was removed.");
        let edited = match change {
            Change::AutoChecks(on) => {
                config.auto_checks = on;
                None
            }
            Change::Docker(index, project, value) => {
                let host = config.hosts.get_mut(index).ok_or_else(removed)?;
                match (project, value) {
                    (None, Some(on)) => host.docker = on,
                    (Some(path), Some(on)) => {
                        host.docker_overrides.insert(path, on);
                    }
                    (Some(path), None) => {
                        host.docker_overrides.remove(&path);
                    }
                    (None, None) => return Ok(()),
                }
                None
            }
            Change::Preference(index, project, value) => {
                let (global, overrides) = if index == 0 {
                    (&mut config.local, &mut config.local_overrides)
                } else {
                    let host = config.hosts.get_mut(index - 1).ok_or_else(removed)?;
                    (&mut host.preference, &mut host.overrides)
                };
                match (project, value) {
                    (Some(path), Some(p)) => {
                        overrides.insert(path, p);
                    }
                    (Some(path), None) => {
                        overrides.remove(&path);
                    }
                    (None, Some(p)) => *global = p,
                    (None, None) => return Ok(()),
                }
                index.checked_sub(1)
            }
            Change::Add(host) => {
                config.hosts.push(host);
                None
            }
            Change::Replace(i, mut host) => {
                let old = config.hosts.get_mut(i).ok_or_else(removed)?;
                host.overrides = std::mem::take(&mut old.overrides);
                host.overrides
                    .retain(|path, _| host.projects.contains_key(path));
                if old.ssh == host.ssh {
                    host.docker = old.docker;
                    host.docker_overrides = std::mem::take(&mut old.docker_overrides);
                    host.docker_overrides
                        .retain(|path, _| host.projects.contains_key(path));
                }
                *old = host;
                Some(i)
            }
            Change::Remove(i) => {
                if i >= config.hosts.len() {
                    return Err(removed());
                }
                config.hosts.remove(i);
                Some(i)
            }
        };
        let disconnect = edited.filter(|&i| {
            let old = &self.config.hosts[i];
            config.hosts.len() < self.config.hosts.len() || {
                let host = &config.hosts[i];
                old.name != host.name
                    || old.ssh != host.ssh
                    || old.socket != host.socket
                    || old.enabled != host.enabled
                    || (old.auto_connect() && !host.auto_connect())
            }
        });
        if let Some(i) = disconnect
            && let Some(shell) = &self.machines[i + 1].shell
            && !shell.read(cx).pane.read(cx).saved()
        {
            return Err(io::Error::other(format!(
                "Save the draft on {} first.",
                self.machines[i + 1].name
            )));
        }
        persist(&self.home, &self.config, &config)?;
        if let Some(i) = disconnect {
            if config.hosts.len() < self.config.hosts.len() {
                self.machines.remove(i + 1);
            } else {
                self.machines[i + 1] = Machine::remote(&config.hosts[i]);
            }
            self.search = RefCell::default();
        }
        if config.hosts.len() > self.config.hosts.len() {
            self.machines
                .push(Machine::remote(&config.hosts[self.config.hosts.len()]));
        }
        self.config = config;
        self.note.clear();
        self.note_for = None;
        self.picker = None;
        self.connect_enabled(w, cx);
        self.shell.update(cx, |s, cx| {
            s.pane.update(cx, |_, cx| cx.notify());
            cx.notify();
        });
        cx.notify();
        Ok(())
    }
}

struct Editor {
    index: Option<usize>,
    name: Entity<InputState>,
    ssh: Entity<InputState>,
    socket: Entity<InputState>,
    enabled: bool,
    preference: Preference,
    projects: BTreeMap<String, String>,
    mapping: Option<(Entity<InputState>, Entity<InputState>)>,
    removing: bool,
    _inputs: Vec<Subscription>,
}

impl Editor {
    fn target(&self, cx: &App) -> (String, Option<String>) {
        let ssh = value(&self.ssh, cx);
        let socket = value(&self.socket, cx);
        (ssh, (!socket.is_empty()).then_some(socket))
    }

    fn apply_mapping(&mut self, cx: &App) -> io::Result<()> {
        let Some((local, remote)) = &self.mapping else {
            return Ok(());
        };
        let (local, remote) = (value(local, cx), value(remote, cx));
        if !local.starts_with('/') || !remote.starts_with('/') {
            return Err(io::Error::other("Enter both absolute project paths."));
        }
        if self.projects.contains_key(&local) || self.projects.values().any(|p| *p == remote) {
            return Err(io::Error::other(
                "One of those project paths is already mapped.",
            ));
        }
        self.projects.insert(local, remote);
        self.mapping = None;
        Ok(())
    }

    fn change(&mut self, cx: &App) -> io::Result<Change> {
        self.apply_mapping(cx)?;
        let (ssh, socket) = self.target(cx);
        let host = Host {
            name: value(&self.name, cx),
            ssh,
            socket,
            enabled: self.enabled,
            preference: self.preference,
            overrides: BTreeMap::new(),
            docker: false,
            docker_overrides: BTreeMap::new(),
            projects: self.projects.clone(),
        };
        Ok(match self.index {
            Some(i) => Change::Replace(i, host),
            None => Change::Add(host),
        })
    }
}

fn value(state: &Entity<InputState>, cx: &App) -> String {
    state.read(cx).value().trim().to_owned()
}

fn text_box(value: &str, hint: &'static str, w: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder(hint)
            .default_value(value.to_owned())
    })
}

pub(in crate::shell) struct MachineSettings {
    fleet: WeakEntity<Fleet>,
    focus: FocusHandle,
    filter: Entity<InputState>,
    repository: Option<String>,
    picker: Option<(Entity<Picker<String>>, Subscription)>,
    editor: Option<Editor>,
    error: Option<String>,
    testing: Option<(Option<usize>, Task<()>)>,
    testing_docker: Option<(String, Task<()>)>,
    docker_results: BTreeMap<String, bool>,
    sample: Option<(Instant, Load)>,
}

impl MachineSettings {
    pub(in crate::shell) fn new(
        fleet: WeakEntity<Fleet>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = text_box("", "Filter by name or path", w, cx);
        cx.subscribe(&filter, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            fleet,
            focus: cx.focus_handle().tab_stop(true),
            filter,
            repository: None,
            picker: None,
            editor: None,
            error: None,
            testing: None,
            testing_docker: None,
            docker_results: BTreeMap::new(),
            sample: None,
        }
    }

    pub(in crate::shell) fn focus(&self, w: &mut Window, cx: &mut App) {
        if let Some((picker, _)) = &self.picker {
            picker.update(cx, |picker, cx| picker.focus(w, cx));
        } else if let Some(edit) = &self.editor {
            edit.name.focus_handle(cx).focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
    }

    pub(in crate::shell) fn cancel_test(&mut self) {
        self.testing = None;
        self.testing_docker = None;
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.cancel_test();
        self.error = None;
        self.sample = None;
        cx.notify();
    }

    fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.filter.update(cx, |i, cx| i.set_value("", w, cx));
        self.clear(cx);
        self.focus(w, cx);
    }

    fn edit(&mut self, index: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        self.filter.update(cx, |i, cx| i.set_value("", w, cx));
        let host = index
            .and_then(|i| fleet.read(cx).config.hosts.get(i))
            .cloned();
        let name = text_box(host.as_ref().map_or("", |h| &h.name), "build-box", w, cx);
        let ssh = text_box(host.as_ref().map_or("", |h| &h.ssh), "dev@build-box", w, cx);
        let socket = text_box(
            host.as_ref()
                .and_then(|h| h.socket.as_deref())
                .unwrap_or(""),
            "Detect automatically",
            w,
            cx,
        );
        let mut inputs = vec![];
        for input in [&ssh, &socket] {
            inputs.push(cx.subscribe(input, |s, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    s.clear(cx);
                }
            }));
        }
        self.editor = Some(Editor {
            index,
            name,
            ssh,
            socket,
            preference: host.as_ref().map(|h| h.preference).unwrap_or_default(),
            enabled: host.as_ref().is_none_or(|h| h.enabled),
            projects: host.map(|h| h.projects).unwrap_or_default(),
            mapping: None,
            removing: false,
            _inputs: inputs,
        });
        self.clear(cx);
        self.focus(w, cx);
    }

    fn save(&mut self, change: io::Result<Change>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        let result = change.and_then(|change| {
            fleet.update(cx, |f, cx| {
                f.save_machines(change, w, cx)?;
                if let Some(edit) = &self.editor
                    && edit.enabled
                    && !edit.removing
                    && let Some(sample) = self.sample
                {
                    let i = edit.index.map_or(f.config.hosts.len(), |i| i + 1);
                    if let Some(machine) = f.machines.get_mut(i) {
                        machine.load = Some(sample);
                    }
                }
                Ok(())
            })
        });
        match result {
            Ok(()) if self.editor.is_none() => {
                self.error = None;
                cx.notify();
            }
            Ok(()) => self.back(w, cx),
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    fn test_docker(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        self.clear(cx);
        let f = fleet.read(cx);
        let Some(host) = f.config.hosts.get(index).filter(|h| h.enabled) else {
            return;
        };
        if !f.enabled(cx) || f.active != 0 {
            return;
        }
        let name = host.name.clone();
        let ssh = host.ssh.clone();
        let store = f.shell.read(cx).store.clone();
        let answer = store.update(cx, |s, _| {
            s.call(Call::TestDocker {
                machine: name.clone(),
            })
        });
        let timeout = cx.background_executor().timer(Duration::from_secs(15));
        self.docker_results.remove(&ssh);
        self.testing_docker = Some((
            ssh.clone(),
            cx.spawn(async move |this, cx| {
                let result = smol::future::or(
                    async {
                        match answer.await {
                            Ok(Reply::Done) => Ok(()),
                            Err(e) => Err(e.to_string()),
                            _ => Err("Unexpected Docker test response.".into()),
                        }
                    },
                    async {
                        timeout.await;
                        Err("Docker test timed out. Check the SSH connection.".into())
                    },
                )
                .await;
                let _ = this.update(cx, |s, cx| {
                    s.testing_docker = None;
                    s.docker_results.insert(ssh, result.is_ok());
                    s.error = result.err().map(|e| format!("{name}: {e}"));
                    cx.notify();
                });
            }),
        ));
    }

    fn test(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        self.clear(cx);
        let f = fleet.read(cx);
        if !f.enabled(cx) || f.active != 0 {
            return;
        }
        let result = if let Some(i) = index
            && let Some(m) = f.machines.get(i)
            && m.online(cx).is_some()
            && let Some(store) = m.store.clone()
        {
            let answer = store.update(cx, |s, _| s.call(Call::MachineLoad));
            cx.background_executor().spawn(async move {
                match answer.await {
                    Ok(Reply::MachineLoad(load)) => Ok(load),
                    Err(e) => Err(e.to_string()),
                    _ => Err("Could not read CPU and memory.".into()),
                }
            })
        } else {
            let (ssh, socket) = match index {
                None if let Some(edit) = &self.editor
                    && edit.enabled =>
                {
                    edit.target(cx)
                }
                Some(i)
                    if i > 0
                        && let Some(h) = f.config.hosts.get(i - 1)
                        && h.enabled =>
                {
                    (h.ssh.clone(), h.socket.clone())
                }
                _ => {
                    self.error = Some("The machine is offline or disabled.".into());
                    return;
                }
            };
            let tunnel = check_target(&ssh, socket.as_deref())
                .and_then(|()| fleet.update(cx, |f, _| f.open(ssh, socket)));
            let (daemon, guard) = match tunnel {
                Ok(pair) => pair,
                Err(e) => {
                    self.error = Some(e.to_string());
                    return;
                }
            };
            cx.background_executor().spawn(async move {
                let _guard = guard;
                daemon.probe().await.map_err(|e| e.to_string())
            })
        };
        let timeout = cx.background_executor().timer(Duration::from_secs(15));
        self.testing = Some((
            index,
            cx.spawn(async move |this, cx| {
                let result = smol::future::or(result, async {
                    timeout.await;
                    Err("Connection timed out. Check SSH and the remote daemon.".into())
                })
                .await;
                let _ = this.update(cx, |s, cx| {
                    s.testing = None;
                    let sample = result
                        .as_ref()
                        .ok()
                        .map(|&load| (cx.background_executor().now(), load));
                    s.error = result.err();
                    if let Some(i) = index {
                        let _ = s.fleet.update(cx, |f, cx| {
                            if let Some(m) = f.machines.get_mut(i) {
                                m.load = sample;
                                if sample.is_some()
                                    && let Some(store) = &m.store
                                {
                                    store.read(cx).retry_remote();
                                }
                                cx.notify();
                            }
                        });
                    } else {
                        s.sample = sample;
                    }
                    cx.notify();
                });
            }),
        ));
    }
}

fn row() -> Div {
    div().flex().items_center().gap(px(8.)).min_w_0()
}

fn column() -> Div {
    div().flex().flex_col().min_w_0().gap(px(4.))
}

fn box_for(state: &Entity<InputState>, label: &'static str, w: &Window, cx: &App) -> Div {
    column()
        .flex_1()
        .when(!label.is_empty(), |d| {
            d.child(div().t12().medium().child(label))
        })
        .child(
            field(state.focus_handle(cx).is_focused(w), cx)
                .debug_selector(move || format!("machine input {label}"))
                .bg(cx.palette().display)
                .px(px(9.))
                .py(px(6.))
                .child(input(state, false, cx)),
        )
}

fn reading(load: Load) -> String {
    let gib = 1024_f64.powi(3);
    format!(
        "{} CPUs, {:.0}% free    {:.1} / {:.1} GiB RAM free",
        load.cpus,
        100. - load.busy,
        load.available as f64 / gib,
        load.total as f64 / gib
    )
}

impl MachineSettings {
    fn choose_repository(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        let f = fleet.read(cx);
        let shell = f.shell.read(cx);
        let store = shell.store.read(cx);
        let current = self.repository.as_deref().or_else(|| {
            shell
                .current_project(cx)
                .and_then(|id| store.project(id))
                .map(|p| p.path.as_str())
        });
        let mut paths: BTreeMap<_, _> = store
            .projects()
            .map(|p| (p.path.as_str(), p.name.as_str()))
            .collect();
        for path in f
            .config
            .local_overrides
            .keys()
            .chain(f.config.hosts.iter().flat_map(|h| h.projects.keys()))
        {
            paths
                .entry(path.as_str())
                .or_insert_with(|| path.rsplit('/').next().unwrap_or(path));
        }
        if paths.is_empty() {
            self.error = Some("Add a project or map a repository first.".into());
            return cx.notify();
        }
        let custom: BTreeSet<_> = f
            .config
            .local_overrides
            .keys()
            .chain(f.config.hosts.iter().flat_map(|host| host.overrides.keys()))
            .map(String::as_str)
            .collect();
        let mut choices: Vec<_> = paths
            .into_iter()
            .map(|(path, name)| Item {
                value: path.to_owned(),
                label: format!("{name}    {}", crate::format::short_path(path)).into(),
                detail: Default::default(),
                symbol: Symbol::Icon("bc/repo.svg"),
                note: if custom.contains(path) { "Custom" } else { "" }.into(),
                action: None,
                current: self.repository.as_deref() == Some(path),
                off: false,
            })
            .collect();
        choices.sort_by_cached_key(|item| rank::fold(&item.label));
        let at = choices
            .iter()
            .position(|item| Some(item.value.as_str()) == current)
            .unwrap_or(0);
        let picker = cx.new(|cx| {
            Picker::new(
                "Find a repository by name or path",
                608.,
                choices,
                at,
                w,
                cx,
            )
        });
        let sub = cx.subscribe_in(&picker, w, |s, _, event, w, cx| {
            if let PickerEvent::Picked(path) = event {
                s.repository = Some(path.clone());
                s.error = None;
            }
            s.picker = None;
            s.focus(w, cx);
            cx.notify();
        });
        self.picker = Some((picker, sub));
        self.focus(w, cx);
        cx.notify();
    }

    fn scope(&self, auto_checks: bool, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let global = self.repository.is_none();
        column()
            .child(
                row()
                    .child(div().medium().flex_1().child("How Auto chooses"))
                    .child(
                        row()
                            .gap(px(2.))
                            .child(
                                button("global", "Global", Look::Ghost, cx)
                                    .debug_selector(|| "global preferences".into())
                                    .when(global, |b| b.bg(p.selected).text_color(p.text))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.repository = None;
                                        s.error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                button("repository", "Repository", Look::Ghost, cx)
                                    .debug_selector(|| "repository preferences".into())
                                    .child(icon("icons/chevron-down.svg", 14., p.text_2))
                                    .when(!global, |b| b.bg(p.selected).text_color(p.text))
                                    .on_click(
                                        cx.listener(|s, _, w, cx| s.choose_repository(w, cx)),
                                    ),
                            ),
                    ),
            )
            .when_some(self.repository.clone(), |d, path| {
                d.child(
                    row().child(icon("bc/repo.svg", 15., p.text_2)).child(
                        div()
                            .id("repository-path")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .medium()
                            .debug_selector(|| "repository path".into())
                            .child(crate::format::short_path(&path))
                            .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx)),
                    ),
                )
            })
            .child(div().t12().text_color(p.text_2)
                .child("In a new thread, click Auto before typing to choose a machine once."))
            .when(global, |d| {
                let fill = p.fill;
                d.child(
                    row()
                        .id("auto-checks")
                        .focus_stop(cx)
                        .py(px(4.))
                        .rounded(px(CONTROL))
                        .hover(move |d| d.bg(fill))
                        .child(check(usize::from(auto_checks), 1, cx))
                        .child(column().flex_1().child(div().medium().child("Auto builds and tests"))
                            .child(div().t12().text_color(p.text_2)
                                .child("Agents decide what can run remotely. Auto compares this PC and mapped machines.")))
                        .debug_selector(move || format!("auto checks {auto_checks}"))
                        .tooltip(|w, cx| Tooltip::new(bc_proto::machines::CHECK_HINT).build(w, cx))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.save(Ok(Change::AutoChecks(!auto_checks)), w, cx)
                        })),
                )
            })
    }

    fn preference(
        &self,
        index: usize,
        global: Preference,
        custom: Option<Preference>,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Div {
        use Preference::*;
        let p = cx.palette();
        let repository = self.repository.is_some() && self.editor.is_none();
        let selected = if repository { custom } else { Some(global) };
        let options = repository
            .then_some(None)
            .into_iter()
            .chain([Prefer, Normal, Less, Manual].map(Some))
            .enumerate()
            .map(|(i, option)| {
                let label =
                    option.map_or_else(|| format!("Global ({global:?})"), |v| format!("{v:?}"));
                button(
                    ("preference", index * 5 + i),
                    label.clone(),
                    Look::Ghost,
                    cx,
                )
                .debug_selector(move || {
                    if index == 0 {
                        format!("preference {label}")
                    } else {
                        format!("machine {index} preference {label}")
                    }
                })
                .when(option.is_none(), |d| d.min_w(px(130.)))
                .when(selected == option, |d| d.bg(p.selected).text_color(p.text))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if let Some(edit) = &mut s.editor {
                        if let Some(option) = option {
                            edit.preference = option;
                            cx.notify();
                        }
                    } else {
                        s.save(
                            Ok(Change::Preference(index, s.repository.clone(), option)),
                            w,
                            cx,
                        );
                    }
                }))
            });
        row()
            .gap(px(2.))
            .children(options)
            .when(self.editor.is_none(), |d| {
                let (label, color) = match (enabled, custom.unwrap_or(global).weight()) {
                    (false, _) => ("Disabled".to_owned(), p.text_3),
                    (true, None) => ("Out of Auto".to_owned(), p.text_2),
                    (true, Some(weight)) => (format!("In Auto · {weight}×"), p.point),
                };
                d.child(
                    div()
                        .ml_auto()
                        .t12()
                        .medium()
                        .text_color(color)
                        .debug_selector(|| format!("machine {index} {label}"))
                        .child(label),
                )
            })
    }

    fn docker(&self, i: usize, host: &Host, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let state = |on| if on { "On" } else { "Off" };
        let selected = match &self.repository {
            None => Some(host.docker),
            Some(path) => host.docker_overrides.get(path).copied(),
        };
        let options = self
            .repository
            .is_some()
            .then_some(None)
            .into_iter()
            .chain([Some(true), Some(false)])
            .enumerate()
            .map(|(at, value)| {
                let label = value.map_or_else(
                    || format!("Global ({})", state(host.docker)),
                    |on| state(on).to_owned(),
                );
                button(("docker", i * 3 + at), label.clone(), Look::Ghost, cx)
                    .debug_selector(move || format!("docker {i} {label}"))
                    .when(selected == value, |d| d.bg(p.selected).text_color(p.text))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.save(Ok(Change::Docker(i, s.repository.clone(), value)), w, cx);
                    }))
            });
        let busy = self
            .testing_docker
            .as_ref()
            .is_some_and(|(ssh, _)| ssh == &host.ssh);
        row()
            .child(div().id(("docker-label", i)).t12().text_color(p.text_2)
                .child("Docker in Auto")
                .tooltip(|w, cx| Tooltip::new("Allow Auto to choose this machine for checks that need Docker. Testing uses the SSH account and sends no project files.").build(w, cx)))
            .child(row().gap(px(2.)).children(options))
            .when(host.enabled, |d| d.child(row().ml_auto()
                .when_some(self.docker_results.get(&host.ssh).copied(), |d, ok| {
                    let label = if ok { "Ready" } else { "Unavailable" };
                    d.child(div().t12().text_color(if ok {p.point} else {p.fault})
                        .debug_selector(move || format!("docker {i} {label}")).child(label))
                })
                .when(busy, |d| d.child(waiting("Testing Docker")))
                .when(!busy, |d| d.child(
                    button(("test-docker", i), "Test Docker", Look::Ghost, cx)
                        .debug_selector(move || format!("test docker {i}"))
                        .on_click(cx.listener(move |s, _, _, cx| s.test_docker(i, cx)))
                ))))
    }

    fn test_button(
        &self,
        index: Option<usize>,
        label: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        if self.testing.as_ref().is_some_and(|(i, _)| *i == index) {
            return waiting("Checking").into_any_element();
        }
        button(
            ("check", index.unwrap_or(usize::MAX)),
            label,
            Look::Secondary,
            cx,
        )
        .debug_selector(move || format!("check machine {index:?}"))
        .on_click(cx.listener(move |s, _, _, cx| s.test(index, cx)))
        .into_any_element()
    }

    fn error(&self, cx: &App) -> Option<Div> {
        self.error.as_ref().map(|e| {
            div()
                .t13()
                .text_color(cx.palette().fault)
                .debug_selector(|| "machine error".into())
                .child(e.clone())
        })
    }

    fn list(&self, f: &Fleet, w: &Window, cx: &Context<Self>) -> Div {
        const HEIGHT: f32 = 138.;
        let p = cx.palette();
        let query = rank::fold(&self.filter.read(cx).value());
        let matches: Vec<_> = f
            .config
            .hosts
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                (query.is_empty()
                    || rank::fold(&h.name).contains(&query)
                    || rank::fold(&h.ssh).contains(&query))
                .then_some(i)
            })
            .collect();
        let total = f.config.hosts.len();
        let count = matches.len();
        let local = &f.machines[0];
        let form =
            column()
                .gap(px(10.))
                .child(self.scope(f.config.auto_checks, cx))
                .child(
                    row()
                        .border_t_1()
                        .border_color(p.line)
                        .pt(px(12.))
                        .child(icon("icons/cpu.svg", 17., p.text_2))
                        .child(
                            column()
                                .flex_1()
                                .child(div().medium().child("This computer"))
                                .child(div().t12().text_color(p.text_2).child(
                                    local.load.map_or_else(
                                        || {
                                            if f.config.auto_checks {
                                                "New threads, builds and tests".to_owned()
                                            } else {
                                                "New threads only".to_owned()
                                            }
                                        },
                                        |(_, l)| format!("Last check    {}", reading(l)),
                                    ),
                                )),
                        )
                        .child(self.test_button(Some(0), "Check load", cx)),
                )
                .child(
                    self.preference(
                        0,
                        f.config.local,
                        self.repository
                            .as_ref()
                            .and_then(|path| f.config.local_overrides.get(path))
                            .copied(),
                        true,
                        cx,
                    ),
                )
                .child(
                    row()
                        .border_t_1()
                        .border_color(p.line)
                        .pt(px(14.))
                        .child(
                            div()
                                .flex_1()
                                .medium()
                                .child(format!("Remote machines ({total})")),
                        )
                        .child(
                            button("add-machine", "Add machine", Look::Primary, cx)
                                .track_focus(&self.focus)
                                .debug_selector(|| "add machine".into())
                                .on_click(cx.listener(|s, _, w, cx| s.edit(None, w, cx))),
                        ),
                )
                .children(self.error(cx))
                .when(total > 4, |d| d.child(box_for(&self.filter, "", w, cx)));
        if count == 0 {
            let text = if total == 0 {
                "Connect a trusted computer over SSH. Start battlecruiserd there and make sure SSH can sign in without a prompt. An SSH alias or Tailscale name works."
            } else {
                "No machines match this filter."
            };
            return form.child(div().text_color(p.text_2).child(text));
        }
        form.child(
            uniform_list(
                "remote-machines",
                count,
                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    let fleet = s.fleet.upgrade();
                    range
                        .filter_map(|at| {
                            let f = fleet.as_ref()?.read(cx);
                            let i = *matches.get(at)?;
                            let h = f.config.hosts.get(i)?;
                            let m = f.machines.get(i + 1)?;
                            let p = cx.palette();
                            let label = format!("{}    {}", h.name, m.status(cx));
                            let detail = match m.load {
                                Some((_, l)) => format!("Last check    {}", reading(l)),
                                None => {
                                    let noun = if h.projects.len() == 1 {
                                        "project"
                                    } else {
                                        "projects"
                                    };
                                    format!("{}    {} mapped {noun}", h.ssh, h.projects.len())
                                }
                            };
                            let header = row()
                                .child(
                                    column()
                                        .flex_1()
                                        .child(
                                            div()
                                                .id(("label", i))
                                                .truncate()
                                                .medium()
                                                .child(label.clone())
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(label.clone()).build(w, cx)
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(("detail", i))
                                                .truncate()
                                                .t12()
                                                .text_color(p.text_2)
                                                .child(detail.clone())
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(detail.clone()).build(w, cx)
                                                }),
                                        ),
                                )
                                .when(h.enabled, |d| {
                                    d.child(s.test_button(Some(i + 1), "Test", cx))
                                })
                                .child(
                                    button(("edit", i), "Edit", Look::Ghost, cx)
                                        .debug_selector(move || format!("edit machine {i}"))
                                        .on_click(
                                            cx.listener(move |s, _, w, cx| s.edit(Some(i), w, cx)),
                                        ),
                                );
                            let preference = match &s.repository {
                                Some(path) if !h.projects.contains_key(path) => row()
                                    .h(px(32.))
                                    .t12()
                                    .text_color(p.text_2)
                                    .debug_selector(move || format!("unmapped machine {i}"))
                                    .child("No mapping for this repository. Use Edit to add one."),
                                path => s.preference(
                                    i + 1,
                                    h.preference,
                                    path.as_ref()
                                        .and_then(|path| h.overrides.get(path))
                                        .copied(),
                                    h.enabled,
                                    cx,
                                ),
                            };
                            Some(
                                column()
                                    .w_full()
                                    .h(px(HEIGHT))
                                    .justify_center()
                                    .gap(px(8.))
                                    .border_b_1()
                                    .border_color(p.line)
                                    .child(header)
                                    .child(preference)
                                    .when(
                                        s.repository
                                            .as_ref()
                                            .is_none_or(|path| h.projects.contains_key(path)),
                                        |d| d.child(s.docker(i, h, cx)),
                                    ),
                            )
                        })
                        .collect()
                }),
            )
            .w_full()
            .h(px(count.min(4) as f32 * HEIGHT)),
        )
    }

    fn add_mapping(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editor else { return };
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        let shell = fleet.read(cx).shell.read(cx);
        let path = self
            .repository
            .as_deref()
            .or_else(|| {
                shell
                    .current_project(cx)
                    .and_then(|id| shell.store.read(cx).project(id))
                    .map(|p| p.path.as_str())
            })
            .filter(|p| !edit.projects.contains_key(*p))
            .unwrap_or("")
            .to_owned();
        let local = text_box(&path, "/home/me/app", w, cx);
        let remote = text_box("", "/srv/app", w, cx);
        let first = if path.is_empty() { &local } else { &remote };
        first.focus_handle(cx).focus(w, cx);
        edit.mapping = Some((local, remote));
        self.error = None;
        cx.notify();
    }

    fn mappings(&self, edit: &Editor, w: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let count = edit.projects.len();
        let content = column()
            .child(
                row()
                    .child(
                        div()
                            .medium()
                            .flex_1()
                            .child(format!("Project mappings ({count})")),
                    )
                    .when(edit.mapping.is_none(), |d| {
                        d.child(
                            button("add-path", "Add mapping", Look::Secondary, cx)
                                .debug_selector(|| "add mapping".into())
                                .on_click(cx.listener(|s, _, w, cx| s.add_mapping(w, cx))),
                        )
                    }),
            )
            .child(div().t12().text_color(p.text_2).child(
                "Match project folders for Start on, Auto and Continue on. For Teleport, map a Linux Git repository and install Bubblewrap and the standalone Codex binary there.",
            ));
        let content = if let Some((a, b)) = &edit.mapping {
            content.child(
                row()
                    .items_end()
                    .child(box_for(a, "Local path", w, cx))
                    .child(box_for(b, "Remote path", w, cx))
                    .child(
                        button("map", "Apply", Look::Secondary, cx).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(edit) = &mut s.editor {
                                    s.error = edit.apply_mapping(cx).err().map(|e| e.to_string());
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .child(
                        button("discard-map", "Cancel", Look::Ghost, cx).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(edit) = &mut s.editor {
                                    edit.mapping = None;
                                    s.error = None;
                                    cx.notify();
                                }
                            },
                        )),
                    ),
            )
        } else {
            content
        };
        let query = rank::fold(&self.filter.read(cx).value());
        let paths: Vec<_> = edit
            .projects
            .iter()
            .filter_map(|(a, b)| {
                let label = format!("{a}  →  {b}");
                (query.is_empty() || rank::fold(&label).contains(&query))
                    .then(|| (a.clone(), label))
            })
            .collect();
        let n = paths.len();
        content
            .when(count > 3 || !query.is_empty(), |d| {
                d.child(box_for(&self.filter, "", w, cx))
            })
            .when(n == 0 && !query.is_empty(), |d| {
                d.child(div().t12().child("No paths match this filter."))
            })
            .when(n > 0, |d| {
                d.child(
                    uniform_list(
                        "project-paths",
                        n,
                        cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                            range
                                .filter_map(|i| {
                                    let (key, label) = paths.get(i)?.clone();
                                    Some(
                                        row()
                                            .w_full()
                                            .h(px(36.))
                                            .child(
                                                div()
                                                    .id(("map", i))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .t12()
                                                    .child(label.clone())
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(label.clone()).build(w, cx)
                                                    }),
                                            )
                                            .child(
                                                button(("unmap", i), "Unmap", Look::Ghost, cx)
                                                    .debug_selector(move || {
                                                        format!("unmap project {i}")
                                                    })
                                                    .on_click(cx.listener(move |s, _, _, cx| {
                                                        if let Some(edit) = &mut s.editor {
                                                            edit.projects.remove(&key);
                                                            cx.notify();
                                                        }
                                                    })),
                                            ),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .w_full()
                    .h(px(n.min(3) as f32 * 36.)),
                )
            })
    }

    fn form(&self, edit: &Editor, f: &Fleet, w: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let title = if edit.index.is_some() {
            "Edit machine"
        } else {
            "Add machine"
        };
        let cancel = button("cancel-machine", "Cancel", Look::Ghost, cx)
            .debug_selector(|| "cancel machine".into())
            .on_click(cx.listener(|s, _, w, cx| {
                if let Some(edit) = &mut s.editor
                    && edit.removing
                {
                    edit.removing = false;
                    s.clear(cx);
                    s.focus(w, cx);
                } else {
                    s.back(w, cx);
                }
            }));
        if let Some(i) = edit.index
            && edit.removing
            && let Some(host) = f.config.hosts.get(i)
        {
            return column().gap(px(12.))
                .child(div().medium().child(format!("Remove {}?", host.name)))
                .child("This removes the connection and project mappings. The remote daemon and its threads keep running.")
                .children(self.error(cx))
                .child(row().justify_end().child(cancel)
                    .child(button("confirm-remove", "Remove machine", Look::Primary, cx)
                        .debug_selector(|| "confirm remove machine".into())
                        .on_click(cx.listener(move |s, _, w, cx| s.save(Ok(Change::Remove(i)), w, cx)))));
        }
        let enabled = edit.enabled;
        let fill = p.fill;
        column()
            .gap(px(12.))
            .child(
                row().child(div().medium().flex_1().child(title)).child(
                    row()
                        .id("enabled")
                        .focus_stop(cx)
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(CONTROL))
                        .hover(move |d| d.bg(fill))
                        .child(check(usize::from(enabled), 1, cx))
                        .child("Enabled")
                        .debug_selector(move || format!("machine enabled {enabled}"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(edit) = &mut s.editor {
                                edit.enabled = !edit.enabled;
                                s.clear(cx);
                            }
                        })),
                ),
            )
            .child(
                row()
                    .child(box_for(&edit.name, "Name", w, cx))
                    .child(box_for(&edit.ssh, "SSH target", w, cx)),
            )
            .child(
                div().t12().text_color(p.text_2).child(
                    "Enter an SSH alias or user@host. Put keys and ports in your SSH config.",
                ),
            )
            .child(box_for(&edit.socket, "Remote socket (optional)", w, cx))
            .child(
                row()
                    .flex_wrap()
                    .child(div().medium().flex_1().child("Global preference"))
                    .child(self.preference(0, edit.preference, None, edit.enabled, cx)),
            )
            .child(self.mappings(edit, w, cx))
            .children(self.error(cx))
            .when_some(self.sample, |d, (_, load)| {
                d.child(
                    div()
                        .t13()
                        .text_color(p.done)
                        .debug_selector(|| "machine connected".into())
                        .child(format!("Connected    {}", reading(load))),
                )
            })
            .child(
                row()
                    .border_t_1()
                    .border_color(p.line)
                    .pt(px(12.))
                    .when(edit.index.is_some(), |d| {
                        d.child(
                            button("remove-machine", "Remove", Look::Ghost, cx)
                                .text_color(p.fault)
                                .debug_selector(|| "remove machine".into())
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some(edit) = &mut s.editor {
                                        edit.removing = true;
                                        s.clear(cx);
                                    }
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(enabled, |d| {
                        d.child(self.test_button(None, "Test connection", cx))
                    })
                    .child(cancel)
                    .child(
                        button("save-machine", "Save", Look::Primary, cx)
                            .debug_selector(|| "save machine".into())
                            .on_click(cx.listener(|s, _, w, cx| {
                                if let Some(edit) = &mut s.editor {
                                    let change = edit.change(cx);
                                    s.save(change, w, cx);
                                }
                            })),
                    ),
            )
    }
}

impl Render for MachineSettings {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(fleet) = self.fleet.upgrade() else {
            return div();
        };
        let f = fleet.read(cx);
        if !f.enabled(cx) || f.active != 0 {
            return div();
        }
        if let Some((picker, _)) = &self.picker {
            return div().child(picker.clone());
        }
        match &self.editor {
            Some(edit) => self.form(edit, f, w, cx),
            None => self.list(f, w, cx),
        }
        .t13()
    }
}
