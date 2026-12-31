use super::*;
use crate::shell::accounts::check;
use crate::theme::CONTROL;
use crate::widgets::{Focusable as _, field, input, waiting};
use bc_proto::machines::check_target;
use gpui::WeakEntity;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;

enum Change {
    Local(Preference),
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
        let mut disconnect = None;
        match change {
            Change::Local(p) => config.local = p,
            Change::Add(host) => config.hosts.push(host),
            Change::Replace(i, host) => {
                let old = config
                    .hosts
                    .get_mut(i)
                    .ok_or_else(|| io::Error::other("This machine was removed."))?;
                if old.name != host.name
                    || old.ssh != host.ssh
                    || old.socket != host.socket
                    || old.enabled != host.enabled
                    || (old.preference != Preference::Manual
                        && host.preference == Preference::Manual)
                {
                    disconnect = Some(i);
                }
                *old = host;
            }
            Change::Remove(i) => {
                if i >= config.hosts.len() {
                    return Err(io::Error::other("This machine was removed."));
                }
                config.hosts.remove(i);
                disconnect = Some(i);
            }
        }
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
        self.machines[0].preference = self.config.local;
        for (m, h) in self.machines[1..].iter_mut().zip(&self.config.hosts) {
            m.preference = h.preference;
        }
        self.note.clear();
        self.note_for = None;
        self.expanded = false;
        self.connect_enabled(w, cx);
        self.shell.update(cx, |_, cx| cx.notify());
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
    editor: Option<Editor>,
    error: Option<String>,
    testing: Option<(Option<usize>, Task<()>)>,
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
            editor: None,
            error: None,
            testing: None,
            sample: None,
        }
    }

    pub(in crate::shell) fn focus(&self, w: &mut Window, cx: &mut App) {
        if let Some(edit) = &self.editor {
            edit.name.focus_handle(cx).focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
    }

    pub(in crate::shell) fn cancel_test(&mut self) {
        self.testing = None;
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
            Ok(()) => self.back(w, cx),
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
            }
        }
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
    fn preference(&self, selected: Preference, cx: &Context<Self>) -> Div {
        use Preference::*;
        let p = cx.palette();
        let options = [Prefer, Normal, Less, Manual]
            .into_iter()
            .enumerate()
            .map(|(i, option)| {
                let label = format!("{option:?}");
                button(("preference", i), label.clone(), Look::Ghost, cx)
                    .debug_selector(move || format!("preference {label}"))
                    .when(selected == option, |d| d.bg(p.selected).text_color(p.text))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(edit) = &mut s.editor {
                            edit.preference = option;
                            cx.notify();
                        } else {
                            s.save(Ok(Change::Local(option)), w, cx);
                        }
                    }))
            });
        let hint = match selected {
            Prefer => "Auto gives this machine twice the normal weight.",
            Normal => "Auto compares available CPU and memory at normal weight.",
            Less => "Auto gives this machine half the normal weight.",
            Manual if self.editor.is_some() => "Connect on demand. Auto skips this machine.",
            Manual => "Auto skips this machine. You can still choose Start here.",
        };
        column()
            .child(
                row()
                    .flex_wrap()
                    .child(div().medium().flex_1().child("Auto preference"))
                    .child(row().gap(px(2.)).children(options)),
            )
            .child(div().t12().text_color(p.text_2).child(hint))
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
                .gap(px(14.))
                .child(
                    row()
                        .child(icon("icons/cpu.svg", 17., p.text_2))
                        .child(
                            column()
                                .flex_1()
                                .child(div().medium().child("This computer"))
                                .child(div().t12().text_color(p.text_2).child(
                                    local.load.map_or_else(
                                        || "Run agents and checks locally".to_owned(),
                                        |(_, l)| format!("Last check    {}", reading(l)),
                                    ),
                                )),
                        )
                        .child(self.test_button(Some(0), "Check load", cx)),
                )
                .child(self.preference(f.config.local, cx))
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
                            let label =
                                format!("{}    {}    {:?}", h.name, m.status(cx), h.preference);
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
                            Some(
                                row()
                                    .w_full()
                                    .h(px(62.))
                                    .border_b_1()
                                    .border_color(p.line)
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
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                s.edit(Some(i), w, cx)
                                            })),
                                    ),
                            )
                        })
                        .collect()
                }),
            )
            .w_full()
            .h(px(count.min(4) as f32 * 62.)),
        )
    }

    fn add_mapping(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editor else { return };
        let Some(fleet) = self.fleet.upgrade() else {
            return;
        };
        let shell = fleet.read(cx).shell.read(cx);
        let path = shell
            .current_project(cx)
            .and_then(|id| shell.store.read(cx).project(id))
            .map(|p| p.path.as_str())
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
            .child(self.preference(edit.preference, cx))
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
        match &self.editor {
            Some(edit) => self.form(edit, f, w, cx),
            None => self.list(f, w, cx),
        }
        .t13()
    }
}
