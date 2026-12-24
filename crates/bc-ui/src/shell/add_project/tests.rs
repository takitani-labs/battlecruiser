use super::*;
use crate::shell::dialog::Dialog;
use crate::shell::tests::{Fixture, click, focused, key, project, setup, snapshot};
use bc_proto::{CallError, ErrorCode, Folder, ServerMsg};
use gpui::{TestAppContext, VisualTestContext};

/// A star behind the name makes it a repository.
fn folder(path: &str, names: &[&str]) -> Reply {
    Reply::Folder(Folder {
        path: path.trim_end_matches('*').into(),
        repo: path.ends_with('*'),
        folders: names
            .iter()
            .map(|name| Entry {
                name: name.trim_end_matches('*').into(),
                link: name.starts_with("link"),
                garbled: name.starts_with("bad"),
                repo: name.ends_with('*'),
            })
            .collect(),
    })
}

fn list(path: &str) -> Call {
    Call::ListFolder { path: path.into() }
}

fn adds(path: &str) -> Call {
    Call::AddProject { path: path.into() }
}

fn open(app: &Fixture, cx: &mut VisualTestContext) -> (Entity<AddProject>, u64) {
    key(cx, "ctrl-o");
    focused(cx, context::ADD_PROJECT);
    focused(cx, "Input");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::ListFolder {
            path: "/work".into()
        }
    );
    let add = app
        .shell
        .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
            Dialog::Add(add, _) => add.clone(),
            _ => panic!(),
        });
    (add, id)
}

#[gpui::test]
fn ten_thousand_folders_are_reachable_by_page_and_name(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (add, id) = open(&app, cx);
    let entries = (0..10_000)
        .rev()
        .map(|i| Entry {
            name: format!("folder{i}"),
            link: false,
            garbled: false,
            repo: true,
        })
        .collect();
    app.reply(
        id,
        Reply::Folder(Folder {
            path: "/work".into(),
            repo: false,
            folders: entries,
        }),
        cx,
    );
    key(cx, "enter");
    assert!(app.sent.is_empty());
    add.read_with(cx, |s, cx| {
        assert_eq!(s.field.read(cx).cursor(), 6);
        assert_eq!(s.count(), "10,000 of 10,000 folders");
        assert_eq!(s.cursor, None);
        assert_eq!(s.entry(9999).unwrap().name, "folder9999");
    });
    key(cx, "down pagedown up");
    assert_eq!(add.read_with(cx, |s, _| s.cursor), Some(11));
    key(cx, "pageup 9 9 9 9");
    add.read_with(cx, |s, _| {
        assert_eq!(s.count(), "1 of 10,000 folders");
        assert_eq!(s.selected().unwrap().name, "folder9999");
    });
    key(cx, "enter enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::AddProject {
            path: "/work/folder9999".into()
        }
    );
    assert!(app.sent.is_empty());
    app.push(ServerMsg::Project(project(4, "folder9999")), cx);
    app.reply(id, Reply::Project(ProjectId(4)), cx);
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(4))));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn stale_lists_are_visible_but_cannot_be_picked_and_late_replies_are_dropped(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx, snapshot(0));
    let (add, id) = open(&app, cx);
    app.reply(id, folder("/work", &["alpha", "beta"]), cx);
    key(cx, "down tab");
    let (stale, call) = app.call();
    assert_eq!(
        call,
        Call::ListFolder {
            path: "/work/alpha".into()
        }
    );
    key(cx, "enter down enter tab");
    assert!(app.sent.is_empty());
    cx.executor().advance_clock(Duration::from_millis(299));
    cx.run_until_parked();
    assert_eq!(add.read_with(cx, |s, _| s.count()), "2 of 2 folders");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(add.read_with(cx, |s, _| s.count()), "Reading /work/alpha");
    key(cx, "shift-tab b tab");
    let (wanted, call) = app.call();
    assert_eq!(
        call,
        Call::ListFolder {
            path: "/work/beta".into()
        }
    );
    app.reply(wanted, folder("/work/beta", &[]), cx);
    app.reply(stale, folder("/work/alpha", &["late"]), cx);
    assert_eq!(add.read_with(cx, |s, _| s.count()), "0 of 0 folders");
    key(cx, "enter");
    assert!(app.sent.is_empty());
    key(cx, "ctrl-enter");
    assert_eq!(app.call().1, adds("/work/beta"));
}

#[gpui::test]
fn releasing_a_double_click_on_a_new_listing_does_not_add_a_folder(cx: &mut TestAppContext) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, point};
    let (app, cx) = setup(cx, snapshot(0));
    let (_add, id) = open(&app, cx);
    app.reply(id, folder("/work", &["one"]), cx);
    key(cx, "down tab");
    let (id, _) = app.call();
    let position = point(px(460.), px(182.));
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    app.reply(id, folder("/work/one", &["one"]), cx);
    cx.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    assert!(app.sent.is_empty());
}

/// The way to a project of somebody who opens the dialog for the first time.
#[gpui::test]
fn folders_lead_to_a_repository_by_enter_and_by_clicks(cx: &mut TestAppContext) {
    for click_it in [false, true] {
        let cx = &mut cx.new_app();
        let (app, cx) = setup(cx, snapshot(0));
        let (_add, id) = open(&app, cx);
        app.reply(id, folder("/work", &["repos"]), cx);
        let next = |cx: &mut VisualTestContext| {
            if click_it {
                click(cx, 460., 182.);
            } else {
                key(cx, "down enter");
            }
        };
        for (path, inside) in [("/work/repos", "exato"), ("/work/repos/exato", "mantis*")] {
            next(cx);
            let (id, call) = app.call();
            assert_eq!(call, list(path));
            app.reply(id, folder(path, &[inside]), cx);
            // Nothing is chosen in there, so another press adds nothing.
            key(cx, "enter enter");
            assert!(app.sent.is_empty());
            focused(cx, "Input");
        }
        next(cx);
        assert_eq!(app.call().1, adds("/work/repos/exato/mantis"));
    }
}

#[gpui::test]
fn a_double_click_goes_into_one_folder(cx: &mut TestAppContext) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, point};
    let (app, cx) = setup(cx, snapshot(0));
    let (_add, id) = open(&app, cx);
    app.reply(id, folder("/work", &["one"]), cx);
    let press = |click_count, cx: &mut VisualTestContext| {
        let (position, button) = (point(px(460.), px(182.)), MouseButton::Left);
        cx.simulate_event(MouseDownEvent {
            position,
            button,
            click_count,
            ..Default::default()
        });
        cx.simulate_event(MouseUpEvent {
            position,
            button,
            click_count,
            ..Default::default()
        });
        cx.run_until_parked();
    };
    press(1, cx);
    let (id, call) = app.call();
    assert_eq!(call, list("/work/one"));
    app.reply(id, folder("/work/one", &["two*"]), cx);
    press(2, cx);
    assert!(app.sent.is_empty());
    press(1, cx);
    assert_eq!(app.call().1, adds("/work/one/two"));
}

#[gpui::test]
fn any_folder_can_be_added_or_opened_by_its_button(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(6));
    let button = |name, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    let (_, id) = open(&app, cx);
    app.reply(id, folder("/work", &["empty", "other"]), cx);
    // The folder that is shown, the chosen one, and one that is a project already.
    button("add", cx);
    let (id, call) = app.call();
    assert_eq!(call, adds("/work"));
    app.store.update(cx, |s, cx| {
        let error = CallError {
            code: ErrorCode::Denied,
            message: "".into(),
        };
        s.reply(id, Err(error), cx)
    });
    cx.run_until_parked();
    key(cx, "o t h ctrl-enter");
    let (id, call) = app.call();
    assert_eq!(call, adds("/work/other"));
    app.push(ServerMsg::Project(project(9, "other")), cx);
    app.reply(id, Reply::Project(ProjectId(9)), cx);
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(9))));

    let (_, id) = open(&app, cx);
    app.reply(id, folder("/work", &["empty", "other"]), cx);
    key(cx, "e m p enter");
    let (id, call) = app.call();
    assert_eq!(call, list("/work/empty"));
    app.reply(id, folder("/work/empty", &[]), cx);
    button("up", cx);
    key(cx, "e m p ctrl-enter");
    let (id, call) = app.call();
    assert_eq!(call, adds("/work/empty"));
    app.reply(id, Reply::Project(ProjectId(3)), cx);
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(3))));
    // A name that matches nothing leaves nothing to add.
    let (_, id) = open(&app, cx);
    app.reply(id, folder("/work", &["empty", "other"]), cx);
    key(cx, "z z ctrl-enter");
    button("add", cx);
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn shift_tab_goes_up_from_the_resolved_folder(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(0));
    let (_add, id) = open(&app, cx);
    app.reply(id, folder("/work", &["one"]), cx);
    key(cx, "down tab");
    app.reply(app.call().0, folder("/work/one", &[]), cx);
    key(cx, "ctrl-a . . /");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::ListFolder {
            path: "/work/one/..".into()
        }
    );
    app.reply(id, folder("/work", &["one"]), cx);
    key(cx, "shift-tab");
    assert_eq!(app.call().1, Call::ListFolder { path: "/".into() });
}

#[gpui::test]
fn reconnect_repeats_an_interrupted_read_but_never_an_add(cx: &mut TestAppContext) {
    use crate::link::{Down, Event};
    use crate::store::next_call;
    let (app, cx) = setup(cx, snapshot(0));
    open(&app, cx);
    let reconnect = |cx: &mut VisualTestContext, batched| {
        let (send, sent) = smol::channel::unbounded();
        let down = Event::Down(Down::Lost("closed".into()));
        let up = Event::Up { send };
        if batched {
            app.store.update(cx, |s, cx| s.receive(vec![down, up], cx));
        } else {
            app.store.update(cx, |s, cx| s.receive(vec![down], cx));
            cx.run_until_parked();
            app.store.update(cx, |s, cx| s.receive(vec![up], cx));
        }
        cx.run_until_parked();
        assert_eq!(next_call(&sent).1, Call::Watch);
        sent
    };
    let sent = reconnect(cx, false);
    let read = Call::ListFolder {
        path: "/work".into(),
    };
    assert_eq!(next_call(&sent).1, read);
    let sent = reconnect(cx, true);
    let (id, call) = next_call(&sent);
    assert_eq!(call, read);
    app.reply(id, folder("/work", &["one*"]), cx);
    key(cx, "down enter");
    assert_eq!(
        next_call(&sent).1,
        Call::AddProject {
            path: "/work/one".into()
        }
    );
    assert!(reconnect(cx, false).is_empty());
}

#[gpui::test]
fn existing_projects_open_the_latest_thread_or_a_new_one(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(6));
    for (input, target) in [
        ("c a f", Showing::Thread(ThreadId(2))),
        ("e m p", Showing::New(ProjectId(3))),
    ] {
        let (add, id) = open(&app, cx);
        app.reply(id, folder("/work", &["café*", "empty*"]), cx);
        key(cx, input);
        assert!(matches!(
            add.read_with(cx, |s, cx| s.action(cx)),
            Enter::Open(..)
        ));
        key(cx, "enter");
        assert_eq!(app.showing(cx), Some(target));
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn clicks_select_hidden_and_garbled_names_and_no_match_does_nothing(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(0));
    let (add, id) = open(&app, cx);
    app.reply(id, folder("/work", &[".private", "bad", "link"]), cx);
    click(cx, 460., 182.);
    key(cx, "enter tab");
    assert_eq!(add.read_with(cx, |s, cx| s.action(cx)), Enter::Garbled);
    key(cx, "z enter");
    assert!(add.read_with(cx, |s, _| s.shown.is_empty()));
    assert!(app.sent.is_empty());
    key(cx, "backspace . p");
    assert_eq!(add.read_with(cx, |s, _| s.count()), "1 of 3 folders");
    key(cx, "backspace backspace down down tab");
    assert_eq!(
        app.call().1,
        Call::ListFolder {
            path: "/work/link".into()
        }
    );
    key(cx, "escape");
    assert!(app.shell.read_with(cx, |s, _| s.layer.is_none()));
}

#[gpui::test]
fn denied_reads_and_failed_adds_leave_the_dialog_usable(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(0));
    let (add, id) = open(&app, cx);
    app.reply(id, folder("/work", &["blocked", "ok*"]), cx);
    key(cx, "down tab");
    let denied = |id, cx: &mut VisualTestContext| {
        app.store.update(cx, |s, cx| {
            s.reply(
                id,
                Err(CallError {
                    code: ErrorCode::Denied,
                    message: "".into(),
                }),
                cx,
            )
        });
        cx.run_until_parked();
    };
    denied(app.call().0, cx);
    key(cx, "enter");
    assert!(app.sent.is_empty());
    assert!(add.read_with(
        cx,
        |s, _| matches!(&s.read,Read::Failed(why) if why.contains("permission denied"))
    ));
    key(cx, "shift-tab ctrl-a o k enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::AddProject {
            path: "/work/ok".into()
        }
    );
    denied(id, cx);
    assert_eq!(
        add.read_with(cx, |s, _| s.error.clone()).unwrap(),
        "Can't read /work/ok: permission denied."
    );
    focused(cx, context::ADD_PROJECT);
    key(cx, "escape");
    focused(cx, context::SHELL);
}

#[gpui::test]
fn relative_paths_keep_their_anchor_as_the_filter_changes(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (add, id) = open(&app, cx);
    app.reply(id, folder("/work", &["one"]), cx);
    key(cx, "down tab");
    app.reply(app.call().0, folder("/work/one", &["two"]), cx);
    key(cx, "ctrl-a t w o /");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::ListFolder {
            path: "/work/one/two".into()
        }
    );
    app.reply(id, folder("/work/one/two", &["three*"]), cx);
    key(cx, "t h r");
    assert_eq!(
        add.read_with(cx, |s, cx| s.action(cx)),
        Enter::Add("/work/one/two/three".into())
    );
    key(cx, "ctrl-a t h enter");
    assert_eq!(
        app.call().1,
        Call::AddProject {
            path: "/work/one/two/three".into()
        }
    );
}

#[gpui::test]
fn scrolling_and_clicking_the_last_folder(cx: &mut TestAppContext) {
    use gpui::{Modifiers, ScrollDelta, ScrollWheelEvent, TouchPhase, point};
    let (app, cx) = setup(cx, snapshot(0));
    let (add, id) = open(&app, cx);
    let folders = (0..10_000)
        .map(|n| Entry {
            name: format!("folder{n}"),
            link: false,
            garbled: false,
            repo: true,
        })
        .collect();
    app.reply(
        id,
        Reply::Folder(Folder {
            path: "/work".into(),
            repo: false,
            folders,
        }),
        cx,
    );
    cx.simulate_event(ScrollWheelEvent {
        position: point(px(450.), px(220.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-300_000.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    click(cx, 450., 490.);
    assert_eq!(add.read_with(cx, |s, _| s.cursor), Some(9999));
    assert_eq!(
        app.call().1,
        Call::AddProject {
            path: "/work/folder9999".into()
        }
    );
}
