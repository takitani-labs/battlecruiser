use super::*;
use crate::shell::dialog::Dialog;
use crate::shell::tests::{Fixture, click, focused, key, project, setup, snapshot, thread};
use bc_proto::{Account, AccountId, CallError, ErrorCode, ServerMsg};
use gpui::{TestAppContext, VisualTestContext};

fn listed(sessions: Vec<Session>) -> Reply {
    Reply::Sessions(bc_proto::Sessions {
        sessions,
        ..Default::default()
    })
}

fn session(i: usize) -> Session {
    Session {
        engine: "kimi".into(),
        agent: "Kimi".into(),
        copies: true,
        id: format!("s{i}"),
        title: format!("Session number {i}"),
        folder: format!("/work/place{}", i % 7),
        moved_from: None,
        last: 1_000_000 - i as i64,
        person: true,
        running: false,
        blocked: None,
    }
}

fn open(app: &Fixture, cx: &mut VisualTestContext) -> (Entity<Sessions>, u64) {
    key(cx, "ctrl-shift-o");
    focused(cx, context::SESSIONS);
    focused(cx, "Input");
    let (id, call) = app.call();
    assert_eq!(call, Call::Sessions);
    let sessions = app
        .shell
        .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
            Dialog::Sessions(sessions, _) => sessions.clone(),
            _ => panic!(),
        });
    (sessions, id)
}

fn refuse(app: &Fixture, id: u64, message: &str, cx: &mut VisualTestContext) {
    let error = CallError {
        code: ErrorCode::Internal,
        message: message.into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
}

fn continues(app: &Fixture, session: &str) -> u64 {
    let (id, call) = app.call();
    let session = session.into();
    assert_eq!(
        call,
        Call::Continue {
            engine: "kimi".into(),
            session,
            folder: None,
            title: None,
        }
    );
    id
}

#[test]
fn those_without_a_person_come_last_and_a_filter_mixes_them() {
    let title = |title: &str, person| Session {
        title: title.into(),
        person,
        ..session(1)
    };
    let mut all = vec![
        title("The retry of the night run", false),
        title("Rétry the import", true),
        title("Import what the retry left", true),
        title("Something else", true),
        title("", true),
    ];
    for (i, session) in all.iter_mut().enumerate() {
        session.last = i as i64;
    }
    // Also when it is the newest.
    all[0].last = 9;
    all[3].folder = "/work/retry/import".into();
    let found = Found::new(all);
    let order: Vec<_> = found.all.iter().map(|s| s.last).collect();
    assert_eq!(order, [4, 3, 2, 1, 9]);
    let all = [0, 1, 2, 3].map(Line::Session);
    let all = [&all[..], &[Line::Alone(1), Line::Session(4)]].concat();
    assert_eq!(found.lines("  "), all);
    let last = |filter: &str| -> Vec<_> {
        let lines = found.lines(filter).into_iter();
        lines
            .map(|line| match line {
                Line::Session(i) => found.all[i].last,
                _ => panic!(),
            })
            .collect()
    };
    // As it was typed, then the words in the title, then the folder.
    assert_eq!(last("retry the"), [1, 2, 9]);
    assert_eq!(last("RETRY import"), [2, 1, 3]);
    assert_eq!(last("work place1"), [4, 2, 1, 9]);
    assert!(last("zebra").is_empty());
    let none = Found::new(vec![]);
    assert_eq!(none.lines(""), []);
    let alone = Found::new(vec![title("x", false)]);
    assert_eq!(alone.lines(""), [Line::Alone(1), Line::Session(0)]);
}

#[gpui::test]
fn thousands_of_sessions_are_all_there_and_enter_opens_the_thread(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(3));
    let (view, id) = open(&app, cx);
    let mut all: Vec<_> = (0..5000).map(session).collect();
    for alone in &mut all[4000..] {
        alone.person = false;
    }
    app.reply(id, listed(all), cx);
    let count = |cx: &VisualTestContext| view.read_with(cx, |s, cx| s.count(cx));
    let at = |cx: &VisualTestContext| {
        view.read_with(cx, |s, _| s.session(s.cursor).map(|s| s.id.clone()))
    };
    assert_eq!(count(cx), "5,000 sessions");
    assert_eq!(at(cx).as_deref(), Some("s0"));
    key(cx, "down pagedown up pageup up");
    assert_eq!(at(cx).as_deref(), Some("s0"));
    // The cursor steps over the heading, both ways.
    view.update(cx, |s, cx| s.choose(3999, cx));
    key(cx, "down");
    assert_eq!(at(cx).as_deref(), Some("s4000"));
    key(cx, "up");
    assert_eq!(at(cx).as_deref(), Some("s3999"));
    view.update(cx, |s, cx| s.choose(usize::MAX, cx));
    key(cx, "down");
    assert_eq!(at(cx).as_deref(), Some("s4999"));
    key(cx, "4 9 9 9");
    assert_eq!(count(cx), "1 of 5,000 sessions");
    key(cx, "enter enter");
    let id = continues(&app, "s4999");
    assert!(app.sent.is_empty(), "one at a time");
    let mut new = thread(9);
    new.title = "Session number 4999".into();
    app.push(ServerMsg::Project(project(4, "place1")), cx);
    app.push(ServerMsg::Thread(new), cx);
    app.reply(id, Reply::Thread(ThreadId(9)), cx);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(9))));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn going_up_from_the_first_of_the_others_shows_what_is_chosen(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    // Without a person's session the first of the others stays, and the heading above it comes into sight.
    for (persons, chosen, top) in [(0, 1, 0), (1, 0, 0), (2, 1, 1), (3, 2, 2)] {
        let (view, id) = open(&app, cx);
        let all = (0..60).map(|i| Session {
            person: i < persons,
            ..session(i)
        });
        app.reply(id, listed(all.collect()), cx);
        for line in [50, persons + 1] {
            view.update(cx, |s, cx| s.choose(line, cx));
            cx.run_until_parked();
        }
        let at = |cx: &VisualTestContext| {
            view.read_with(cx, |s, _| {
                let scrolled = -s.scroll.0.borrow().base_handle.offset().y;
                (s.cursor, scrolled / px(ROW))
            })
        };
        assert_eq!(at(cx), (persons + 1, (persons + 1) as f32));
        key(cx, "up");
        assert_eq!(at(cx), (chosen, top as f32), "{persons}");
        key(cx, "escape");
    }
}

#[gpui::test]
fn what_cannot_be_continued_says_why_and_is_not_picked(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (view, id) = open(&app, cx);
    let blocked = |i, blocked| Session {
        blocked: Some(blocked),
        ..session(i)
    };
    let all = vec![
        blocked(0, Blocked::NoFolder),
        blocked(1, Blocked::NoAccount),
        session(2),
    ];
    app.reply(id, listed(all), cx);
    key(cx, "enter down enter");
    // The rows begin 160 below the top of the dialog.
    let row = |n: f32| 60. + 40. + 44. + 28. + 8. + ROW * (n + 0.5);
    click(cx, 460., row(0.));
    assert_eq!(view.read_with(cx, |s, _| s.cursor), 0);
    assert!(app.sent.is_empty());
    click(cx, 460., row(2.));
    let id = continues(&app, "s2");
    // It takes no other while it reads this one, and it says so.
    assert!(cx.debug_bounds("reading").is_some() && cx.debug_bounds("spinner").is_some());
    key(cx, "up enter x");
    view.read_with(cx, |s, _| assert_eq!(s.cursor, 2));
    click(cx, 460., row(2.));
    assert!(app.sent.is_empty());
    view.read_with(cx, |s, _| assert!(s.picked.is_some() && s.cursor == 2));
    refuse(&app, id, "This session is not there any more.", cx);
    assert!(cx.debug_bounds("reading").is_none() && cx.debug_bounds("spinner").is_none());
    view.read_with(cx, |s, _| {
        assert_eq!(
            s.error.as_deref(),
            Some("This session is not there any more.")
        );
    });
    focused(cx, "Input");
    key(cx, "enter");
    let id = continues(&app, "s2");
    // Whoever does not wait finds the thread in the sidebar.
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    app.push(ServerMsg::Thread(thread(9)), cx);
    app.reply(id, Reply::Thread(ThreadId(9)), cx);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
}

#[gpui::test]
fn a_row_says_what_is_special_about_its_session(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let nowhere = Session {
        folder: String::new(),
        ..session(1)
    };
    let states = [
        (session(1), false, None, ""),
        (session(1), true, None, "running now"),
        (session(1), true, Some(Blocked::NoFolder), "folder is gone"),
        (nowhere, false, Some(Blocked::NoFolder), "folder unknown"),
        (
            session(1),
            true,
            Some(Blocked::NoAccount),
            "no account can open it",
        ),
    ];
    for (session, running, blocked, state) in &states {
        let (_, id) = open(&app, cx);
        let session = Session {
            running: *running,
            blocked: *blocked,
            ..session.clone()
        };
        app.reply(id, listed(vec![session]), cx);
        for (.., other) in &states[1..] {
            let says = cx.debug_bounds(other).is_some();
            assert_eq!(says, other == state, "{state}: {other}");
        }
        key(cx, "escape");
    }
}

#[gpui::test]
fn a_list_that_takes_long_or_fails_says_so(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (view, id) = open(&app, cx);
    let count = |cx: &VisualTestContext| view.read_with(cx, |s, cx| s.count(cx));
    let failed = |cx: &VisualTestContext| {
        view.read_with(cx, |s, _| match &s.read {
            Read::Failed(why) => Some(why.clone()),
            _ => None,
        })
    };
    cx.executor().advance_clock(Duration::from_millis(149));
    cx.run_until_parked();
    assert_eq!(count(cx), "");
    assert!(cx.debug_bounds("spinner").is_none());
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(count(cx), "Reading the sessions");
    assert!(cx.debug_bounds("spinner").is_some());
    refuse(&app, id, "There is no room left.", cx);
    assert!(cx.debug_bounds("spinner").is_none());
    assert_eq!(failed(cx).as_deref(), Some("There is no room left."));
    assert_eq!(count(cx), "");
    let again = cx.debug_bounds("again").unwrap().center();
    cx.simulate_click(again, gpui::Modifiers::none());
    let (id, call) = app.call();
    assert_eq!(call, Call::Sessions);
    app.reply(id, listed(vec![]), cx);
    assert_eq!((count(cx), failed(cx)), (String::new(), None));
}

#[gpui::test]
fn a_new_connection_reads_the_list_again_but_picks_nothing(cx: &mut TestAppContext) {
    use crate::link::{Down, Event};
    use crate::store::{next_call, next_watch};
    let (app, cx) = setup(cx, snapshot(0));
    let (view, _) = open(&app, cx);
    let reconnect = |cx: &mut VisualTestContext, batched| {
        let (send, sent) = smol::channel::unbounded();
        let down = Event::Down(Down::Lost("closed".into()));
        let up = Event::Up { send };
        let batches = match batched {
            true => vec![vec![down, up]],
            false => vec![vec![down], vec![up]],
        };
        for events in batches {
            app.store.update(cx, |s, cx| s.receive(events, cx));
            cx.run_until_parked();
        }
        assert_eq!(next_call(&sent).1, Call::Watch);
        sent
    };
    let sent = reconnect(cx, false);
    assert_eq!(next_call(&sent).1, Call::Sessions);
    let sent = reconnect(cx, true);
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Sessions);
    app.reply(id, listed(vec![session(1)]), cx);
    key(cx, "enter");
    let session = "s1".to_owned();
    assert_eq!(
        next_call(&sent).1,
        Call::Continue {
            engine: "kimi".into(),
            session,
            folder: None,
            title: None,
        }
    );
    let sent = reconnect(cx, true);
    assert_eq!(next_watch(&sent), None);
    assert!(sent.is_empty());
    view.read_with(cx, |s, _| {
        assert_eq!(
            s.error.as_deref(),
            Some("Can't reach the daemon. Try again.")
        );
        assert!(s.picked.is_none());
    });
}

#[gpui::test]
fn the_button_beside_new_thread_opens_it(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    let button = cx.debug_bounds("continue").unwrap();
    let new = cx.debug_bounds("new thread").unwrap();
    assert!(button.right() <= new.left() && button.top() == new.top());
    assert!(new.right() < px(crate::theme::SIDEBAR));
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    focused(cx, context::SESSIONS);
    assert_eq!(app.call().1, Call::Sessions);
}

#[gpui::test]
fn before_an_account_is_in_use_it_asks_for_one(cx: &mut TestAppContext) {
    let mut data = snapshot(0);
    data.search = None;
    data.accounts[0].used = None;
    let (app, cx) = setup(cx, data);
    let asks = |app: &Fixture, cx: &mut VisualTestContext| {
        focused(cx, context::ACCOUNTS);
        app.shell
            .read_with(cx, |s, _| match &s.layer.as_ref().unwrap().content {
                Dialog::Settings(view, _) => view.entity_id(),
                _ => panic!(),
            })
    };
    // The first window asks on its own.
    let first = asks(&app, cx);
    assert_eq!(app.call().1, Call::LookForAccounts);
    key(cx, "ctrl-shift-o");
    assert_eq!(asks(&app, cx), first);
    assert!(app.sent.is_empty());
    key(cx, "escape");
    let button = cx.debug_bounds("continue").unwrap().center();
    cx.simulate_click(button, gpui::Modifiers::none());
    assert_ne!(asks(&app, cx), first);
    assert_eq!(app.call().1, Call::LookForAccounts);
    key(cx, "escape");
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn accounts_whose_sessions_nobody_read_are_named(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    let mine = data.accounts[0].clone();
    let account = |id, engine: &str, used, present| Account {
        id: AccountId(id),
        engine: engine.into(),
        used,
        present,
        ..mine.clone()
    };
    let without: Vec<_> = vec![
        account(1, "claude", Some(true), true),
        account(2, "codex", None, true),
        account(3, "claude", Some(false), false),
    ];
    data.accounts.clone_from(&without);
    let (app, cx) = setup(cx, data.clone());
    let unused = |app: &Fixture, cx: &mut VisualTestContext, unused| {
        let (view, id) = open(app, cx);
        app.reply(
            id,
            Reply::Sessions(bc_proto::Sessions {
                sessions: vec![session(1)],
                unused,
                failed: vec![],
                sources: vec![],
            }),
            cx,
        );
        let unused = view.read_with(cx, |s, _| s.unused);
        assert_eq!(unused > 0, cx.debug_bounds("choose accounts").is_some());
        unused
    };
    assert_eq!(unused(&app, cx, 0), 0);
    key(cx, "escape");
    for new in [
        account(4, "claude", None, true),
        account(5, "claude", Some(false), true),
    ] {
        app.push(ServerMsg::Account(new), cx);
    }
    assert_eq!(unused(&app, cx, 2), 2);
    let choose = cx.debug_bounds("choose accounts").unwrap().center();
    cx.simulate_click(choose, gpui::Modifiers::none());
    focused(cx, context::ACCOUNTS);
    assert_eq!(app.call().1, Call::LookForAccounts);
    key(cx, "escape");
    assert_eq!(unused(&app, cx, 2), 2);
    key(cx, "ctrl-,");
    focused(cx, context::ACCOUNTS);
}

#[gpui::test]
fn a_long_error_wraps_and_the_dialog_stays_in_the_window(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(gpui::size(px(640.), px(480.)));
    let (_, id) = open(&app, cx);
    let home = std::env::var("HOME").unwrap();
    let text = "Sessions of Kimi could not be read: ~/.kimi-code/sessions/a-project-with-a-long-name/\
        00000000-0000-4000-8000-000000000001/state.json: expected a string or a map while reading the first \
        message of the session at line 17 column 233, and 1 more";
    let why = text.split_once('~').unwrap().1;
    app.reply(
        id,
        Reply::Sessions(bc_proto::Sessions {
            sessions: (0..100).map(session).collect(),
            failed: vec![("Kimi".into(), format!("{home}{why}"))],
            unused: 1,
            sources: vec![],
        }),
        cx,
    );
    let error = cx.debug_bounds(text).unwrap();
    assert!(
        error.size.height > px(16.) && error.size.height <= px(48.),
        "{error:?}"
    );
    let dialog = cx.debug_bounds("sessions dialog").unwrap();
    assert!(dialog.bottom() <= px(480.), "{dialog:?}");
}

#[gpui::test]
fn filters_by_agent_and_lines_up_titles_even_without_a_logo(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (view, id) = open(&app, cx);
    let reports = Session {
        title: "Revisão dos relatórios".into(),
        agent: "Antigravity".into(),
        engine: "antigravity".into(),
        ..session(0)
    };
    let other = Session {
        title: "Relatórios".into(),
        engine: "unknown".into(),
        agent: "Other".into(),
        ..session(1)
    };
    let muse = Session {
        agent: "Muse".into(),
        engine: "muse".into(),
        copies: false,
        ..session(2)
    };
    assert_eq!(
        continuation(&reports, "/work"),
        "continues a copy with Antigravity in /work"
    );
    assert_eq!(
        continuation(&muse, "/work"),
        "continues the session itself with Muse in /work"
    );
    let failed = vec![
        ("Grok".into(), "broken".into()),
        ("Kimi".into(), "busy".into()),
    ];
    app.reply(
        id,
        Reply::Sessions(bc_proto::Sessions {
            sessions: vec![reports, other, muse],
            failed,
            unused: 3,
            sources: vec![],
        }),
        cx,
    );
    assert!(
        cx.debug_bounds("Sessions of Grok could not be read: broken")
            .is_some()
    );
    assert!(
        cx.debug_bounds("Sessions of Kimi could not be read: busy")
            .is_some()
    );
    let title = cx.debug_bounds("Revisão dos relatórios").unwrap();
    assert_eq!(title.left(), cx.debug_bounds("Relatórios").unwrap().left());
    assert!(
        cx.debug_bounds("bc/agents/antigravity.svg")
            .unwrap()
            .right()
            <= title.left()
    );
    key(cx, "r e l a t o r i o s space a n t i g r a v i t y");
    assert_eq!(view.read_with(cx, |s, _| s.lines.len()), 1);
    key(cx, "enter");
    assert_eq!(
        app.call().1,
        Call::Continue {
            engine: "antigravity".into(),
            session: "s0".into(),
            folder: None,
            title: None,
        }
    );
}

#[test]
fn an_id_finds_its_session_in_whatever_has_it() {
    let one = "7a1c2e30-0b5d-4c1e-9f00-5a6b7c8d9e0f";
    let ids = [
        ("Claude", "00000000-1111-4222-8333-444444444444"),
        ("Antigravity", one),
        ("Kimi", "session_0f9e8d7c-1234-4abc-8def-0123456789ab"),
        ("OpenCode", "ses_d468e40c4ffe3BDJ3d69yNlM22"),
        ("Odd", "x1"),
    ];
    let all = ids.into_iter().enumerate().map(|(i, (agent, id))| Session {
        agent: agent.into(),
        id: id.into(),
        title: "Release 20261227 of the importer".into(),
        ..session(i)
    });
    let found = Found::new(all.collect());
    let at = |filter: &str| -> Vec<usize> {
        let line = |line| match line {
            Line::Session(i) => i,
            _ => panic!(),
        };
        found.lines(filter).into_iter().map(line).collect()
    };
    for filter in [
        one,
        "7a1c2e30",
        "  7a1c2e30-0b5d\n",
        &format!("agy --conversation={one}"),
        &format!("agy --conversation=\"{one}\" --add-dir /work"),
        &format!("https://example.com/{one}?x=1"),
        &format!("rollout-2026-12-27T10-00-00-{one}.jsonl"),
    ] {
        assert_eq!(at(filter), [1], "{filter}");
    }
    let kimi = "kimi --session 0f9e8d7c-1234-4abc-8def-0123456789ab";
    assert_eq!(at(kimi), [2]);
    assert_eq!(at("opencode -s ses_d468e40c4ffe3BDJ3d69yNlM22"), [3]);
    // Words that no id has are words.
    assert_eq!(at("20261227"), [0, 1, 2, 3, 4]);
    assert_eq!(at("kimi importer"), [2]);
    assert_eq!(at("7a1c"), [0; 0]);
    let unknown = "claude --resume 99999999-0b5d-4c1e-9f00-5a6b7c8d9e0f";
    assert_eq!(at(unknown), [0; 0]);
}

#[gpui::test]
fn the_list_closes_but_the_picked_session_still_arrives(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (_, id) = open(&app, cx);
    app.reply(id, listed(vec![session(1)]), cx);
    key(cx, "enter");
    let id = continues(&app, "s1");
    app.push(ServerMsg::Off([bc_proto::Feature::Continue].into()), cx);
    focused(cx, context::COMPOSER);
    assert!(cx.debug_bounds("sessions dialog").is_none());
    app.push(ServerMsg::Thread(thread(9)), cx);
    app.reply(id, Reply::Thread(ThreadId(9)), cx);
    key(cx, "ctrl-shift-o");
    assert!(app.sent.is_empty());
    assert!(
        app.store
            .read_with(cx, |s, _| s.thread(ThreadId(9)).is_some())
    );
}

#[gpui::test]
fn a_moved_session_matches_both_folders_and_continues_in_the_new_one(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let (view, id) = open(&app, cx);
    let moved = Session {
        engine: "codex".into(),
        agent: "Codex".into(),
        folder: "/work/repos/exato/lexradar".into(),
        moved_from: Some("/work/repos/exato/datajud".into()),
        title: "Desenhe um site incrível".into(),
        ..session(1)
    };
    let moved_elsewhere = Session {
        engine: "codex".into(),
        agent: "Codex".into(),
        folder: "/work/repos/exato/lexradar".into(),
        moved_from: Some("/work/old/datajud".into()),
        title: "Another".into(),
        ..session(2)
    };
    app.reply(id, listed(vec![moved.clone(), moved_elsewhere.clone()]), cx);
    assert_eq!(
        continuation(&moved, &short_path(&moved.folder)),
        "continues a copy with Codex in /work/repos/exato/lexradar (was datajud)"
    );
    assert_eq!(
        continuation(&moved_elsewhere, &short_path(&moved_elsewhere.folder)),
        "continues a copy with Codex in /work/repos/exato/lexradar (was /work/old/datajud)"
    );
    assert!(cx.debug_bounds("moved").is_some());
    // Filtering by the old folder name finds the session.
    key(cx, "d a t a j u d");
    assert_eq!(view.read_with(cx, |s, _| s.lines.len()), 2);
    // Filtering by the new folder name also finds it.
    key(cx, "ctrl-a l e x r a d a r");
    assert_eq!(view.read_with(cx, |s, _| s.lines.len()), 2);
    key(cx, "enter");
    assert_eq!(
        app.call().1,
        Call::Continue {
            engine: "codex".into(),
            session: "s1".into(),
            folder: Some("/work/repos/exato/lexradar".into()),
            title: None,
        }
    );
}

#[gpui::test]
fn orchestrator_tabs_group_filter_and_import_selected_sessions_with_titles(
    cx: &mut TestAppContext,
) {
    use bc_proto::{Source, SourceGroup, SourceSession};

    let (app, cx) = setup(cx, snapshot(1));
    let (view, id) = open(&app, cx);

    let s1 = Session {
        engine: "claude".into(),
        agent: "Claude Code".into(),
        id: "c1".into(),
        title: "cornerstone".into(),
        folder: "/work/dd".into(),
        ..session(1)
    };
    let s2 = Session {
        engine: "codex".into(),
        agent: "Codex".into(),
        id: "x2".into(),
        title: "diagrama".into(),
        folder: "/work/dd".into(),
        ..session(2)
    };
    let s3 = Session {
        engine: "codex".into(),
        agent: "Codex".into(),
        id: String::new(),
        title: "unmatched".into(),
        folder: "/work/dd".into(),
        blocked: Some(Blocked::NoSession),
        ..session(3)
    };
    let s4 = Session {
        engine: "kimi".into(),
        agent: "Kimi".into(),
        id: "k4".into(),
        title: "opn".into(),
        folder: "/work/atta".into(),
        ..session(4)
    };
    let herdr = Source {
        id: "herdr".into(),
        name: "Herdr".into(),
        imported: 2,
        groups: vec![
            SourceGroup {
                name: "dd-intelligence".into(),
                folder: "/work/dd".into(),
                sessions: vec![
                    SourceSession {
                        session: s1.clone(),
                        detail: Some("Investigar faturamento".into()),
                        status: Some("done".into()),
                        suggested: false,
                    },
                    SourceSession {
                        session: s2.clone(),
                        detail: Some("Criar diagrama WOW".into()),
                        status: None,
                        suggested: true,
                    },
                    SourceSession {
                        session: s3,
                        detail: None,
                        status: None,
                        suggested: false,
                    },
                ],
            },
            SourceGroup {
                name: "atta".into(),
                folder: "/work/atta".into(),
                sessions: vec![SourceSession {
                    session: s4.clone(),
                    detail: None,
                    status: Some("working".into()),
                    suggested: false,
                }],
            },
        ],
    };

    app.reply(
        id,
        Reply::Sessions(bc_proto::Sessions {
            sessions: vec![s1, s2, s4],
            unused: 0,
            failed: vec![],
            sources: vec![herdr],
        }),
        cx,
    );

    // Source tabs are shown when orchestrators exist, and Ctrl+Tab cycles them too.
    key(cx, "ctrl-tab");
    assert_eq!(
        view.read_with(cx, |s, _| s.source),
        ActiveSource::Orchestrator(0)
    );
    key(cx, "ctrl-shift-tab");
    assert_eq!(view.read_with(cx, |s, _| s.source), ActiveSource::All);
    let herdr_tab = cx.debug_bounds("source herdr").unwrap().center();
    cx.simulate_click(herdr_tab, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |s, cx| s.count(cx)),
        "4 sessions, 2 already in Battlecruiser"
    );
    assert!(cx.debug_bounds("matched").is_some());
    assert!(cx.debug_bounds("no session id").is_some());
    assert!(cx.debug_bounds("done").is_some());
    assert!(cx.debug_bounds("working").is_some());

    // Cursor starts on first selectable row (skipping group header at index 0).
    assert_eq!(
        view.read_with(cx, |s, _| s.session(s.cursor).map(|s| s.id.clone())),
        Some("c1".into())
    );

    // Clicking the group header ticks all selectable sessions in dd-intelligence (c1 and x2, skipping blocked s3).
    let group_header = cx.debug_bounds("group dd-intelligence").unwrap().center();
    cx.simulate_click(group_header, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |s, _| s.ticked.len()), 2);
    assert!(cx.debug_bounds("Continue 2 sessions").is_some());

    // Filter by workspace name "atta" and press Tab to tick k4 as well.
    key(cx, "a t t a");
    assert_eq!(
        view.read_with(cx, |s, cx| s.count(cx)),
        "1 of 4 sessions, 2 already in Battlecruiser, 2 ticked"
    );
    key(cx, "tab");
    assert_eq!(view.read_with(cx, |s, _| s.ticked.len()), 3);

    // Press Enter to continue all 3 sequentially, preserving orchestrator titles.
    key(cx, "enter");

    let (id1, call1) = app.call();
    assert_eq!(
        call1,
        Call::Continue {
            engine: "claude".into(),
            session: "c1".into(),
            folder: None,
            title: Some("cornerstone".into()),
        }
    );
    assert!(app.sent.is_empty(), "imports sequentially one at a time");
    app.push(ServerMsg::Thread(thread(11)), cx);
    app.reply(id1, Reply::Thread(ThreadId(11)), cx);

    let (id2, call2) = app.call();
    assert_eq!(
        call2,
        Call::Continue {
            engine: "codex".into(),
            session: "x2".into(),
            folder: None,
            title: Some("diagrama".into()),
        }
    );
    // Simulate a failure on the second one: third should still run!
    refuse(&app, id2, "Corrupt rollout", cx);

    let (id3, call3) = app.call();
    assert_eq!(
        call3,
        Call::Continue {
            engine: "kimi".into(),
            session: "k4".into(),
            folder: None,
            title: Some("opn".into()),
        }
    );
    app.push(ServerMsg::Thread(thread(13)), cx);
    app.reply(id3, Reply::Thread(ThreadId(13)), cx);

    // Because 1 failed, dialog stays open with only the failed item left ticked and a summary error.
    assert!(app.dialog(cx));
    view.read_with(cx, |s, _| {
        assert_eq!(s.ticked.len(), 1);
        assert_eq!(s.ticked[0].id, "x2");
        assert!(s.done.contains(&("claude".into(), "c1".into())));
        assert!(s.done.contains(&("kimi".into(), "k4".into())));
        assert_eq!(
            s.error.as_deref(),
            Some("Continued 2 of 3. 1 session could not be read.")
        );
    });

    // Retry the remaining failed one -> succeeds and opens that thread.
    key(cx, "enter");
    let (id_retry, call_retry) = app.call();
    assert_eq!(
        call_retry,
        Call::Continue {
            engine: "codex".into(),
            session: "x2".into(),
            folder: None,
            title: Some("diagrama".into()),
        }
    );
    app.push(ServerMsg::Thread(thread(12)), cx);
    app.reply(id_retry, Reply::Thread(ThreadId(12)), cx);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(12))));
}
