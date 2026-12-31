use super::*;
use crate::shell::tests::{key, project, snapshot};
use crate::store::{any_call, next_call};
use bc_proto::{AccountId, Draft, ServerMsg};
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
            s.fake_remote("box");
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
                r#"{"hosts":[{"name":"lab","ssh":"box","projects":{"/work/café":"/there"}}]}"#,
            )
            .unwrap();
            f.machines.push(Machine {
                name: "lab".into(),
                preference: Preference::Prefer,
                store: Some(remote.clone()),
                shell: None,
                error: None,
                load: None,
            });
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
                    Call::Start { .. } | Call::Interact { .. }
                ));
            }
        }
    }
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
    for view in ["Terminal", "Split"] {
        let button = cx.debug_bounds(view).unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        app.no_start();
    }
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
        matches!(next_call(&app.sends[0]).1, Call::Start { prompt, .. } if prompt.text == "hi")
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
        assert_eq!(f.note, "New thread on local");
        assert!(!f.busy);
    });
    key(cx, "a enter");
    assert!(matches!(
        next_call(&app.sends[0]).1,
        Call::Start {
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
        Call::Start { worktree: true, .. }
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
