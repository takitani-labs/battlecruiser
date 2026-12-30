use super::*;
use crate::link::Event;
use crate::shell::dialog::Dialog;
use crate::shell::tests::{click, focused, key, mount, setup, snapshot};
use bc_proto::{Call, Reply, ServerMsg, Shell as Snapshot};
use gpui::TestAppContext;

#[gpui::test]
fn empty_states_count_only_accounts_still_present(cx: &mut TestAppContext) {
    let mut data = snapshot(0);
    data.projects.clear();
    let (app, cx) = setup(cx, data.clone());
    app.store
        .read_with(cx, |s, _| assert_eq!(screen(s, 1), Start::NoProjects));
    data.accounts[0].present = false;
    app.push(ServerMsg::Account(data.accounts.remove(0)), cx);
    app.store.read_with(cx, |s, _| {
        assert_eq!(
            screen(s, s.accounts().filter(|a| a.present).count()),
            Start::NoAccounts
        )
    });
    // The first snapshot opened the dialog. After that it opens when somebody asks for it.
    for open in [
        |cx: &mut _| click(cx, 55., 164.),
        |cx: &mut _| key(cx, "ctrl-n"),
    ] {
        focused(cx, context::ADD_PROJECT);
        key(cx, "escape");
        app.push(ServerMsg::ProjectGone(ProjectId(1)), cx);
        focused(cx, context::SHELL);
        open(cx);
    }
    focused(cx, context::ADD_PROJECT);
}

#[gpui::test]
fn empty_list_and_start_button_offer_all_projects(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(0));
    assert_eq!(app.showing(cx), None);
    app.store
        .read_with(cx, |s, _| assert_eq!(screen(s, 1), Start::NoThread));
    key(cx, "ctrl-n");
    focused(cx, context::PICKER);
    key(cx, "escape");
    click(cx, 55., 164.);
    focused(cx, context::PICKER);
    key(cx, "escape");
    click(cx, 752., 440.);
    focused(cx, context::PICKER);
    key(cx, "escape");
    app.push(ServerMsg::ProjectGone(ProjectId(2)), cx);
    app.push(ServerMsg::ProjectGone(ProjectId(3)), cx);
    key(cx, "ctrl-n");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1))));
    app.push(ServerMsg::ProjectGone(ProjectId(1)), cx);
    assert_eq!(app.showing(cx), None);
    focused(cx, context::SHELL);
}

#[gpui::test]
fn delayed_start_error_then_snapshot(cx: &mut TestAppContext) {
    let store = cx.new(|_| Store::fake_connecting().0);
    let (shell, cx) = mount(cx, store.clone());
    cx.executor().advance_clock(Duration::from_millis(299));
    cx.run_until_parked();
    assert!(!shell.read_with(cx, |s, _| s.starting));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.starting));
    let lost = |why: &str| {
        Event::Down(Down::Unreachable {
            why: why.into(),
            log: Some("daemon.log".into()),
        })
    };
    store.update(cx, |s, cx| s.receive(vec![lost("not found")], cx));
    cx.run_until_parked();
    store.read_with(cx, |s, _| {
        let shown = Start::Unreachable("not found", Some("daemon.log"));
        assert_eq!(screen(s, 0), shown);
        assert_eq!(warning(s), None);
    });
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (id, call) = crate::store::next_call(&sent);
    assert_eq!(call, Call::Watch);
    store.update(cx, |s, cx| s.reply(id, Ok(Reply::Shell(snapshot(5))), cx));
    cx.run_until_parked();
    focused(cx, context::COMPOSER);
    store.update(cx, |s, cx| s.receive(vec![lost("gone")], cx));
    cx.run_until_parked();
    store.read_with(cx, |s, _| {
        assert_eq!(warning(s), Some((UNREACHABLE, "gone", Some("daemon.log"))))
    });
    assert_eq!(
        shell.read_with(cx, |s, cx| s.pane.read(cx).showing()),
        Some(Showing::Thread(ThreadId(1)))
    );
}

#[gpui::test]
fn incompatible_versions_block_the_window_until_reconnected(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, Snapshot::default());
    key(cx, "ctrl-o");
    for (down, n) in [
        (
            Down::OtherVersion {
                running: 2,
                backup: None,
            },
            Some(2),
        ),
        (
            Down::OtherVersion {
                running: 0,
                backup: None,
            },
            Some(0),
        ),
        (Down::OldWindow, None),
    ] {
        app.store
            .update(cx, |s, cx| s.receive(vec![Event::Down(down)], cx));
        cx.run_until_parked();
        key(cx, "escape ctrl-k ctrl-o ctrl-n f6 ctrl-/ tab escape");
        app.shell.read_with(cx, |s, _| {
            assert!(
                matches!(&s.layer.as_ref().unwrap().content, Dialog::Version { running, .. } if *running == n)
            )
        });
    }
    let (send, _sent) = smol::channel::unbounded();
    app.store
        .update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    cx.run_until_parked();
    assert!(app.shell.read_with(cx, |s, _| s.layer.is_none()));
}

#[gpui::test]
fn quit_keeps_text_that_is_not_saved_once(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    key(cx, "x");
    let down = Event::Down(Down::OtherVersion {
        running: 2,
        backup: None,
    });
    app.store.update(cx, |s, cx| s.receive(vec![down], cx));
    cx.run_until_parked();
    for windows in [1, 0] {
        let at = cx.debug_bounds("quit").unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        assert_eq!(cx.windows().len(), windows);
    }
}

#[gpui::test]
fn restart_is_only_offered_for_an_older_daemon(cx: &mut TestAppContext) {
    let (store, restarts) = Store::fake_connecting();
    let store = cx.new(|_| store);
    let (_, cx) = mount(cx, store.clone());
    for down in [
        Down::OtherVersion {
            running: 1,
            backup: None,
        },
        Down::OtherVersion {
            running: 1,
            backup: None,
        },
        Down::OldWindow,
    ] {
        store.update(cx, |s, cx| s.receive(vec![Event::Down(down.clone())], cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("quit").is_some());
        if down == Down::OldWindow {
            assert!(cx.debug_bounds("restart").is_none());
        } else {
            let at = cx.debug_bounds("restart").unwrap().center();
            cx.simulate_click(at, gpui::Modifiers::none());
            assert!(restarts.try_recv().is_ok());
            cx.simulate_click(at, gpui::Modifiers::none());
            assert!(restarts.is_empty());
        }
    }
}

#[gpui::test]
fn an_upgrade_waits_for_a_yes_and_enter_quits(cx: &mut TestAppContext) {
    let (store, restarts) = Store::fake_connecting();
    let store = cx.new(|_| store);
    let (_, cx) = mount(cx, store.clone());
    let down = Down::OtherVersion {
        running: 0,
        backup: Some("/data/state.v2.bak".into()),
    };
    store.update(cx, |s, cx| s.receive(vec![Event::Down(down)], cx));
    cx.run_until_parked();
    let at = cx.debug_bounds("restart").unwrap().center();
    cx.simulate_click(at, gpui::Modifiers::none());
    assert!(restarts.try_recv().is_ok());
    let enter = gpui::Keystroke::parse("enter").unwrap();
    cx.update(|window, cx| window.dispatch_keystroke(enter, cx));
    assert!(restarts.is_empty());
    assert!(cx.windows().is_empty());
}

#[test]
fn the_question_says_what_happens() {
    use crate::shell::dialog::version;
    let ask =
        |running, backup: Option<&str>| version(Some(running), backup.map(std::path::Path::new)).1;
    let upgrade = "This build upgrades the data in /data. The version that wrote it cannot open it afterwards; \
        a copy stays in state.v2.bak.";
    let backup = Some("/data/state.v2.bak");
    assert_eq!(ask(0, backup), upgrade);
    let stops = " Something runs in 1 thread. The upgrade stops it.";
    assert_eq!(ask(1, backup), format!("{upgrade}{stops}"));
    let stops =
        "Something runs in 2 threads. Restarting the daemon stops it. Conversations are kept.";
    assert_eq!(ask(2, None), stops);
}

#[gpui::test]
fn a_narrow_window_shows_the_remote_connection_without_the_sidebar(cx: &mut TestAppContext) {
    let (mut store, _) = Store::fake_connecting();
    store.fake_remote("desk");
    let store = cx.new(|_| store);
    let (_, cx) = mount(cx, store);
    cx.simulate_resize(gpui::size(px(800.), px(600.)));
    cx.executor().advance_clock(Duration::from_millis(301));
    cx.run_until_parked();
    assert!(cx.debug_bounds("Connecting to desk").is_some());
}

#[gpui::test]
fn a_remote_window_names_the_connection_and_cannot_reload(cx: &mut TestAppContext) {
    let store = cx.new(|_| {
        let (mut store, _) = Store::fake_connecting();
        store.fake_remote("desk");
        store
    });
    let (shell, cx) = mount(cx, store.clone());
    cx.executor().advance_clock(Duration::from_millis(301));
    cx.run_until_parked();
    assert!(cx.debug_bounds("Connecting to desk").is_some());

    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |s, cx| {
        s.receive(vec![Event::Up { send }], cx);
        let (id, call) = crate::store::next_call(&sent);
        assert_eq!(call, Call::Watch);
        s.reply(id, Ok(Reply::Shell(snapshot(0))), cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Connected to desk").is_some());
    key(cx, "ctrl-shift-r");
    assert!(shell.read_with(cx, |s, _| matches!(s.reload.at, Step::Rest)));
    store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("closed".into()))], cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("Disconnected from desk").is_some());
}

#[gpui::test]
fn a_remote_protocol_mismatch_only_offers_quit(cx: &mut TestAppContext) {
    use bc_proto::PROTO;
    let (mut store, restarts) = Store::fake_connecting();
    store.fake_remote("desk");
    let store = cx.new(|_| store);
    let (_, cx) = mount(cx, store.clone());
    for (daemon, instruction) in [
        (PROTO - 1, "Update battlecruiserd on the remote computer."),
        (PROTO + 1, "Update battlecruiser on this computer."),
    ] {
        let down = Event::Down(Down::RemoteVersion { daemon });
        store.update(cx, |s, cx| s.receive(vec![down], cx));
        cx.run_until_parked();
        let message = format!(
            "This window uses protocol {PROTO}. The remote daemon uses protocol {daemon}. {instruction}"
        );
        assert!(cx.debug_bounds(message.clone().leak()).is_some());
        assert!(cx.debug_bounds("quit").is_some());
        assert!(cx.debug_bounds("restart").is_none());
        assert!(cx.debug_bounds("reload").is_none());
        assert_eq!(
            store.read_with(cx, |s, _| crate::shell::reload::is_there(s)),
            Some(Err(message))
        );
        assert!(restarts.is_empty());
    }
}
