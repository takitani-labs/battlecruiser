use super::*;
use crate::shell::tests::{key, project, snapshot};
use crate::store::{any_call, next_call};
use bc_proto::{AccountId, Draft, RemoteCheck, ServerMsg};
use gpui::{TestAppContext, VisualTestContext, size};
use gpui_component::{Root, theme::ThemeMode};

#[test]
fn placement_requires_an_enabled_compatible_account() {
    let mut data = snapshot(1);
    let mut account = data.accounts.remove(0);
    let mut agent = Agent::of(&account, &data.threads[0].config);
    assert!(agent.accepts(&account, 100));
    account.used = Some(false);
    assert!(!agent.accepts(&account, 100));
    account.used = Some(true);
    account.present = false;
    assert!(!agent.accepts(&account, 100));
    account.present = true;
    account.limited_until = Some(101);
    assert!(!agent.accepts(&account, 100));
    assert!(agent.accepts(&account, 101));
    account.engine = "codex".into();
    assert!(!agent.accepts(&account, 101));
    account.engine = agent.engine.clone();
    account.mode = Some(bc_proto::Mode {
        name: "full".into(),
        full: true,
    });
    assert!(!agent.accepts(&account, 101));
    agent.mode = Some("read-only".into());
    assert!(!agent.accepts(&account, 101));
    account.modes.push(bc_proto::ModeChoice {
        id: "read-only".into(),
        name: "Read only".into(),
        does: String::new(),
    });
    assert!(agent.accepts(&account, 101));
}

struct Fixture {
    _home: tempfile::TempDir,
    fleet: Entity<Fleet>,
    shell: Entity<Shell>,
    local: Entity<Store>,
    remote: Entity<Store>,
    sends: Vec<smol::channel::Receiver<Vec<u8>>>,
}

fn setup(cx: &mut TestAppContext, count: i64) -> (Fixture, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::theme::apply(ThemeMode::Dark, cx);
        keys::bind(cx);
    });
    let home = tempfile::tempdir().unwrap();
    let mut views = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let mut sends = vec![];
        let local = cx.new(|cx| {
            let (s, tx) = Store::fake(snapshot(count), cx);
            sends.push(tx);
            s
        });
        let remote = cx.new(|cx| {
            let mut data = snapshot(3 * count);
            data.projects
                .extend((4..=400).map(|i| project(i, &format!("dir{i}"))));
            data.projects[0].path = "/there".into();
            data.threads[0].title = "on another host".into();
            data.accounts[0].id = AccountId(17);
            for row in &mut data.threads {
                row.config.account = AccountId(17);
            }
            let (mut s, tx) = Store::fake(data, cx);
            s.fake_remote("lab");
            s.foreground = false;
            sends.push(tx);
            s
        });
        let shell = cx.new(|cx| Shell::new(local.clone(), w, cx));
        let fleet = cx.new(|cx| {
            let mut f = Fleet::new(
                shell.clone(),
                home.path().into(),
                Ok(Machines::default()),
                w,
                cx,
            );
            f.config = serde_json::from_str(
                r#"{"hosts":[{"name":"lab","ssh":"box","preference":"prefer","projects":{"/work/café":"/there"}}]}"#,
            )
            .unwrap();
            std::fs::write(
                home.path().join("machines.json"),
                f.config.encode().unwrap(),
            )
            .unwrap();
            let mut machine = Machine::remote(&f.config.hosts[0]);
            machine.store = Some(remote.clone());
            f.machines.push(machine);
            f
        });
        views = Some((fleet.clone(), shell, local, remote, sends));
        Root::new(fleet, w, cx).bordered(false)
    });
    let (fleet, shell, local, remote, sends) = views.unwrap();
    cx.update(|w, _| w.activate_window());
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.run_until_parked();
    (
        Fixture {
            _home: home,
            fleet,
            shell,
            local,
            remote,
            sends,
        },
        cx,
    )
}

impl Fixture {
    fn new_thread(&self, i: usize, cx: &mut VisualTestContext) {
        self.fleet.update_in(cx, |f, w, cx| {
            f.activate(i, Some(Showing::New(ProjectId(1))), w, cx)
        });
        cx.run_until_parked();
        let store = if i == 0 { &self.local } else { &self.remote };
        while !self.sends[i].is_empty() {
            let (id, call) = any_call(&self.sends[i]);
            let reply = match call {
                Call::InRepository { .. } => Reply::InRepository(true),
                Call::Draft { .. } => Reply::Draft(Draft::default()),
                _ => continue,
            };
            store.update(cx, |s, cx| s.reply(id, Ok(reply), cx));
        }
        cx.run_until_parked();
    }

    fn choose(&self, to: Option<usize>, cx: &mut VisualTestContext) {
        self.fleet.update_in(cx, |f, w, cx| f.choose(to, w, cx));
        cx.run_until_parked();
    }

    fn no_start(&self) {
        for calls in &self.sends {
            while !calls.is_empty() {
                assert!(!matches!(
                    any_call(calls).1,
                    Call::Start { .. } | Call::StartInteractive { .. } | Call::Interact { .. }
                ));
            }
        }
    }
}

#[gpui::test]
fn the_header_distinguishes_the_agent_from_remote_checks_in_native_and_hybrid(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx, 1);
    let id = ThreadId(1);
    let show = |i, cx: &mut VisualTestContext| {
        app.fleet.update_in(cx, |f, w, cx| {
            f.activate(i, Some(Showing::Thread(id)), w, cx)
        });
        cx.run_until_parked();
    };
    show(0, cx);
    let here = "thread machine Agent on this PC";
    assert!(cx.debug_bounds(here).is_some());
    assert!(cx.debug_bounds("machine picker").is_none());
    press(cx, here);
    assert!(cx.debug_bounds("machine picker").is_some());
    key(cx, "escape");
    assert!(cx.debug_bounds("machine picker").is_none());
    press(cx, "switch machines");
    assert!(cx.debug_bounds("machine picker").is_some());
    key(cx, "escape");
    let checks = ServerMsg::RemoteChecks(
        [(
            id,
            RemoteCheck::Running(["build".into(), "lab".into()].into()),
        )]
        .into(),
    );
    app.local.update(cx, |s, cx| s.push(checks, cx));
    cx.run_until_parked();
    let local = "thread machine Checks running on build, lab";
    let remote = "thread machine Agent on lab";
    let row = "thread host 1 build, lab";
    assert!(cx.debug_bounds("machine detail Agent on this PC").is_some());
    assert!(cx.debug_bounds(row).is_some());
    assert!(cx.debug_bounds(local).is_some());
    assert!(cx.debug_bounds(remote).is_none());
    show(1, cx);
    assert!(cx.debug_bounds(local).is_none());
    assert!(cx.debug_bounds(remote).is_some());
    assert!(cx.debug_bounds(row).is_some());
    let mut opened = false;
    while !app.sends[1].is_empty() {
        let (call, what) = any_call(&app.sends[1]);
        if what == (Call::Open { thread: id }) {
            opened = true;
            app.remote.update(cx, |s, cx| {
                s.reply(call, Ok(Reply::Opened(Default::default())), cx)
            });
        }
    }
    assert!(opened);
    cx.run_until_parked();
    assert!(cx.debug_bounds(remote).is_some());
    assert!(cx.debug_bounds("hybrid terminal").is_none());
    app.remote.update(cx, |s, cx| {
        s.push(
            ServerMsg::Change(bc_proto::Change {
                thread: id,
                live: Some(bc_proto::Live {
                    interactive: Some(bc_proto::Interactive {
                        instance: bc_proto::RequestId::new_v4(),
                        ready: true,
                        detached: false,
                        recorded: true,
                        prompt: None,
                    }),
                    ..Default::default()
                }),
                items: vec![],
                turns: vec![],
                removed: vec![],
            }),
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("hybrid terminal").is_some());
    assert!(cx.debug_bounds(remote).is_some());
    app.remote.update(cx, |s, cx| {
        s.push(
            ServerMsg::RemoteChecks([(id, RemoteCheck::Running(["worker".into()].into()))].into()),
            cx,
        )
    });
    cx.simulate_resize(size(px(540.), px(600.)));
    cx.run_until_parked();
    let narrow = cx
        .debug_bounds("thread machine Checks running on worker")
        .unwrap();
    assert!(narrow.origin.y < px(BAR));
    assert!(narrow.size.width >= px(200.));
    assert!(cx.debug_bounds("machine detail Agent on lab").is_some());
    cx.simulate_resize(size(px(1200.), px(800.)));
    show(0, cx);
    assert!(cx.debug_bounds(local).is_some());
    app.local.update(cx, |s, cx| {
        s.push(
            ServerMsg::RemoteChecks([(id, RemoteCheck::Last("lab".into()))].into()),
            cx,
        )
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds(local).is_none());
    assert!(cx.debug_bounds(remote).is_none());
    assert!(cx.debug_bounds(row).is_none());
    assert!(cx.debug_bounds(here).is_some());
    assert!(
        cx.debug_bounds("machine detail Last remote check on lab")
            .is_some()
    );
    app.new_thread(1, cx);
    assert!(cx.debug_bounds("thread machine Start on lab").is_some());
    app.new_thread(0, cx);
    let start = cx.debug_bounds("thread machine Start on this PC").unwrap();
    assert!(start.size.width >= px(150.));
    assert!(cx.debug_bounds("auto place").is_some());
    assert!(
        cx.debug_bounds("machine detail Last remote check on lab")
            .is_none()
    );
}

#[gpui::test]
fn colliding_ids_search_choose_and_return_to_the_original_store(cx: &mut TestAppContext) {
    let (
        Fixture {
            _home,
            fleet,
            shell,
            local,
            remote,
            sends,
        },
        cx,
    ) = setup(cx, 1000);
    let row = cx.debug_bounds("other thread 0").unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    fleet.read_with(cx, |f, _| assert_eq!(f.active, 1));
    remote.update(cx, |s, cx| s.push(ServerMsg::InWorktrees(true), cx));
    cx.update(|w, cx| {
        fleet.update(cx, |f, cx| {
            f.visit(0, None, w, cx);
            assert_eq!(f.others("", cx).len(), 3000);
            assert_eq!(f.others("another host", cx).as_slice(), [(1, ThreadId(1))]);
            f.visit(1, Some(ThreadId(1)), w, cx);
            assert_ne!(f.shell, shell);
            assert_eq!(f.shell.read(cx).store, remote);
            assert_eq!(
                f.shell.read(cx).pane.read(cx).showing(),
                Some(Showing::Thread(ThreadId(1)))
            );
            assert_eq!(f.others("", cx).len(), 1000);
            f.visit(0, Some(ThreadId(1)), w, cx);
            assert_eq!(f.shell, shell);
            assert_eq!(f.shell.read(cx).store, local);
            shell.update(cx, |s, cx| s.open(Showing::New(ProjectId(1)), w, cx));
            let choice = f.choice(cx).unwrap();
            assert_eq!(
                f.destination(&choice, 1, cx).unwrap().1.account,
                AccountId(17)
            );
            f.choose(None, w, cx);
        });
    });
    cx.run_until_parked();
    for (i, store) in [&local, &remote].into_iter().enumerate() {
        let id = loop {
            if let (id, Call::MachineLoad) = next_call(&sends[i]) {
                break id;
            }
        };
        let load = Load {
            cpus: 8,
            busy: if i == 0 { 95. } else { 25. },
            available: 100,
            total: 200,
        };
        store.update(cx, |s, cx| s.reply(id, Ok(Reply::MachineLoad(load)), cx));
    }
    cx.run_until_parked();
    let (id, call) = next_call(&sends[1]);
    assert_eq!(
        call,
        Call::Draft {
            place: Place::NewIn(ProjectId(1))
        }
    );
    remote.update(cx, |s, cx| {
        s.reply(id, Ok(Reply::Draft(Draft::default())), cx)
    });
    cx.run_until_parked();
    fleet.read_with(cx, |f, cx| {
        assert_eq!(f.active, 1);
        assert_eq!(
            f.shell.read(cx).pane.read(cx).showing(),
            Some(Showing::New(ProjectId(1)))
        );
        assert_eq!(
            f.shell.read(cx).pane.read(cx).config(cx).unwrap().account,
            AccountId(17)
        );
        assert!(!f.shell.read(cx).pane.read(cx).wants_worktree(cx));
        assert_eq!(
            shell.read(cx).pane.read(cx).showing(),
            Some(Showing::New(ProjectId(1)))
        );
    });
    local.update(cx, |s, cx| {
        s.push(ServerMsg::Off([Feature::Machines].into()), cx)
    });
    cx.run_until_parked();
    fleet.read_with(cx, |f, _| assert_eq!(f.active, 0));
}

#[gpui::test]
fn typing_during_placement_needs_an_explicit_choice_before_sending(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.new_thread(0, cx);
    app.choose(Some(1), cx);
    let (id, call) = next_call(&app.sends[1]);
    assert!(matches!(call, Call::Draft { .. }));
    let button = cx.debug_bounds("agent view").unwrap();
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    app.no_start();
    cx.dispatch_action(crate::keys::SetAgentView(crate::pane::AgentView::Split));
    cx.run_until_parked();
    app.no_start();
    key(cx, "h i enter");
    app.no_start();
    app.remote.update(cx, |s, cx| {
        s.reply(id, Ok(Reply::Draft(Draft::default())), cx)
    });
    cx.run_until_parked();
    app.fleet.read_with(cx, |f, _| {
        assert_eq!(f.active, 0);
        assert!(!f.busy);
    });
    key(cx, "enter");
    app.no_start();
    app.choose(Some(0), cx);
    key(cx, "enter");
    assert!(
        matches!(next_call(&app.sends[0]).1, Call::StartInteractive { prompt, .. } if prompt.text == "hi")
    );
}

#[gpui::test]
fn a_missing_draft_reply_expires_and_a_late_answer_cannot_place(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.new_thread(0, cx);
    app.choose(None, cx);
    for (i, store) in [&app.local, &app.remote].into_iter().enumerate() {
        let (id, call) = next_call(&app.sends[i]);
        assert_eq!(call, Call::MachineLoad);
        let load = Load {
            cpus: 8,
            busy: if i == 0 { 99. } else { 20. },
            available: 100,
            total: 200,
        };
        store.update(cx, |s, cx| s.reply(id, Ok(Reply::MachineLoad(load)), cx));
    }
    let (id, call) = next_call(&app.sends[1]);
    assert!(matches!(call, Call::Draft { .. }));
    cx.executor().advance_clock(FRESH);
    cx.run_until_parked();
    app.fleet.read_with(cx, |f, _| assert!(!f.busy));
    app.remote.update(cx, |s, cx| {
        s.reply(id, Ok(Reply::Draft(Draft::default())), cx)
    });
    cx.run_until_parked();
    app.fleet.read_with(cx, |f, _| assert_eq!(f.active, 0));
    key(cx, "a enter");
    app.no_start();
}

#[gpui::test]
fn auto_skips_a_preferred_machine_with_a_persisted_draft(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.new_thread(0, cx);
    app.choose(None, cx);
    let sample = Load {
        cpus: 8,
        busy: 20.,
        available: 100,
        total: 200,
    };
    for (i, store) in [&app.local, &app.remote].into_iter().enumerate() {
        let (id, call) = next_call(&app.sends[i]);
        assert_eq!(call, Call::MachineLoad);
        store.update(cx, |s, cx| s.reply(id, Ok(Reply::MachineLoad(sample)), cx));
    }
    let (id, call) = next_call(&app.sends[1]);
    assert!(matches!(call, Call::Draft { .. }));
    let draft = Draft {
        prompt: "kept".into(),
        worktree: None,
    };
    app.remote
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Draft(draft)), cx));
    cx.run_until_parked();
    app.fleet.read_with(cx, |f, _| {
        assert_eq!(f.active, 0);
        assert!(f.note.is_empty());
        assert!(!f.busy);
    });
    key(cx, "a enter");
    assert!(matches!(
        next_call(&app.sends[0]).1,
        Call::StartInteractive {
            worktree: false,
            ..
        }
    ));
}

#[gpui::test]
fn a_private_worktree_must_survive_placement_and_send(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.new_thread(0, cx);
    app.shell
        .update(cx, |s, cx| s.pane.update(cx, |p, cx| p.toggle_worktree(cx)));
    app.remote.update(cx, |s, cx| {
        s.push(ServerMsg::Off([Feature::Worktree].into()), cx)
    });
    app.fleet.read_with(cx, |f, cx| {
        let choice = f.choice(cx).unwrap();
        assert!(choice.worktree);
        assert!(f.destination(&choice, 1, cx).is_none());
    });
    app.remote
        .update(cx, |s, cx| s.push(ServerMsg::Off(Default::default()), cx));
    app.choose(Some(1), cx);
    for reply in [Reply::Draft(Draft::default()), Reply::InRepository(true)] {
        let (id, _) = next_call(&app.sends[1]);
        app.remote.update(cx, |s, cx| s.reply(id, Ok(reply), cx));
    }
    cx.run_until_parked();
    app.fleet.read_with(cx, |f, cx| {
        assert_eq!(f.active, 1);
        assert!(f.shell.read(cx).pane.read(cx).wants_worktree(cx));
    });
    app.remote.update(cx, |s, cx| {
        s.push(ServerMsg::Off([Feature::Worktree].into()), cx)
    });
    key(cx, "a enter");
    app.no_start();
    app.remote
        .update(cx, |s, cx| s.push(ServerMsg::Off(Default::default()), cx));
    key(cx, "enter");
    assert!(matches!(
        next_call(&app.sends[1]).1,
        Call::StartInteractive { worktree: true, .. }
    ));
}

#[gpui::test]
fn disabling_machines_during_close_keeps_the_local_draft_and_workspace(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.new_thread(0, cx);
    app.new_thread(1, cx);
    key(cx, "r");
    assert!(!cx.simulate_close());
    let (id, call) = next_call(&app.sends[1]);
    assert!(matches!(call, Call::SaveDraft { .. }));
    app.local.update(cx, |s, cx| {
        s.push(ServerMsg::Off([Feature::Machines].into()), cx)
    });
    cx.run_until_parked();
    assert!(!cx.simulate_close());
    app.shell.update_in(cx, |s, w, cx| s.quit(w, cx));
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    app.fleet.read_with(cx, |f, cx| {
        assert_eq!(f.active, 0);
        assert_eq!(f.unsaved_elsewhere(cx), Some("lab"));
        assert!(app.local.read(cx).foreground);
        assert!(!app.remote.read(cx).foreground);
    });
    app.shell.update_in(cx, |s, w, cx| s.reload(w, cx));
    app.shell.read_with(cx, |s, _| {
        assert!(matches!(&s.reload.at, Step::Failed(why) if why.contains("lab")))
    });
    key(cx, "l");
    app.remote
        .update(cx, |s, cx| s.reply(id, Ok(Reply::Done), cx));
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    app.fleet.read_with(cx, |f, cx| {
        assert_eq!(f.active, 0);
        assert_eq!(f.machines.len(), 1);
        assert!(!f.shell.read(cx).pane.read(cx).saved());
    });
}

#[gpui::test]
fn dictation_blocks_switching_and_returning_restores_the_local_layout(cx: &mut TestAppContext) {
    use crate::theme::{Scheme, Width};
    let (app, cx) = setup(cx, 1);
    app.new_thread(0, cx);
    app.shell.update_in(cx, |s, w, cx| {
        Scheme::Nord.select(w, cx);
        s.threads.update(cx, |list, _| {
            std::sync::Arc::make_mut(&mut list.layout).width = Width::Wide
        });
        s.dictate(w, cx);
    });
    app.fleet.update_in(cx, |f, w, cx| {
        f.visit(1, None, w, cx);
        assert_eq!(f.active, 0);
        assert!(f.shell.read(cx).pane.read(cx).is_dictating());
        app.shell.update(cx, |s, cx| s.dictate(w, cx));
        f.visit(1, None, w, cx);
        assert_eq!(f.active, 1);
        Scheme::Light.select(w, cx);
        app.shell.update(cx, |s, cx| {
            s.pane.update(cx, |p, cx| {
                p.dictate(w, cx);
                assert!(!p.is_dictating());
            })
        });
        f.visit(0, None, w, cx);
        assert_eq!(cx.palette().scheme, Scheme::Nord);
        assert_eq!(*cx.global::<Width>(), Width::Wide);
    });
}

#[gpui::test]
fn activity_reuses_matches_but_a_rename_invalidates_them(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    key(cx, "ctrl-k a n o t h e r space h o s t");
    let rows = app
        .fleet
        .read_with(cx, |f, cx| f.others("another host", cx));
    assert_eq!(rows.as_slice(), [(1, ThreadId(1))]);
    let mut thread = app
        .remote
        .read_with(cx, |s, _| s.thread(ThreadId(1)).unwrap().clone());
    thread.state = bc_proto::State::Working;
    app.remote
        .update(cx, |s, cx| s.push(ServerMsg::Thread(thread.clone()), cx));
    app.fleet.read_with(cx, |f, cx| {
        assert!(Rc::ptr_eq(&rows, &f.others("another host", cx)))
    });
    thread.title = "renamed".into();
    app.remote
        .update(cx, |s, cx| s.push(ServerMsg::Thread(thread), cx));
    app.fleet
        .read_with(cx, |f, cx| assert!(f.others("another host", cx).is_empty()));
}

fn press(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    cx.run_until_parked();
}

fn fill(cx: &mut VisualTestContext, field: &'static str, value: &str) {
    press(cx, field);
    key(cx, "ctrl-a");
    cx.simulate_input(value);
    cx.run_until_parked();
}

#[gpui::test]
fn settings_can_remove_the_last_machine_and_add_the_first_without_reopening(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx, 1);
    let read = || Machines::read(app._home.path()).unwrap();
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    press(cx, "edit machine 0");
    press(cx, "remove machine");
    assert_eq!(read().hosts.len(), 1);
    press(cx, "confirm remove machine");
    assert!(read().hosts.is_empty());
    app.fleet
        .read_with(cx, |f, _| assert_eq!(f.machines.len(), 1));
    key(cx, "escape ctrl-,");
    press(cx, "section Machines");
    press(cx, "preference Less");
    assert_eq!(read().local, Preference::Less);
    press(cx, "add machine");
    fill(cx, "machine input Name", "new-host");
    fill(cx, "machine input SSH target", "-bad");
    press(cx, "check machine None");
    assert!(cx.debug_bounds("machine error").is_some());
    press(cx, "machine enabled true");
    fill(cx, "machine input SSH target", "dev@desk");
    fill(cx, "machine input Remote socket (optional)", "/srv/socket");
    press(cx, "preference Manual");
    press(cx, "add mapping");
    fill(cx, "machine input Local path", "/work/app");
    fill(cx, "machine input Remote path", "/srv/app");
    press(cx, "save machine");
    let config = read();
    assert_eq!(config.hosts.len(), 1);
    let h = &config.hosts[0];
    assert_eq!(h.name, "new-host");
    assert_eq!(h.ssh, "dev@desk");
    assert_eq!(h.socket.as_deref(), Some("/srv/socket"));
    assert!(!h.enabled);
    assert!(!h.docker);
    assert_eq!(h.preference, Preference::Manual);
    assert_eq!(config.mapped(0, "/work/app", 1), Some("/srv/app"));
    press(cx, "edit machine 0");
    press(cx, "machine enabled false");
    press(cx, "save machine");
    assert!(read().hosts[0].enabled);
    app.fleet.read_with(cx, |f, _| {
        assert_eq!(f.machines.len(), 2);
        assert!(f.machines[1].store.is_none());
        assert!(f.machines[1].error.is_none());
        assert_eq!(f.config, read());
    });
}

#[gpui::test]
fn settings_checks_load_on_demand_and_keeps_the_open_store(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    let load = Load {
        cpus: 8,
        busy: 40.,
        available: 4 << 30,
        total: 8 << 30,
    };
    for (i, selector) in ["check machine Some(0)", "check machine Some(1)"]
        .into_iter()
        .enumerate()
    {
        press(cx, selector);
        let id = loop {
            if let (id, Call::MachineLoad) = next_call(&app.sends[i]) {
                break id;
            }
        };
        let store = if i == 0 { &app.local } else { &app.remote };
        store.update(cx, |s, cx| s.reply(id, Ok(Reply::MachineLoad(load)), cx));
        cx.run_until_parked();
        app.fleet.read_with(cx, |f, _| {
            assert_eq!(f.machines[i].load.map(|(_, l)| l), Some(load))
        });
    }
    press(cx, "edit machine 0");
    press(cx, "preference Less");
    press(cx, "save machine");
    app.fleet.read_with(cx, |f, _| {
        assert_eq!(f.machines[1].store.as_ref(), Some(&app.remote));
        assert_eq!(f.config.hosts[0].preference, Preference::Less);
    });
    app.local.update(cx, |s, cx| {
        s.push(ServerMsg::Off([Feature::Machines].into()), cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("section Machines").is_none());
    assert!(cx.debug_bounds("add machine").is_none());
}

#[gpui::test]
fn changing_weights_in_the_list_keeps_other_repositories_on_their_defaults(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx, 1);
    let read = || Machines::read(app._home.path()).unwrap();
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    assert!(!read().auto_checks);
    press(cx, "auto checks false");
    assert!(read().auto_checks);
    assert!(cx.debug_bounds("machine 0 In Auto · 1×").is_some());
    assert!(cx.debug_bounds("machine 1 In Auto · 2×").is_some());
    press(cx, "machine 1 preference Less");
    assert!(cx.debug_bounds("machine 1 In Auto · 0.5×").is_some());
    press(cx, "preference Prefer");
    assert_eq!(read().hosts[0].preference, Preference::Less);
    press(cx, "repository preferences");
    cx.simulate_input("café");
    key(cx, "enter");
    press(cx, "machine 1 preference Normal");
    assert!(cx.debug_bounds("auto checks true").is_none());
    press(cx, "preference Manual");
    assert!(cx.debug_bounds("machine 0 Out of Auto").is_some());
    assert!(cx.debug_bounds("machine 1 In Auto · 1×").is_some());
    let config = read();
    assert_eq!(config.preference(1, Some("/work/café")), Preference::Normal);
    assert_eq!(config.preference(0, Some("/work/café")), Preference::Manual);
    assert_eq!(
        config.preference(0, Some("/work/zebra")),
        Preference::Prefer
    );
    assert_eq!(config.hosts[0].preference, Preference::Less);
    press(cx, "global preferences");
    press(cx, "auto checks true");
    assert!(!read().auto_checks);
    press(cx, "machine 1 preference Prefer");
    press(cx, "repository preferences");
    cx.simulate_input("zebra");
    key(cx, "enter");
    assert!(cx.debug_bounds("unmapped machine 0").is_some());
    assert!(cx.debug_bounds("machine 1 preference Prefer").is_none());
    press(cx, "preference Less");
    press(cx, "repository preferences");
    cx.simulate_input("café");
    key(cx, "enter");
    assert_eq!(read().preference(1, Some("/work/café")), Preference::Normal);
    press(cx, "machine 1 preference Global (Prefer)");
    press(cx, "preference Global (Prefer)");
    assert!(cx.debug_bounds("machine 0 In Auto · 2×").is_some());
    assert!(cx.debug_bounds("machine 1 In Auto · 2×").is_some());
    let config = read();
    assert!(config.hosts[0].overrides.is_empty());
    assert!(!config.local_overrides.contains_key("/work/café"));
    assert_eq!(config.preference(0, Some("/work/zebra")), Preference::Less);
    app.fleet.read_with(cx, |f, _| {
        assert_eq!(f.config, config);
        assert_eq!(f.machines[1].store.as_ref(), Some(&app.remote));
    });
}

#[gpui::test]
fn docker_selection_and_test_are_independent_of_load_and_repository_weight(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx, 1);
    let read = || Machines::read(app._home.path()).unwrap();
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    press(cx, "docker 0 Off");
    assert!(!read().hosts[0].docker);
    press(cx, "test docker 0");
    let request = loop {
        if let (id, Call::TestDocker { machine }) = next_call(&app.sends[0]) {
            assert_eq!(machine, "lab");
            break id;
        }
    };
    app.local
        .update(cx, |s, cx| s.reply(request, Ok(Reply::Done), cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("docker 0 Ready").is_some());
    assert!(!read().hosts[0].docker);
    press(cx, "test docker 0");
    cx.executor().advance_clock(Duration::from_secs(16));
    cx.run_until_parked();
    assert!(cx.debug_bounds("docker 0 Unavailable").is_some());
    assert!(cx.debug_bounds("machine error").is_some());
    assert!(cx.debug_bounds("docker 0 Ready").is_none());
    press(cx, "repository preferences");
    cx.simulate_input("café");
    key(cx, "enter");
    press(cx, "docker 0 On");
    let config = read();
    assert!(!config.hosts[0].docker);
    assert!(config.hosts[0].docker_for("/work/café"));
    assert!(config.hosts[0].overrides.is_empty());
    press(cx, "edit machine 0");
    press(cx, "save machine");
    assert_eq!(config, read());
    press(cx, "docker 0 Global (Off)");
    assert!(read().hosts[0].docker_overrides.is_empty());
    press(cx, "repository preferences");
    cx.simulate_input("zebra");
    key(cx, "enter");
    assert!(cx.debug_bounds("docker 0 On").is_none());
}

#[gpui::test]
fn auto_uses_the_same_repository_when_started_from_the_other_machine(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    press(cx, "repository preferences");
    cx.simulate_input("café");
    key(cx, "enter");
    press(cx, "machine 1 preference Manual");
    key(cx, "escape");
    app.new_thread(1, cx);
    app.choose(None, cx);
    assert!(app.sends[1].is_empty());
    let id = loop {
        if let (id, Call::MachineLoad) = next_call(&app.sends[0]) {
            break id;
        }
    };
    let load = Load {
        cpus: 8,
        busy: 20.,
        available: 100,
        total: 200,
    };
    app.local
        .update(cx, |s, cx| s.reply(id, Ok(Reply::MachineLoad(load)), cx));
    let (id, call) = next_call(&app.sends[0]);
    assert!(matches!(call, Call::Draft { .. }));
    app.local.update(cx, |s, cx| {
        s.reply(id, Ok(Reply::Draft(Draft::default())), cx)
    });
    cx.run_until_parked();
    app.fleet.read_with(cx, |f, _| assert_eq!(f.active, 0));
}

#[gpui::test]
fn unmapping_the_repository_removes_its_preference(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    press(cx, "repository preferences");
    cx.simulate_input("café");
    key(cx, "enter");
    press(cx, "machine 1 preference Less");
    press(cx, "docker 0 Off");
    press(cx, "edit machine 0");
    press(cx, "preference Normal");
    press(cx, "save machine");
    let read = || Machines::read(app._home.path()).unwrap();
    assert_eq!(read().preference(1, Some("/work/café")), Preference::Less);
    assert!(!read().hosts[0].docker_for("/work/café"));
    press(cx, "edit machine 0");
    press(cx, "unmap project 0");
    press(cx, "save machine");
    assert!(read().hosts[0].overrides.is_empty());
    assert!(read().hosts[0].docker_overrides.is_empty());
    assert!(read().hosts[0].docker_for("/work/café"));
    assert!(cx.debug_bounds("unmapped machine 0").is_some());
    press(cx, "edit machine 0");
    press(cx, "add mapping");
    fill(cx, "machine input Remote path", "/mapped");
    press(cx, "save machine");
    assert_eq!(read().mapped(0, "/work/café", 1), Some("/mapped"));
}

#[gpui::test]
fn settings_does_not_overwrite_a_changed_machine_file(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    let path = app._home.path().join("machines.json");
    for data in [r#"{"hosts":[]}"#, "bad json"] {
        std::fs::write(&path, data).unwrap();
        press(cx, "preference Less");
        assert!(cx.debug_bounds("machine error").is_some());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), data);
        app.fleet
            .read_with(cx, |f, _| assert_eq!(f.config.local, Preference::Normal));
    }
}

#[gpui::test]
fn filters_all_machines_and_mappings_and_keeps_long_paths_editable(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.fleet.update(cx, |f, _| {
        let mut host = f.config.hosts[0].clone();
        host.name = "desk".into();
        host.ssh = "desktop".into();
        host.enabled = false;
        host.projects = (0..400)
            .map(|i| {
                (
                    format!("/home/team/{}/project-{i}", "folder".repeat(40)),
                    format!("/srv/project-{i}"),
                )
            })
            .collect();
        f.machines.push(Machine::remote(&host));
        f.config.hosts.push(host);
        for i in 1..=300 {
            let mut host = f.config.hosts[0].clone();
            host.name = format!("lab-{i}");
            host.ssh = format!("box-{i}");
            host.enabled = false;
            f.machines.push(Machine::remote(&host));
            f.config.hosts.push(host);
        }
        std::fs::write(
            app._home.path().join("machines.json"),
            f.config.encode().unwrap(),
        )
        .unwrap();
    });
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    fill(cx, "machine input ", "box-300");
    assert!(cx.debug_bounds("edit machine 301").is_some());
    fill(cx, "machine input ", "desk");
    press(cx, "repository preferences");
    cx.simulate_input("project-399");
    key(cx, "enter");
    press(cx, "machine 2 preference Less");
    let config = Machines::read(app._home.path()).unwrap();
    assert_eq!(config.hosts[1].overrides.len(), 1);
    assert!(
        config.hosts[1]
            .overrides
            .keys()
            .next()
            .unwrap()
            .ends_with("/project-399")
    );
    press(cx, "edit machine 1");
    fill(cx, "machine input ", "project-399");
    press(cx, "unmap project 0");
    press(cx, "save machine");
    let config = Machines::read(app._home.path()).unwrap();
    assert_eq!(config.hosts[1].projects.len(), 399);
    assert!(config.hosts[1].overrides.is_empty());
    assert!(
        !config.hosts[1]
            .projects
            .values()
            .any(|p| p == "/srv/project-399")
    );
    assert!(cx.debug_bounds("edit machine 0").is_some());
}

#[gpui::test]
fn settings_cannot_disconnect_a_machine_while_its_draft_is_pending(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, 1);
    app.new_thread(1, cx);
    key(cx, "r");
    app.fleet
        .update_in(cx, |f, w, cx| f.activate(0, None, w, cx));
    cx.run_until_parked();
    key(cx, "ctrl-,");
    press(cx, "section Machines");
    press(cx, "edit machine 0");
    press(cx, "machine enabled true");
    press(cx, "save machine");
    assert!(cx.debug_bounds("machine error").is_some());
    assert!(Machines::read(app._home.path()).unwrap().hosts[0].enabled);
    app.fleet
        .read_with(cx, |f, cx| assert_eq!(f.unsaved_elsewhere(cx), Some("lab")));
}
