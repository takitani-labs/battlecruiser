//! Wire IDs never leave their store. The navigator selects a shell before opening a row.
mod settings;
pub(super) use settings::MachineSettings;

use super::*;
use crate::format::now;
use crate::link::{Down, ssh};
use crate::rank;
use crate::store::{Link, Unplugged};
use crate::widgets::button;
use bc_proto::machines::{Agent, Host, Load, Machines, Preference, Teleport};
use bc_proto::{Call, Config, Place, Reply};
use gpui::uniform_list;
use gpui_component::tooltip::Tooltip;
use sha2::{Digest as _, Sha256};
use std::cell::{OnceCell, RefCell};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

const FRESH: Duration = Duration::from_secs(5);

struct Machine {
    name: String,
    store: Option<Entity<Store>>,
    shell: Option<Entity<Shell>>,
    error: Option<String>,
    load: Option<(Instant, Load)>,
    tunnel: Option<ssh::Registration>,
    subscriptions: Vec<Subscription>,
}

impl Machine {
    fn remote(host: &Host) -> Self {
        Self {
            name: host.name.clone(),
            store: None,
            shell: None,
            error: (!host.enabled).then(|| "Disabled".into()),
            load: None,
            tunnel: None,
            subscriptions: vec![],
        }
    }

    fn online<'a>(&self, cx: &'a App) -> Option<&'a Store> {
        let store = self.store.as_ref()?.read(cx);
        (store.link() == &Link::Online
            && !store.waiting_for_watch()
            && store.has(Feature::Machines))
        .then_some(store)
    }

    fn status(&self, cx: &App) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        let Some(store) = &self.store else {
            return "Offline".into();
        };
        let store = store.read(cx);
        match store.link() {
            Link::Online if store.waiting_for_watch() => "Loading".into(),
            Link::Online if !store.has(Feature::Machines) => "Machines off".into(),
            Link::Online => "Online".into(),
            Link::Connecting => "Connecting".into(),
            Link::Down(Down::Unreachable { why, .. } | Down::Lost(why)) => {
                format!("Offline: {why}")
            }
            Link::Down(Down::RemoteVersion { daemon }) => format!("Incompatible protocol {daemon}"),
            Link::Down(_) => "Incompatible build".into(),
        }
    }

    fn display_name(&self) -> &str {
        if self.name == "local" {
            "This PC"
        } else {
            &self.name
        }
    }

    fn label(&self, preference: Preference, cx: &App) -> String {
        let mut text = format!(
            "{}   {}   {preference:?}",
            self.display_name(),
            self.status(cx)
        );
        if let Some((at, load)) = self.load {
            if cx.background_executor().now().duration_since(at) >= FRESH {
                text.push_str("   Last sample");
            }
            let gb = 1024_f64.powi(3);
            text.push_str(&format!(
                "   {} CPUs, {:.0}% busy   {:.1}/{:.1} GiB free",
                load.cpus,
                load.busy,
                load.available as f64 / gb,
                load.total as f64 / gb
            ));
        }
        text
    }
}

#[derive(Clone, PartialEq)]
struct Choice {
    from: usize,
    showing: Showing,
    composer: u64,
    revision: u64,
    worktree: bool,
    agent: Agent,
    project: String,
    config: Config,
}

#[derive(Default)]
struct Search {
    hosts: Vec<Option<HostRows>>,
    query: String,
    matches: Rc<Vec<(usize, ThreadId)>>,
}

struct HostRows {
    revision: u64,
    rows: Vec<(ThreadId, OnceCell<String>)>,
}

struct Picker {
    at: gpui::Point<gpui::Pixels>,
    _dismiss: Subscription,
}

pub struct Fleet {
    tunnels: ssh::Tunnels,
    signals: bool,
    search: RefCell<Search>,
    home: PathBuf,
    config: Machines,
    machines: Vec<Machine>,
    active: usize,
    shell: Entity<Shell>,
    picker: Option<Picker>,
    note: String,
    note_for: Option<(usize, u64)>,
    busy: bool,
}

impl Drop for Fleet {
    fn drop(&mut self) {
        self.tunnels.stop();
    }
}

impl Fleet {
    pub fn new(
        shell: Entity<Shell>,
        home: PathBuf,
        config: std::io::Result<Machines>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (config, note) = match config {
            Ok(m) => (m, String::new()),
            Err(e) => (Machines::default(), format!("machines.json: {e}")),
        };
        let store = shell.read(cx).store.clone();
        let local = Machine {
            name: "local".into(),
            store: Some(store.clone()),
            shell: Some(shell.clone()),
            error: None,
            load: None,
            tunnel: None,
            subscriptions: vec![],
        };
        let mut fleet = Self {
            tunnels: ssh::Tunnels::default(),
            signals: false,
            search: RefCell::default(),
            home,
            config,
            machines: vec![local],
            active: 0,
            shell,
            picker: None,
            note,
            note_for: None,
            busy: false,
        };
        cx.on_app_quit(|f, _| {
            f.tunnels.stop();
            std::future::ready(())
        })
        .detach();
        fleet.attach(window, cx);
        fleet.machines[0]
            .subscriptions
            .push(cx.observe_in(&store, window, |f, _, w, cx| f.sync(w, cx)));
        fleet.sync(window, cx);
        fleet
    }

    fn enabled(&self, cx: &App) -> bool {
        self.machines[0]
            .store
            .as_ref()
            .is_some_and(|s| s.read(cx).has(Feature::Machines))
    }

    pub(crate) fn configured(&self, cx: &App) -> bool {
        self.machines.len() > 1 && self.enabled(cx)
    }

    pub(crate) fn open_picker(
        &mut self,
        event: &gpui::ClickEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(cx) {
            return;
        }
        let window = w.window_handle();
        let fleet = cx.weak_entity();
        let dismiss = cx.intercept_keystrokes(move |event, w, cx| {
            if window == w.window_handle() {
                let _ = fleet.update(cx, |f, cx| f.dismiss_picker(cx));
                if event.keystroke.key == "escape" {
                    keys::stepped(cx);
                    cx.stop_propagation();
                }
            }
        });
        self.picker = Some(Picker {
            at: event.position(),
            _dismiss: dismiss,
        });
        cx.notify();
    }

    fn dismiss_picker(&mut self, cx: &mut Context<Self>) {
        self.picker = None;
        cx.notify();
    }

    pub(crate) fn auto(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.enabled(cx) {
            self.choose(None, w, cx);
        }
    }

    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.config.hosts.is_empty() {
            return;
        }
        if self.active != 0 {
            self.shell.update(cx, |_, cx| cx.notify());
        }
        if !self.enabled(cx) {
            if self.active != 0 {
                self.activate(0, None, w, cx);
            }
            self.picker = None;
            if self.machines[1..].iter().all(|m| {
                m.shell
                    .as_ref()
                    .is_none_or(|s| s.read(cx).pane.read(cx).saved())
            }) {
                self.search = RefCell::default();
                self.machines.truncate(1);
                self.tunnels.stop();
            }
        } else if self.machines.len() == 1 {
            self.machines
                .extend(self.config.hosts.iter().map(Machine::remote));
            self.connect_enabled(w, cx);
        }
        cx.notify();
    }

    fn connect_enabled(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for i in 1..self.machines.len() {
            let m = &self.machines[i];
            if self.config.hosts[i - 1].auto_connect() && m.store.is_none() {
                self.connect(i, w, cx);
            }
        }
    }

    fn open(
        &mut self,
        ssh: String,
        socket: Option<String>,
    ) -> io::Result<(crate::link::Daemon, ssh::Registration)> {
        if !self.signals {
            self.tunnels.on_signals()?;
            self.signals = true;
        }
        let (daemon, guard) = ssh::open(&self.home, ssh, socket)?;
        Ok((daemon, self.tunnels.track(guard)))
    }

    fn connect(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if i == 0 || !self.enabled(cx) {
            return;
        }
        let Some(host) = self.config.hosts.get(i - 1).filter(|h| h.enabled) else {
            return;
        };
        let Some(machine) = self.machines.get(i) else {
            return;
        };
        if let Some(store) = &machine.store {
            store.read(cx).retry_remote();
            return;
        }
        match self.open(host.ssh.clone(), host.socket.clone()) {
            Ok((daemon, guard)) => {
                let machine = &mut self.machines[i];
                let store = cx.new(|cx| Store::for_machine(daemon, machine.name.clone(), cx));
                machine
                    .subscriptions
                    .push(cx.observe_in(&store, w, |f, store, w, cx| {
                        let Some(i) = f
                            .machines
                            .iter()
                            .position(|m| m.store.as_ref() == Some(&store))
                        else {
                            return;
                        };
                        if !f.enabled(cx) {
                            return f.sync(w, cx);
                        }
                        if *store.read(cx).link() != Link::Online {
                            if let Some(m) = f.machines.get_mut(i) {
                                m.load = None;
                            }
                        } else if f.active == i
                            && !store.read(cx).has(Feature::Machines)
                            && !store.read(cx).waiting_for_watch()
                        {
                            f.activate(0, None, w, cx);
                        }
                        if f.active != i {
                            f.shell.update(cx, |_, cx| cx.notify());
                        }
                        cx.notify();
                    }));
                machine.store = Some(store);
                machine.error = None;
                machine.tunnel = Some(guard);
            }
            Err(e) => self.machines[i].error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn attach(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let fleet = cx.weak_entity();
        self.shell.update(cx, |s, cx| {
            s.fleet = Some(fleet.clone());
            s.pane.update(cx, |p, _| p.fleet = Some(fleet.clone()));
        });
        let subscriptions = &mut self.machines[self.active].subscriptions;
        subscriptions.push(cx.observe(&self.shell, |f, _, cx| {
            if !f.config.hosts.is_empty() {
                cx.notify();
            }
        }));
        if self.active != 0 {
            let pane = self.shell.read(cx).pane.clone();
            subscriptions.push(cx.observe_in(&pane, w, |f, pane, w, cx| {
                if !f.enabled(cx) && pane.read(cx).saved() {
                    f.sync(w, cx);
                }
            }));
        }
        w.on_window_should_close(cx, move |w, cx| {
            fleet.update(cx, |f, cx| f.close(w, cx)).unwrap_or(true)
        });
    }

    pub(super) fn unsaved_elsewhere(&self, cx: &App) -> Option<&str> {
        self.machines.iter().enumerate().find_map(|(i, m)| {
            (i != self.active && !m.shell.as_ref()?.read(cx).pane.read(cx).saved())
                .then_some(m.name.as_str())
        })
    }

    pub(super) fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(name) = self.unsaved_elsewhere(cx) {
            self.note = format!("{name} has an unsaved draft. Save it before closing.");
            self.note_for = None;
            cx.notify();
            return false;
        }
        self.shell
            .read(cx)
            .pane
            .clone()
            .update(cx, |p, cx| p.close_for_fleet(w, cx))
    }

    fn activate(
        &mut self,
        to: usize,
        show: Option<Showing>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(machine) = self.machines.get(to) else {
            return;
        };
        if to != 0 && (!self.enabled(cx) || machine.online(cx).is_none()) {
            return;
        }
        let Some(store) = machine.store.clone() else {
            return;
        };
        if self.active != to {
            let shell = self.shell.read(cx);
            if shell.pane.read(cx).is_dictating() {
                self.note = "Finish dictation before switching machines.".into();
                return cx.notify();
            }
            if matches!(shell.reload.at, Step::Saving | Step::Opening(_)) {
                self.note = "Wait for the reload before switching machines.".into();
                return cx.notify();
            }
            self.shell.update(cx, |s, cx| {
                s.paused = Some(cx.palette().scheme);
                s.finding_file = None;
                s.store.update(cx, |s, _| s.foreground = false);
                s.pane.update(cx, |p, cx| p.flush_for_switch(w, cx));
            });
            self.active = to;
            store.update(cx, |s, cx| {
                s.foreground = true;
                cx.set_global(Unplugged(*s.link() != Link::Online));
            });
            if let Some(shell) = &machine.shell {
                self.shell = shell.clone();
                self.shell.update(cx, |s, cx| {
                    s.restore_layout(w, cx);
                    s.sync(w, cx);
                });
            } else {
                let host = &self.config.hosts[to - 1];
                let key = Sha256::digest(format!("{}\0{}\0{:?}", host.name, host.ssh, host.socket));
                let path = self
                    .home
                    .join("remotes")
                    .join(format!("machine-{key:x}.view"));
                self.shell = cx.new(|cx| {
                    let mut shell = Shell::new(store, w, cx);
                    shell.go_on(view::View::read(&path), path, w, cx);
                    shell
                });
                self.machines[to].shell = Some(self.shell.clone());
                self.attach(w, cx);
            }
        }
        self.picker = None;
        self.shell.update(cx, |s, cx| {
            if let Some(what) = show {
                s.open(what, w, cx);
            }
            s.restore(w, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn choice(&self, cx: &App) -> Option<Choice> {
        if !self.enabled(cx) {
            return None;
        }
        let shell = self.shell.read(cx);
        let pane = shell.pane.read(cx);
        let showing = pane.showing()?;
        let source = self.machines[self.active].online(cx)?;
        let (project, config) = match showing {
            Showing::Thread(id) => {
                let t = source.thread(id)?;
                (t.project, t.config.clone())
            }
            Showing::New(id) => (id, pane.config(cx)?),
        };
        let agent = Agent::of(source.account(config.account)?, &config);
        Some(Choice {
            from: self.active,
            showing,
            composer: pane.composer_id,
            revision: source.placement_revision,
            worktree: matches!(showing, Showing::Thread(_)) || pane.wants_worktree(cx),
            agent,
            project: source.project(project)?.path.clone(),
            config,
        })
    }

    fn destination(&self, choice: &Choice, to: usize, cx: &App) -> Option<(ProjectId, Config)> {
        let machine = self.machines.get(to)?;
        let store = machine.online(cx)?;
        if choice.worktree && !store.has(Feature::Worktree) {
            return None;
        }
        if choice.from == to {
            let Showing::New(id) = choice.showing else {
                return None;
            };
            return choice
                .agent
                .accepts(store.account(choice.config.account)?, now())
                .then(|| (id, choice.config.clone()));
        }
        let path = self.config.mapped(choice.from, &choice.project, to)?;
        let project = store.projects().find(|p| p.path == path)?;
        if matches!(choice.showing, Showing::New(_))
            && machine
                .shell
                .as_ref()
                .is_some_and(|s| s.read(cx).pane.read(cx).has_draft(Place::NewIn(project.id)))
        {
            return None;
        }
        let time = now();
        let account = store
            .accounts()
            .filter(|a| choice.agent.accepts(a, time))
            .find(|a| {
                matches!(choice.showing, Showing::Thread(_))
                    || choice
                        .config
                        .model
                        .as_ref()
                        .is_none_or(|model| a.models.iter().any(|m| m.id == *model))
            })?;
        Some((
            project.id,
            Config {
                account: account.id,
                ..choice.config.clone()
            },
        ))
    }

    fn teleport(&mut self, to: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.active != 0 || !self.enabled(cx) {
            return;
        }
        let Some(Choice {
            showing: Showing::New(project),
            agent,
            config,
            project: path,
            ..
        }) = self.choice(cx)
        else {
            return self.say("Choose a local Codex account first.", cx);
        };
        let Some(host) = to
            .checked_sub(1)
            .and_then(|i| self.config.hosts.get(i))
            .filter(|h| h.enabled)
        else {
            return self.say("Enable the destination in Settings > Machines.", cx);
        };
        if agent.engine != "codex"
            || !self.machines[0]
                .online(cx)
                .and_then(|s| s.account(config.account))
                .is_some_and(|a| agent.accepts(a, now()))
        {
            return self.say("Choose an available local Codex account first.", cx);
        }
        let Some(remote) = host.projects.get(&path) else {
            return self.say("Map this project in Settings > Machines first.", cx);
        };
        let route = Teleport {
            machine: host.name.clone(),
            ssh: host.ssh.clone(),
            project: remote.clone(),
            workspace: bc_proto::RequestId::new_v4(),
        };
        let config = Config {
            teleport: Some(Box::new(route)),
            ..config
        };
        self.start_here(0, project, config, false, w, cx);
        self.say(
            "Offline sandbox. Edits stay in a copy of the remote Git commit.",
            cx,
        );
    }

    fn choose(&mut self, to: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let pane = self.shell.read(cx).pane.clone();
        if let Some(Showing::New(project)) = pane.read(cx).showing() {
            pane.update(cx, |p, _| p.require_machine(project, true));
        }
        if self.busy {
            return;
        }
        let Some(choice) = self.choice(cx) else {
            return self.say("Choose a project and an enabled account first.", cx);
        };
        let project = match choice.showing {
            Showing::New(id) => id,
            Showing::Thread(thread) => {
                if let Some(to) = to {
                    self.continue_on(choice, thread, to, w, cx);
                }
                return;
            }
        };
        if to == Some(self.active) {
            if self.destination(&choice, self.active, cx).is_none() {
                return self.say("Check the selected account and worktree settings.", cx);
            }
            return self.start_here(
                self.active,
                project,
                Config {
                    teleport: None,
                    ..choice.config
                },
                choice.worktree,
                w,
                cx,
            );
        }
        if pane.read(cx).has_draft(Place::NewIn(project)) {
            return self.say(
                "Choose Start here for this draft, or clear it before placing a new thread.",
                cx,
            );
        }
        self.busy = true;
        self.note_for = None;
        self.note = if to.is_none() {
            "Measuring load..."
        } else {
            "Checking destination..."
        }
        .into();
        let start = cx.background_executor().now();
        let (tx, rx) = smol::channel::unbounded();
        let local = self.config.mapped(choice.from, &choice.project, 0);
        for i in 0..self.machines.len() {
            let preference = self.config.preference(i, local);
            if to.is_none() {
                self.machines[i].load = None;
                if preference == Preference::Manual {
                    continue;
                }
            } else if to != Some(i) {
                continue;
            }
            let Some(target) = self.destination(&choice, i, cx) else {
                continue;
            };
            let Some(store) = &self.machines[i].store else {
                continue;
            };
            let revision = store.read(cx).placement_revision;
            let weak = store.downgrade();
            let (load, draft, repository) = store.update(cx, |s, _| {
                let load = to.is_none().then(|| s.call(Call::MachineLoad));
                let draft = (i != choice.from).then(|| {
                    s.call(Call::Draft {
                        place: Place::NewIn(target.0),
                    })
                });
                let repository = (choice.worktree && i != choice.from)
                    .then(|| s.call(Call::InRepository { project: target.0 }));
                (load, draft, repository)
            });
            let tx = tx.clone();
            let limit = cx.background_executor().timer(Duration::from_secs(3));
            cx.spawn(async move |_, _| {
                let check = async {
                    let sample = if let Some(load) = load {
                        let Ok(Reply::MachineLoad(load)) = load.await else {
                            return None;
                        };
                        Some(load)
                    } else {
                        None
                    };
                    if let Some(draft) = draft
                        && !matches!(draft.await, Ok(Reply::Draft(d)) if d.prompt.is_empty())
                    {
                        return None;
                    }
                    if let Some(repository) = repository
                        && !matches!(repository.await, Ok(Reply::InRepository(true)))
                    {
                        return None;
                    }
                    Some(sample)
                };
                if let Some(sample) = smol::future::or(check, async {
                    limit.await;
                    None
                })
                .await
                {
                    let _ = tx.try_send((i, weak, revision, target, sample, preference));
                }
            })
            .detach();
        }
        drop(tx);
        cx.spawn_in(w, async move |this, cx| {
            let mut checked = vec![];
            while let Ok(candidate) = rx.recv().await {
                checked.push(candidate);
            }
            let _ = this.update_in(cx, |f, w, cx| {
                if f.choice(cx).as_ref() != Some(&choice)
                    || pane.read(cx).has_draft(Place::NewIn(project))
                    || pane.read(cx).is_dictating()
                    || cx.background_executor().now().duration_since(start) >= FRESH
                {
                    return f.say("The selection changed or expired. Choose a machine again.", cx);
                }
                let best = checked
                    .into_iter()
                    .filter_map(|(i, weak, revision, target, sample, preference)| {
                        let machine = f.machines.get_mut(i)?;
                        let store = machine.store.as_ref()?;
                        if weak.upgrade().as_ref() != Some(store)
                            || store.read(cx).placement_revision != revision
                            || (i == choice.from && !pane.read(cx).draft_loaded())
                        {
                            return None;
                        }
                        let score = if let Some(load) = sample {
                            machine.load = Some((start, load));
                            load.score(preference)?
                        } else {
                            0.
                        };
                        (f.destination(&choice, i, cx)? == target).then_some((score, i, target))
                    })
                    .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                let Some((_, i, (id, config))) = best else {
                    return f.say(if to.is_some() {
                        "Destination unavailable. Check its mapping, account, worktrees and draft, then choose again."
                    } else {
                        "No eligible machine has an empty draft and fresh load with enough CPU and memory. Choose again."
                    }, cx);
                };
                f.start_here(i, id, Config { teleport: None, ..config }, choice.worktree, w, cx);
                if i != choice.from && f.active == i {
                    pane.update(cx, |p, _| p.require_machine(project, false));
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn start_here(
        &mut self,
        to: usize,
        project: ProjectId,
        config: Config,
        worktree: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        self.activate(to, Some(Showing::New(project)), w, cx);
        if self.active != to {
            return;
        }
        self.shell.read(cx).pane.clone().update(cx, |p, cx| {
            p.place_account(project, config, worktree, w, cx)
        });
        self.note.clear();
        self.note_for = None;
    }

    fn say(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.busy = false;
        self.note_for = Some((self.active, self.shell.read(cx).pane.read(cx).composer_id));
        self.note = message.into();
        cx.notify();
    }

    fn continue_on(
        &mut self,
        choice: Choice,
        thread: ThreadId,
        to: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((project, config)) = self.destination(&choice, to, cx) else {
            return self.say(
                "Check the project mapping, connection, account, permission mode and worktree settings.",
                cx,
            );
        };
        let Some(dest) = self.machines[to].store.clone() else {
            return;
        };
        let source = self.shell.read(cx).store.clone();
        let pane = self.shell.read(cx).pane.clone();
        if pane.read(cx).has_draft(Place::Thread(thread)) {
            return self.say("Save or clear the draft before continuing elsewhere.", cx);
        }
        let answer = source.update(cx, |s, _| s.call(Call::ExportThread { thread }));
        self.note_for = None;
        self.busy = true;
        self.note = format!("Preparing {}...", self.machines[to].name);
        cx.spawn_in(w, async move |this, cx| {
            let answer = answer.await;
            let import = this.update_in(cx, |f, _, cx| {
                if f.choice(cx).as_ref() != Some(&choice)
                    || pane.read(cx).has_draft(Place::Thread(thread))
                    || f.machines.get(to).and_then(|m| m.store.as_ref()) != Some(&dest)
                    || f.destination(&choice, to, cx).as_ref() != Some(&(project, config.clone()))
                {
                    f.say("The source or destination changed. Choose again.", cx);
                    return None;
                }
                match answer {
                    Ok(Reply::Transfer(transfer)) if transfer.agent == choice.agent => {
                        return Some(dest.update(cx, |s, _| {
                            s.call(Call::ImportThread {
                                project,
                                account: config.account,
                                transfer,
                            })
                        }));
                    }
                    Err(error) => f.say(error.to_string(), cx),
                    _ => f.say("Unexpected response. Check the account and try again.", cx),
                }
                None
            });
            let Ok(Some(import)) = import else { return };
            let answer = import.await;
            let _ = this.update_in(cx, |f, w, cx| match answer {
                Ok(Reply::Thread(id)) => {
                    if f.enabled(cx)
                        && f.machines.get(to).and_then(|m| m.store.as_ref()) == Some(&dest)
                        && f.choice(cx).as_ref() == Some(&choice)
                    {
                        f.activate(to, Some(Showing::Thread(id)), w, cx);
                    }
                    f.say("Created a separate thread. The original is still open.", cx);
                }
                Err(error) => f.say(format!("{error} The original is still open."), cx),
                _ => f.say(
                    "Check the destination thread list. The original is still open.",
                    cx,
                ),
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Fleet {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.enabled(cx);
        let shell = self.shell.read(cx);
        let pane = shell.pane.read(cx);
        let showing = if shell.showing_links {
            None
        } else {
            pane.showing()
        };
        if self
            .note_for
            .is_some_and(|at| at != (self.active, pane.composer_id))
        {
            self.note.clear();
            self.note_for = None;
        }
        let unsaved = (!enabled).then(|| self.unsaved_elsewhere(cx)).flatten();
        let picker = self.picker.as_ref().filter(|_| enabled);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .when_some(unsaved, |d, host| {
                d.child(div().p(px(8.)).t13().child(format!(
                    "Unsaved draft on {host}. Turn on Machines to check it before closing."
                )))
            })
            .when(enabled && !self.note.is_empty() && picker.is_none(), |d| {
                d.child(self.notice(cx))
            })
            .child(div().flex_1().min_h_0().child(self.shell.clone()))
            .when_some(picker, |d, picker| {
                let width = (w.viewport_size().width - px(16.)).min(px(570.));
                let at = gpui::point(
                    picker.at.x - width / 2.,
                    (picker.at.y + px(22.)).max(px(BAR)),
                );
                d.key_context(context::COVERED)
                    .child(div().absolute().inset_0().occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|f, _, _, cx| f.dismiss_picker(cx)),
                    ))
                    .child(
                        gpui::anchored()
                            .position(at)
                            .snap_to_window_with_margin(px(8.))
                            .child(self.picker(showing, cx).w(width)),
                    )
            })
    }
}

impl Fleet {
    fn notice(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let note = self.note.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .bg(p.raised)
            .child(
                div()
                    .id("machine-note")
                    .flex_1()
                    .cut()
                    .t13()
                    .text_color(p.text)
                    .child(note.clone())
                    .tooltip(move |w, cx| Tooltip::new(note.clone()).build(w, cx)),
            )
            .when(!self.busy, |d| {
                d.child(
                    button("dismiss-machine-note", "Dismiss", Look::Ghost, cx).on_click(
                        cx.listener(|f, _, _, cx| {
                            f.note.clear();
                            f.note_for = None;
                            cx.notify();
                        }),
                    ),
                )
            })
    }

    fn picker(&self, showing: Option<Showing>, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let teleport = self
            .shell
            .read(cx)
            .pane
            .read(cx)
            .config(cx)
            .and_then(|c| c.teleport);
        let title = match showing {
            Some(Showing::New(_)) => "Start a thread on",
            Some(Showing::Thread(_)) if teleport.is_none() => "Continue on another machine",
            _ => "Machines",
        };
        let heading = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .child(div().flex_1().cut().t13().bold().child(title))
            .when_some(teleport, |d, route| {
                let path = route.directory();
                let tip = path.clone();
                d.child(
                    button("teleport-directory", "Copy remote path", Look::Ghost, cx)
                        .map(|d| crate::features::menu(d, Feature::Machines))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .on_click(cx.listener(move |f, _, _, cx| {
                            if f.enabled(cx) {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    path.clone(),
                                ));
                                f.say("Remote checkout path copied.", cx);
                            }
                        })),
                )
            })
            .child(
                button("close-machines", "Close", Look::Ghost, cx)
                    .on_click(cx.listener(|f, _, _, cx| f.dismiss_picker(cx))),
            );
        let list = uniform_list(
            "select-machine",
            self.machines.len(),
            cx.processor(move |f, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| f.machine_row(i, showing, cx))
                    .collect()
            }),
        )
        .h(px((self.machines.len().min(4) as f32) * 36.));
        div()
            .debug_selector(|| "machine picker".into())
            .occlude()
            .rounded(px(crate::theme::CARD))
            .py(px(6.))
            .border_1()
            .border_color(p.line)
            .bg(p.raised)
            .text_color(p.text)
            .child(heading)
            .when(!self.note.is_empty(), |d| d.child(self.notice(cx)))
            .child(list)
    }

    fn machine_row(&self, i: usize, showing: Option<Showing>, cx: &Context<Self>) -> Option<Div> {
        let machine = self.machines.get(i)?;
        let shell = self.shell.read(cx);
        let local = shell
            .current_project(cx)
            .and_then(|id| shell.store.read(cx).project(id))
            .and_then(|p| self.config.mapped(self.active, &p.path, 0));
        let label = machine.label(self.config.preference(i, local), cx);
        let active = i == self.active;
        let online = i == 0 || machine.online(cx).is_some();
        let connect = !online
            && self
                .config
                .hosts
                .get(i - 1)
                .is_some_and(|host| host.enabled);
        let visit = if active {
            "Here"
        } else if connect {
            "Connect"
        } else {
            "Open"
        };
        let look = if online || connect {
            Look::Ghost
        } else {
            Look::Off
        };
        let new = matches!(showing, Some(Showing::New(_)));
        let codex = new
            && self.active == 0
            && i != 0
            && self.config.hosts[i - 1].enabled
            && self.choice(cx).is_some_and(|c| c.agent.engine == "codex");
        let can_move = new
            || self
                .shell
                .read(cx)
                .pane
                .read(cx)
                .config(cx)
                .is_none_or(|c| c.teleport.is_none());
        let placement = if new {
            "Start here"
        } else {
            "Copy and continue"
        };
        let row = div()
            .w_full()
            .flex()
            .items_center()
            .h(px(36.))
            .px(px(8.))
            .gap(px(8.))
            .child(
                button(("visit", i), visit, look, cx)
                    .on_click(cx.listener(move |f, _, w, cx| f.visit(i, None, w, cx))),
            )
            .child(
                div()
                    .id(("host", i))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .t13()
                    .child(label.clone())
                    .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)),
            );
        Some(
            row.when(codex, |d| {
                d.child(button(("teleport", i), "Teleport", Look::Secondary, cx)
                    .map(|d| crate::features::menu(d, Feature::Machines))
                    .tooltip(|w, cx| Tooltip::new("Run Codex tools offline on Linux. Your login stays here. Changes stay on the destination.").build(w, cx))
                    .on_click(cx.listener(move |f, _, w, cx| f.teleport(i, w, cx))))
            }).when(can_move && online && showing.is_some() && (new || !active), |d| {
                d.child(
                    button(("place", i), placement, Look::Secondary, cx)
                        .map(|d| crate::features::menu(d, Feature::Machines))
                        .on_click(cx.listener(move |f, _, w, cx| f.choose(Some(i), w, cx))),
                )
            }),
        )
    }

    fn visit(
        &mut self,
        i: usize,
        thread: Option<ThreadId>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(cx) {
            return;
        }
        if i != 0 && self.machines.get(i).and_then(|m| m.online(cx)).is_none() {
            self.connect(i, w, cx);
            self.note = "Open the machine when it is online.".into();
            cx.notify();
            return;
        }
        if !self.busy {
            self.note.clear();
        }
        self.activate(i, thread.map(Showing::Thread), w, cx);
    }

    fn others(&self, query: &str, cx: &App) -> Rc<Vec<(usize, ThreadId)>> {
        let mut search = self.search.borrow_mut();
        let mut changed = search.hosts.len() != self.machines.len();
        search.hosts.resize_with(self.machines.len(), || None);
        for (i, cached) in search.hosts.iter_mut().enumerate() {
            let store = self.machines[i].online(cx).filter(|_| i != self.active);
            if cached.as_ref().map(|rows| rows.revision) == store.map(|s| s.search_revision) {
                continue;
            }
            changed = true;
            *cached = store.map(|store| HostRows {
                revision: store.search_revision,
                rows: store.threads().map(|t| (t.id, OnceCell::new())).collect(),
            });
        }
        if !changed && search.query == query {
            return search.matches.clone();
        }
        let folded = rank::fold(query);
        let words = folded.split_whitespace().collect::<Vec<_>>();
        let mut matches = Vec::new();
        for (i, cached) in search.hosts.iter().enumerate() {
            let machine = &self.machines[i];
            let (Some(cached), Some(store)) = (cached, machine.online(cx)) else {
                continue;
            };
            for (id, name) in &cached.rows {
                let Some(t) = store.thread(*id) else { continue };
                let show = if words.is_empty() {
                    t.is_open()
                } else {
                    let name = name.get_or_init(|| {
                        let project = store.project(t.project).map_or("", |p| p.name.as_str());
                        let account = store
                            .account(t.config.account)
                            .map(|a| store.label(a))
                            .unwrap_or_default();
                        rank::fold(&format!("{} {} {project} {account}", machine.name, t.title))
                    });
                    rank::has_words(&words, name)
                };
                if show {
                    matches.push((t.order(), (i, *id)));
                }
            }
        }
        matches.sort_by(|a, b| a.0.cmp(&b.0));
        query.clone_into(&mut search.query);
        search.matches = Rc::new(matches.into_iter().map(|(_, row)| row).collect());
        search.matches.clone()
    }
}

impl Shell {
    pub(super) fn other_machines(&self, cx: &Context<Self>) -> Option<Div> {
        let fleet = self.fleet.as_ref()?.upgrade()?;
        let f = fleet.read(cx);
        if !f.configured(cx) {
            return None;
        }
        let rows = f.others(&self.filter.read(cx).value(), cx);
        let count = rows.len();
        let here = f.machines[f.active].display_name().to_owned();
        let weak = fleet.downgrade();
        let list = uniform_list(
            "other-threads",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let fleet = fleet.read(cx);
                range
                    .filter_map(|r| {
                        let &(i, id) = rows.get(r)?;
                        let m = fleet.machines.get(i)?;
                        let store = m.online(cx)?;
                        let t = store.thread(id)?;
                        let project = store.project(t.project)?;
                        let state = threads::state(t, now()).map(threads::word).unwrap_or(
                            if t.closed.is_some() {
                                "Closed"
                            } else if t.snoozed.is_some() {
                                "Snoozed"
                            } else {
                                ""
                            },
                        );
                        let label = format!("{}  /  {}   {state}", m.display_name(), project.name);
                        let title = t.title.clone();
                        let weak = s.fleet.clone()?;
                        let fill = cx.palette().fill;
                        Some(
                            div()
                                .id(("other-thread", r))
                                .debug_selector(|| format!("other thread {r}"))
                                .flex()
                                .flex_col()
                                .h(px(44.))
                                .px(px(14.))
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(fill))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .t12()
                                        .text_color(cx.palette().text_2)
                                        .child(div().flex_1().cut().child(label))
                                        .children(threads::machine(store, t, None, cx)),
                                )
                                .child(div().t13().truncate().child(title))
                                .on_click(move |_, w, cx| {
                                    let _ = weak.update(cx, |f, cx| f.visit(i, Some(id), w, cx));
                                }),
                        )
                    })
                    .collect()
            }),
        )
        .size_full();
        let heading = |title: String| {
            div()
                .px(px(14.))
                .py(px(4.))
                .t12()
                .medium()
                .text_color(cx.palette().text_2)
                .child(title)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .max_h(gpui::relative(0.43))
                .when(count > 0, |d| {
                    d.child(heading(format!("Other machines ({count})")))
                        .child(div().min_h_0().h(px(count.min(7) as f32 * 44.)).child(list))
                })
                .child(
                    heading(here)
                        .id("machines")
                        .debug_selector(|| "switch machines".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .child(icon("icons/chevron-down.svg", 12., cx.palette().text_2))
                        .map(|d| crate::features::menu(d, Feature::Machines))
                        .on_click(move |event, w, cx| {
                            let _ = weak.update(cx, |f, cx| f.open_picker(event, w, cx));
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests;
