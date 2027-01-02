use super::panel::{long, press, text};
use super::*;
use bc_proto::{Append, CallError, Change, ErrorCode, ItemId, Status, TurnId};
use gpui::{Bounds, Pixels, ScrollDelta, ScrollWheelEvent};

const LAYOUT: &str = "ctrl-, ctrl-, ctrl-,";
pub(super) const GROUP: &str = "ctrl-, ctrl-, ctrl-, enter escape";
pub(super) const TABS: &str = "ctrl-, ctrl-, ctrl-, down space escape";
pub(super) const BOTH: &str = "ctrl-, ctrl-, ctrl-, space end enter escape";

pub(super) fn t(id: i64) -> Row {
    Row::Thread(ThreadId(id))
}

pub(super) fn p(id: i64) -> Row {
    Row::Project(ProjectId(id))
}

pub(super) fn rows(app: &Fixture, cx: &VisualTestContext) -> Vec<Row> {
    app.shell
        .read_with(cx, |s, cx| s.threads.read(cx).rows.clone())
}

pub(super) fn tabs(app: &Fixture, cx: &VisualTestContext) -> Vec<i64> {
    app.shell.read_with(cx, |s, cx| {
        s.threads.read(cx).tabs.iter().map(|t| t.0).collect()
    })
}

pub(super) fn shown(app: &Fixture, cx: &VisualTestContext, id: i64) {
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(id))));
}

pub(super) fn refresh(cx: &mut VisualTestContext) {
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
}

pub(super) fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn click_on(cx: &mut VisualTestContext, name: &'static str) {
    refresh(cx);
    press(cx, name);
    cx.run_until_parked();
}

pub(super) fn menu(cx: &mut VisualTestContext, name: &'static str, choose: &str) {
    refresh(cx);
    let at = bounds(cx, name).center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    key(cx, choose);
}

fn in_hybrid(cx: &mut TestAppContext) -> (Fixture, &mut VisualTestContext, bc_proto::Live) {
    let (app, cx) = setup(cx, snapshot(1));
    let mut t = long(ThreadId(1));
    t.live.interactive = Some(bc_proto::Interactive {
        instance: bc_proto::RequestId::new_v4(),
        ready: true,
        detached: false,
        recorded: true,
        prompt: None,
    });
    let live = t.live.clone();
    app.opened(ThreadId(1), t, cx);
    refresh(cx);
    (app, cx, live)
}

#[gpui::test]
fn hybrid_shows_the_dialog_without_giving_it_the_composers_enter(cx: &mut TestAppContext) {
    use bc_proto::terminal::{Call as Pty, Input, PromptKind};
    let (app, cx, mut live) = in_hybrid(cx);
    key(cx, "a b");
    for (kind, label) in [
        (PromptKind::Permission, "Permission requested"),
        (PromptKind::Question, "Answer requested"),
        (PromptKind::Auth, "Sign in required"),
    ] {
        live.interactive.as_mut().unwrap().prompt = Some(kind);
        app.live(live.clone(), cx);
        refresh(cx);
        bounds(cx, label);
        bounds(cx, "transcript");
        assert!(bounds(cx, "screen").bottom() <= bounds(cx, "composer").top());
        focused(cx, context::COMPOSER);
        key(cx, "enter");
        focused(cx, context::COMPOSER);
        assert_eq!(app.draft(cx), "ab");
        if kind == PromptKind::Permission {
            key(cx, "ctrl-j");
        } else {
            click_on(cx, "terminal request");
        }
        focused(cx, context::SCREEN);
        live.interactive.as_mut().unwrap().prompt = None;
        app.live(live.clone(), cx);
        refresh(cx);
        focused(cx, context::COMPOSER);
        assert!(cx.debug_bounds("screen").is_none());
        assert_eq!(app.draft(cx), "ab");
    }
    let mut shown = 0;
    while !app.sent.is_empty() {
        if let Call::AgentTerminal { call, .. } = next_call(&app.sent).1 {
            match call {
                Pty::Show(_) => shown += 1,
                Pty::Input(Input::Focus(_)) | Pty::Resize(_) | Pty::Colors(_) => {}
                other => panic!("unexpected terminal input {other:?}"),
            }
        }
    }
    assert_eq!(shown, 1);
}

#[gpui::test]
fn hybrid_brings_a_question_out_of_the_hidden_terminal(cx: &mut TestAppContext) {
    use bc_proto::terminal::{Call as Pty, Frame, Input, Key, PromptKind, Row, Run, Update};
    let (app, cx, mut live) = in_hybrid(cx);
    let terminal_call = || loop {
        let (id, call) = next_call(&app.sent);
        if let Call::AgentTerminal { call, .. } = call
            && !matches!(
                call,
                Pty::Colors(_) | Pty::Input(Input::Focus(_)) | Pty::Next
            )
        {
            break (id, call);
        }
    };
    let (first, Pty::Show(size)) = terminal_call() else {
        panic!("expected a terminal")
    };
    let frame = Frame {
        size,
        ..Default::default()
    };
    app.reply(
        first,
        Reply::Terminal(Update {
            frame,
            rows: vec![],
        }),
        cx,
    );
    let next = loop {
        let (id, call) = next_call(&app.sent);
        if matches!(
            call,
            Call::AgentTerminal {
                call: Pty::Next,
                ..
            }
        ) {
            break id;
        }
    };
    let dialog = bc_proto::RequestId::new_v4();
    let row = Row {
        runs: vec![Run {
            text: "Allow close_page?".into(),
            columns: 17,
            style: Default::default(),
            wide: false,
        }],
        ..Default::default()
    };
    app.reply(
        next,
        Reply::Terminal(Update {
            frame: Frame {
                dialog: Some(dialog),
                ..frame
            },
            rows: vec![(0, row)],
        }),
        cx,
    );
    assert!(cx.debug_bounds("hybrid question").is_none());

    live.interactive.as_mut().unwrap().prompt = Some(PromptKind::Permission);
    app.live(live.clone(), cx);
    bounds(cx, "hybrid question");
    assert!(cx.debug_bounds("screen").is_none());
    focused(cx, context::COMPOSER);
    let sent = |key| assert_eq!(terminal_call().1, Pty::DialogKey { dialog, key });
    key(cx, "down");
    sent(Key::Down);
    focused(cx, context::SCREEN);
    key(cx, "up");
    sent(Key::Up);
    click_on(cx, "field");
    focused(cx, context::COMPOSER);
    key(cx, "a b enter escape");
    sent(Key::Escape);
    assert_eq!(app.draft(cx), "ab");
    focused(cx, context::COMPOSER);
    click_on(cx, "next option");
    sent(Key::Down);
    click_on(cx, "previous option");
    sent(Key::Up);
    click_on(cx, "cancel request");
    sent(Key::Escape);
    click_on(cx, "submit request");
    sent(Key::Enter);
    focused(cx, context::SCREEN);
    assert!(cx.debug_bounds("next question").is_none());
    live.interactive.as_mut().unwrap().prompt = Some(PromptKind::Question);
    app.live(live.clone(), cx);
    click_on(cx, "next question");
    sent(Key::Right);
    click_on(cx, "previous question");
    sent(Key::Left);
    key(cx, "left right");
    sent(Key::Left);
    sent(Key::Right);
    click_on(cx, "next option");
    sent(Key::Down);
    click_on(cx, "submit request");
    sent(Key::Enter);
    live.interactive.as_mut().unwrap().prompt = None;
    app.live(live, cx);
    focused(cx, context::COMPOSER);
    assert!(cx.debug_bounds("hybrid question").is_none());
    assert_eq!(app.draft(cx), "ab");
}

#[gpui::test]
fn hybrid_buttons_and_shortcut_keep_the_same_terminal_and_draft(cx: &mut TestAppContext) {
    use bc_proto::terminal::{Call as Pty, Input};
    let (app, cx, mut live) = in_hybrid(cx);
    bounds(cx, "field");
    for label in ["Native", "Split", "Terminal", "Hybrid", "screen"] {
        assert!(cx.debug_bounds(label).is_none(), "{label}");
    }
    key(cx, "a b");
    live.activity = bc_proto::Activity::Working;
    app.live(live, cx);
    click_on(cx, "hybrid terminal");
    focused(cx, context::SCREEN);
    key(cx, "ctrl-shift-x");
    focused(cx, context::COMPOSER);
    assert_eq!(app.draft(cx), "ab");
    key(cx, "ctrl-shift-x");
    focused(cx, context::SCREEN);
    key(cx, "ctrl-shift-x");
    focused(cx, context::COMPOSER);
    click_on(cx, "agent view");
    bounds(cx, "screen");
    assert!(cx.debug_bounds("field").is_none());
    click_on(cx, "agent view");
    bounds(cx, "field");
    assert_eq!(app.draft(cx), "ab");
    assert!(cx.debug_bounds("screen").is_none());
    let mut shown = 0;
    while !app.sent.is_empty() {
        match next_call(&app.sent).1 {
            Call::AgentTerminal { call, .. } => match call {
                Pty::Show(_) => shown += 1,
                Pty::Input(Input::Focus(_)) | Pty::Resize(_) | Pty::Colors(_) => {}
                other => panic!("unexpected terminal input {other:?}"),
            },
            Call::Interact { .. } | Call::ReturnToNative { .. } => panic!("restarted the CLI"),
            _ => {}
        }
    }
    assert_eq!(shown, 1);
}

#[gpui::test]
fn hybrid_activity_and_its_tooltip_update_under_a_stationary_pointer(cx: &mut TestAppContext) {
    let (app, cx, mut live) = in_hybrid(cx);
    let button = bounds(cx, "hybrid terminal");
    cx.simulate_mouse_move(button.center(), None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    bounds(cx, "agent hint Ready");
    live.activity = bc_proto::Activity::Working;
    app.live(live.clone(), cx);
    assert_eq!(bounds(cx, "hybrid terminal"), button);
    assert!(cx.debug_bounds("spinner").is_none());
    bounds(cx, "Agent is working");
    bounds(cx, "agent hint Agent is working");
    live.activity = bc_proto::Activity::Resting;
    live.background.push("build".into());
    app.live(live.clone(), cx);
    bounds(cx, "Tasks running in the background");
    bounds(cx, "agent hint Tasks running in the background");
    live.background.clear();
    app.live(live, cx);
    assert!(cx.debug_bounds("Tasks running in the background").is_none());
    bounds(cx, "agent hint Ready");
}

#[gpui::test]
fn the_agent_shortcut_respects_rebinding_and_the_terminal_switch(cx: &mut TestAppContext) {
    use crate::shortcuts::{Command, CustomShortcuts};
    let (app, cx, _) = in_hybrid(cx);
    cx.update(|_, cx| {
        let mut shortcuts = CustomShortcuts::default();
        shortcuts.set(Command::ToggleAgentTerminal, "F4".into());
        cx.set_global(shortcuts);
        keys::rebind(cx);
    });
    key(cx, "ctrl-shift-x");
    bounds(cx, "hybrid terminal");
    key(cx, "f4");
    bounds(cx, "screen");
    key(cx, "f4");
    bounds(cx, "field");
    app.push(ServerMsg::Off([Feature::Terminal].into()), cx);
    key(cx, "f4");
    bounds(cx, "field");
    assert!(cx.debug_bounds("hybrid terminal").is_none());
    assert!(cx.debug_bounds("agent view").is_none());
}

#[gpui::test]
fn default_view_survives_reload_and_leaves_open_threads_alone(cx: &mut TestAppContext) {
    use crate::pane::AgentView;
    use crate::shell::view::View;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    std::fs::write(&path, r#"{"thread":1,"layout":{"tabs":true}}"#).unwrap();
    let load = |app: &Fixture, cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            app.shell
                .update(cx, |s, cx| s.go_on(View::read(&path), path.clone(), w, cx))
        });
        cx.run_until_parked();
        app.shell
            .read_with(cx, |s, cx| s.pane.read(cx).default_view)
    };
    {
        let (app, cx) = setup(cx, snapshot(1));
        assert_eq!(load(&app, cx), AgentView::Hybrid);
        key(cx, LAYOUT);
        bounds(cx, "default Hybrid true");
        click_on(cx, "default Split false");
        bounds(cx, "default Split true");
        key(cx, "escape");
        assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
        while !app.sent.is_empty() {
            assert!(!matches!(
                next_call(&app.sent).1,
                Call::Interact { .. } | Call::StartInteractive { .. }
            ));
        }
    }
    let (next, cx) = setup(cx, snapshot(1));
    assert_eq!(load(&next, cx), AgentView::Split);
}

#[gpui::test]
fn settings_show_each_layout_as_it_is_chosen(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    let flat = [t(1), t(2), t(3), t(4)];
    let grouped = [p(1), t(2), t(4), p(2), t(1), t(3)];
    assert_eq!(rows(&app, cx), flat);
    assert_eq!(bounds(cx, "row 1").size.height, px(72.));
    assert!(cx.debug_bounds("thread tabs").is_none());
    key(cx, LAYOUT);
    bounds(cx, "Group by project false");
    bounds(cx, "Tabs false");
    key(cx, "down up enter");
    assert_eq!(rows(&app, cx), grouped);
    refresh(cx);
    for row in ["project 1", "row 2", "row 4"] {
        assert_eq!(bounds(cx, row).size.height, px(52.));
    }
    assert!(cx.debug_bounds("thread tabs").is_none());
    key(cx, "end space");
    assert_eq!(rows(&app, cx), grouped);
    assert_eq!(tabs(&app, cx), [1, 3]);
    assert_eq!(bounds(cx, "thread tabs").size.height, px(40.));
    key(cx, "home space");
    assert_eq!(rows(&app, cx), [p(1), p(2)]);
    click_on(cx, "layout Tabs");
    assert_eq!(rows(&app, cx), flat);
    assert!(cx.debug_bounds("thread tabs").is_none());
    key(
        cx,
        "ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-,",
    );
    focused(cx, context::ACCOUNTS);
    click_on(cx, "section Layout");
    // It opens at its top, and this one is further down.
    key(cx, "down up");
    click_on(cx, "layout Group by project");
    bounds(cx, "Group by project true");
    key(cx, "escape");
    assert_eq!(rows(&app, cx), grouped);
}

#[gpui::test]
fn the_count_and_branches_line_up_with_the_project_name(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, GROUP);
    refresh(cx);
    let name = bounds(cx, "project name 1");
    for row in ["project total 1", "thread title 2", "thread title 4"] {
        assert_eq!(bounds(cx, row).left(), name.left());
    }
    let first = bounds(cx, "branch 2 false");
    let last = bounds(cx, "branch 4 true");
    assert_eq!(first.left(), last.left());
    assert_eq!(first.bottom(), last.top());
    assert!(last.right() < name.left());
    assert!(last.bottom() < bounds(cx, "row 4").bottom());
    click_on(cx, "project 1");
    assert!(cx.debug_bounds("branch 2 false").is_none());
    assert_eq!(bounds(cx, "project total 1").left(), name.left());
    key(cx, "ctrl-k i s s");
    refresh(cx);
    assert_eq!(rows(&app, cx), [t(1), t(2), t(3), t(4)]);
    assert!(cx.debug_bounds("branch 4 true").is_none());
    assert!(bounds(cx, "thread title 4").left() < name.left());
}

#[gpui::test]
fn projects_keep_their_places_and_sum_the_live_marks(cx: &mut TestAppContext) {
    use State::*;
    let mut data = snapshot(16);
    data.projects = vec![
        project(3, "Café2"),
        project(1, "cafe10"),
        project(2, "CAFE2"),
    ];
    let states = [
        Idle,
        Working,
        Question,
        Approval,
        Approval,
        Failed,
        Limited { until: Some(1) },
        Background,
        Limited { until: None },
        Idle,
    ];
    for (at, thread) in data.threads.iter_mut().enumerate() {
        thread.project = ProjectId(if at < 10 {
            2
        } else if at < 13 {
            3
        } else {
            1
        });
        thread.state = states.get(at).copied().unwrap_or(Idle);
        thread.unseen = at == 9;
    }
    let (app, cx) = setup(cx, data);
    key(cx, TABS);
    assert_eq!(rows(&app, cx), [p(2), p(3), p(1)]);
    refresh(cx);
    let total = bounds(cx, "project total 2");
    assert_eq!(total.left(), bounds(cx, "project name 2").left());
    let mut end = total.right();
    for mark in [
        "Approval 2",
        "Question 1",
        "Failed 1",
        "Limit 1",
        "Working 1",
        "Background 1",
        "Done 1",
    ] {
        let here = bounds(cx, mark);
        assert!(here.left() >= end);
        end = here.right();
    }
    assert!(end <= bounds(cx, "project 2").right());
    let mut changed = thread(16);
    changed.state = Approval;
    changed.returned = 100;
    app.push(ServerMsg::Thread(changed), cx);
    assert_eq!(rows(&app, cx), [p(2), p(3), p(1)]);
    key(cx, "ctrl-3");
    shown(&app, cx, 16);
}

#[gpui::test]
fn headings_fold_by_click_or_enter_and_stay_folded_during_navigation(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(6));
    key(cx, GROUP);
    click_on(cx, "project 2");
    let folded = [p(1), t(2), t(4), t(6), p(2)];
    assert_eq!(rows(&app, cx), folded);
    key(cx, "escape");
    refresh(cx);
    bounds(cx, "selected project 2");
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 6);
    key(cx, "ctrl-tab");
    shown(&app, cx, 2);
    key(cx, "ctrl-2");
    shown(&app, cx, 4);
    let mut ask = thread(3);
    ask.state = State::Approval;
    app.push(ServerMsg::Thread(ask), cx);
    key(cx, "ctrl-j");
    shown(&app, cx, 3);
    assert_eq!(rows(&app, cx), folded);
    key(cx, "f6 enter");
    assert_eq!(
        rows(&app, cx),
        [p(1), t(2), t(4), t(6), p(2), t(3), t(1), t(5)]
    );
    key(cx, "enter");
    assert_eq!(rows(&app, cx), folded);
    key(cx, "home enter");
    assert_eq!(rows(&app, cx), [p(1), p(2)]);
    key(cx, "ctrl-1 ctrl-tab ctrl-shift-tab");
    shown(&app, cx, 3);
    key(cx, "down enter down down enter");
    shown(&app, cx, 1);
}

#[gpui::test]
fn holding_enter_folds_a_project_once(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, GROUP);
    key(cx, "f6 home");
    let enter = Keystroke::parse("enter").unwrap();
    let folded = [p(1), p(2), t(1), t(3)];
    hold(cx, enter.clone());
    assert_eq!(rows(&app, cx), folded);
    hold(cx, enter.clone());
    assert_eq!(rows(&app, cx), folded);
    click_on(cx, "project 1");
    assert_eq!(rows(&app, cx), [p(1), t(2), t(4), p(2), t(1), t(3)]);
    cx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn project_menus_start_in_that_project_fold_every_stack_and_open_layout(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, GROUP);
    menu(cx, "project 1", "down down down enter");
    assert_eq!(rows(&app, cx), [p(1), p(2)]);
    menu(cx, "project 2", "down down down enter");
    assert_eq!(rows(&app, cx).len(), 6);
    menu(cx, "project 1", "down enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(1))));
    menu(cx, "project 2", "down down down down enter");
    bounds(cx, "layout");
    key(cx, "enter down space escape");
    assert_eq!(rows(&app, cx), [p(1), p(2)]);
    menu(cx, "project 2", "down enter");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
    refresh(cx);
    bounds(cx, "selected project 2");
    menu(cx, "project 1", "down down down enter");
    bounds(cx, "layout");
}

#[gpui::test]
fn a_filter_and_the_closed_tail_are_flat_even_with_folded_stacks(cx: &mut TestAppContext) {
    for layout in [GROUP, BOTH, TABS] {
        let mut data = snapshot(100);
        for thread in &mut data.threads[4..] {
            thread.closed = Some(-thread.id.0);
        }
        data.threads[6].project = ProjectId(3);
        let (app, cx) = setup(cx, data);
        key(cx, layout);
        if layout != TABS {
            click_on(cx, "project 1");
        }
        let before = rows(&app, cx);
        assert!(!before.contains(&p(3)));
        key(cx, "ctrl-k i s s");
        assert_eq!(rows(&app, cx), (1..=4).map(t).collect::<Vec<_>>());
        click_on(cx, "show closed false");
        assert_eq!(rows(&app, cx), (1..=100).map(t).collect::<Vec<_>>());
        refresh(cx);
        bounds(cx, "project of 1");
        bounds(cx, "project of 5");
        key(cx, "ctrl-7");
        shown(&app, cx, 7);
        key(cx, "ctrl-k escape escape");
        assert_eq!(rows(&app, cx), before);
        click_on(cx, "closed threads");
        let all = rows(&app, cx);
        assert_eq!(&all[..before.len()], before);
        assert_eq!(all[before.len()], t(5));
        assert_eq!(all.last(), Some(&t(100)));
        refresh(cx);
        bounds(cx, "project of 5");
        click_on(cx, "closed threads");
        assert_eq!(rows(&app, cx), before);
    }
}

#[gpui::test]
fn project_rows_open_the_last_thread_or_the_first_still_open(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, "ctrl-7");
    key(cx, TABS);
    key(cx, "ctrl-1");
    shown(&app, cx, 2);
    click_on(cx, "project 2");
    shown(&app, cx, 7);
    key(cx, "ctrl-1 ctrl-tab f6 down enter");
    shown(&app, cx, 7);
    key(cx, "ctrl-1");
    shown(&app, cx, 4);
    let mut closed = thread(7);
    closed.closed = Some(1);
    app.push(ServerMsg::Thread(closed), cx);
    key(cx, "ctrl-2");
    shown(&app, cx, 1);
}

#[gpui::test]
fn reconnect_drops_a_missing_tab_when_the_project_stays_the_same(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    key(cx, TABS);
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 5);
    let (send, sent) = smol::channel::unbounded();
    let lost = Event::Down(Down::Lost("closed".into()));
    app.store
        .update(cx, |s, cx| s.receive(vec![lost, Event::Up { send }], cx));
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Watch);
    app.reply(id, Reply::Shell(snapshot(4)), cx);
    shown(&app, cx, 1);
    assert_eq!(tabs(&app, cx), [1, 3]);
    key(cx, "ctrl-tab ctrl-tab");
    shown(&app, cx, 1);
}

#[gpui::test]
fn selecting_a_thread_missing_from_the_store_does_not_make_a_tab(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    key(cx, TABS);
    let list = app.shell.read_with(cx, |s, _| s.threads.clone());
    list.update(cx, |list, cx| {
        list.select(Some(Showing::Thread(ThreadId(3))), false, cx)
    });
    assert!(tabs(&app, cx).is_empty());
}

#[gpui::test]
fn tabs_follow_ids_through_state_changes_closed_threads_and_a_new_thread(cx: &mut TestAppContext) {
    let mut data = snapshot(7);
    data.threads[2].closed = Some(1);
    let (app, cx) = setup(cx, data);
    key(cx, BOTH);
    let mut ask = thread(7);
    ask.state = State::Question;
    app.push(ServerMsg::Thread(ask), cx);
    assert_eq!(tabs(&app, cx), [1, 5, 7]);
    click_on(cx, "project 2");
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 7);
    key(cx, "ctrl-tab");
    shown(&app, cx, 1);
    click_on(cx, "thread tab 5");
    shown(&app, cx, 5);
    key(cx, "ctrl-k 3");
    click_on(cx, "show closed false");
    key(cx, "enter");
    assert_eq!(tabs(&app, cx), [1, 3, 5, 7]);
    assert!(cx.debug_bounds("close tab 3").is_none());
    key(cx, "ctrl-tab");
    shown(&app, cx, 5);
    assert_eq!(tabs(&app, cx), [1, 5, 7]);
    click_on(cx, "add tab");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
    assert!(bounds(cx, "new thread tab").left() >= bounds(cx, "thread tab 7").right());
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 7);
    key(cx, "ctrl-n ctrl-tab");
    shown(&app, cx, 1);
    key(cx, "ctrl-shift-n e m p enter");
    bounds(cx, "new thread tab");
    assert!(tabs(&app, cx).is_empty());
}

fn close(app: &Fixture, id: i64, stop: bool, cx: &mut VisualTestContext) {
    let asked = app.asks();
    let [(call, request)] = &asked[..] else {
        panic!("{asked:?}")
    };
    assert_eq!(
        *request,
        Call::CloseThread {
            thread: ThreadId(id),
            stop
        }
    );
    let mut thread = thread(id);
    thread.closed = Some(1);
    app.push(ServerMsg::Thread(thread), cx);
    app.reply(*call, Reply::Done, cx);
}

#[gpui::test]
fn closing_under_a_filter_uses_the_visible_neighbour_unless_tabs_are_on(cx: &mut TestAppContext) {
    for (layout, next) in [(GROUP, 2), (BOTH, 3)] {
        let mut data = snapshot(3);
        data.threads[2].title = "Hidden".into();
        let (app, cx) = setup(cx, data);
        key(cx, layout);
        key(cx, "ctrl-k i s s enter");
        assert_eq!(rows(&app, cx), [t(1), t(2)]);
        key(cx, "ctrl-w");
        close(&app, 1, false, cx);
        shown(&app, cx, next);
    }
}

#[gpui::test]
fn closing_uses_tab_or_stack_order_then_the_next_project(cx: &mut TestAppContext) {
    for layout in [GROUP, TABS, BOTH] {
        let mut data = snapshot(6);
        data.threads[4].returned = 10;
        let (app, cx) = setup(cx, data);
        key(cx, layout);
        if layout != TABS {
            click_on(cx, "project 2");
        }
        key(cx, "ctrl-w");
        close(&app, 5, false, cx);
        let next = if layout == GROUP { 1 } else { 3 };
        shown(&app, cx, next);
        key(cx, "ctrl-w");
        close(&app, next, false, cx);
        key(cx, "ctrl-w");
        close(&app, 4 - next, false, cx);
        shown(&app, cx, if layout == TABS { 2 } else { 6 });
        assert!(!rows(&app, cx).contains(&p(2)));
    }
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_tab_uses_the_same_close_confirmation_and_menu_as_a_row(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(6));
    key(cx, TABS);
    click_on(cx, "close tab 1");
    let asked = app.asks();
    let [
        (
            id,
            Call::CloseThread {
                thread: ThreadId(1),
                stop: false,
            },
        ),
    ] = &asked[..]
    else {
        panic!("{asked:?}")
    };
    let error = CallError {
        code: ErrorCode::Busy,
        message: "Still running".into(),
    };
    app.push(
        ServerMsg::Reply {
            id: *id,
            result: Err(error),
        },
        cx,
    );
    assert!(app.dialog(cx));
    key(cx, "enter");
    close(&app, 1, true, cx);
    shown(&app, cx, 3);
    menu(cx, "thread tab 5", "down down down enter");
    close(&app, 5, false, cx);
    shown(&app, cx, 3);
    key(cx, "ctrl-k 1");
    click_on(cx, "show closed false");
    key(cx, "enter");
    menu(cx, "thread tab 1", "down down enter");
    let asked = app.asks();
    let [
        (
            id,
            Call::ReopenThread {
                thread: ThreadId(1),
            },
        ),
    ] = &asked[..]
    else {
        panic!("{asked:?}")
    };
    app.push(ServerMsg::Thread(thread(1)), cx);
    app.reply(*id, Reply::Done, cx);
    shown(&app, cx, 1);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_menu_of_a_tab_removes_the_worktree_of_its_thread(cx: &mut TestAppContext) {
    let mut data = snapshot(4);
    data.threads[2].worktree = super::changes::worktree("here", false);
    let (app, cx) = setup(cx, data);
    key(cx, TABS);
    shown(&app, cx, 1);
    menu(cx, "thread tab 3", "down down down down enter");
    shown(&app, cx, 3);
    let calls = std::iter::from_fn(|| (!app.sent.is_empty()).then(|| next_call(&app.sent).1));
    let remove = Call::RemoveWorktree {
        thread: ThreadId(3),
    };
    assert_eq!(calls.filter(|call| *call == remove).count(), 1);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_tab_shows_highlights_and_renames_like_a_row(cx: &mut TestAppContext) {
    let mut data = snapshot(4);
    data.threads[2].highlights = vec![bc_proto::Highlight {
        at: 1,
        text: "Newest".into(),
    }];
    let (_, cx) = setup(cx, data);
    key(cx, TABS);
    refresh(cx);
    let at = bounds(cx, "thread tab 3").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    bounds(cx, "thread tip 3");
    bounds(cx, "highlight 3 0");
    menu(cx, "thread tab 3", "down enter");
    focused(cx, context::RENAME);
}

#[gpui::test]
fn the_button_for_a_new_tab_names_the_key_that_the_person_chose(cx: &mut TestAppContext) {
    use crate::shortcuts::{Command, CustomShortcuts};
    let (_, cx) = setup(cx, snapshot(4));
    key(cx, TABS);
    cx.update(|_, cx| {
        let mut own = CustomShortcuts::default();
        own.set(Command::NewThread, "F4".into());
        cx.set_global(own);
    });
    refresh(cx);
    let at = bounds(cx, "add tab").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    bounds(cx, "New thread, F4");
}

#[gpui::test]
fn thousands_of_threads_and_hundreds_of_projects_remain_reachable(cx: &mut TestAppContext) {
    let mut data = snapshot(5000);
    data.projects = (1..=500)
        .map(|id| project(id, &format!("repo{id}")))
        .collect();
    for t in &mut data.threads {
        t.project = ProjectId((t.id.0 - 1) / 10 + 1);
    }
    let (app, cx) = setup(cx, data);
    key(cx, BOTH);
    assert_eq!(rows(&app, cx).len(), 5500);
    key(cx, "f6 end enter");
    shown(&app, cx, 5000);
    refresh(cx);
    bounds(cx, "row 5000");
    assert!(cx.debug_bounds("project 1").is_none());
    cx.dispatch_action(keys::FoldAll(true));
    cx.run_until_parked();
    assert_eq!(rows(&app, cx).len(), 500);
    let mut ask = thread(1234);
    ask.project = ProjectId(124);
    ask.state = State::Approval;
    app.push(ServerMsg::Thread(ask), cx);
    key(cx, "ctrl-j");
    shown(&app, cx, 1234);
    refresh(cx);
    bounds(cx, "project 124");
    assert!(cx.debug_bounds("row 1234").is_none());
    key(cx, "ctrl-tab");
    shown(&app, cx, 1235);
    key(cx, "ctrl-k 5 0 0 0 enter");
    shown(&app, cx, 5000);
    key(cx, "ctrl-k escape escape");
    assert_eq!(rows(&app, cx).len(), 500);
    key(cx, GROUP);
    key(cx, "f6 home enter");
    shown(&app, cx, 1);
    key(cx, "f6 end enter");
    shown(&app, cx, 5000);
}

#[gpui::test]
fn short_tabs_leave_room_for_long_titles_and_stay_put_when_selected(cx: &mut TestAppContext) {
    let mut data = snapshot(5);
    data.threads[0].title = "public".into();
    data.threads[2].title = "Check the sidebar after merging the latest changes".into();
    data.threads[4].title = "進捗を確認する".into();
    let (app, cx) = setup(cx, data);
    key(cx, TABS);
    let positions = |cx: &mut VisualTestContext| {
        ["thread tab 1", "thread tab 3", "thread tab 5", "add tab"].map(|name| bounds(cx, name))
    };
    let before = positions(cx);
    let [short, long, wide, plus] = before;
    assert!(short.size.width < wide.size.width && wide.size.width < long.size.width);
    assert_eq!(short.right(), long.left());
    assert_eq!(long.right(), wide.left());
    assert!(wide.right() <= plus.left());
    let title = bounds(cx, "tab title 3");
    cx.simulate_mouse_move(long.center(), None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(positions(cx), before);
    assert_eq!(bounds(cx, "tab title 3"), title);
    click_on(cx, "thread tab 3");
    shown(&app, cx, 3);
    assert_eq!(positions(cx), before);
    assert!(bounds(cx, "tab title 3").right() < bounds(cx, "close tab 3").left());
    assert_eq!(bounds(cx, "close tab 3").center().y, long.center().y);
}

#[gpui::test]
fn a_small_overflow_fits_without_scrolling(cx: &mut TestAppContext) {
    let mut data = snapshot(8);
    for thread in &mut data.threads {
        thread.title = "Review the worktree changes before merging".into();
    }
    let (_, cx) = setup(cx, data);
    key(cx, TABS);
    cx.simulate_resize(size(px(1120.), px(760.)));
    refresh(cx);
    assert!(cx.debug_bounds("tab scroll").is_none());
    assert_eq!(
        bounds(cx, "thread tab 7").right(),
        bounds(cx, "tab viewport").right()
    );
    cx.simulate_resize(size(px(956.), px(760.)));
    refresh(cx);
    bounds(cx, "tab scroll");
    key(cx, "ctrl-shift-tab");
    assert_eq!(
        bounds(cx, "thread tab 7").right(),
        bounds(cx, "tab viewport").right()
    );
}

#[gpui::test]
fn a_rename_and_a_resize_keep_the_selected_tab_in_view(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(20));
    key(cx, TABS);
    key(cx, "ctrl-tab ctrl-tab ctrl-tab ctrl-tab ctrl-tab");
    shown(&app, cx, 11);
    let right = bounds(cx, "tab viewport").right();
    assert_eq!(bounds(cx, "thread tab 11").right(), right);
    let mut longer = thread(3);
    longer.title = "A much longer title before the selected thread".into();
    app.push(ServerMsg::Thread(longer), cx);
    assert_eq!(bounds(cx, "thread tab 11").right(), right);
    cx.simulate_resize(size(px(942.), px(760.)));
    refresh(cx);
    assert_eq!(
        bounds(cx, "thread tab 11").right(),
        bounds(cx, "tab viewport").right()
    );
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 9);
    assert!(bounds(cx, "thread tab 9").left() >= bounds(cx, "thread tabs").left());
}

#[gpui::test]
fn overflow_keeps_tab_bounds_and_the_line_tracks_the_wheel(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, TABS);
    let first = bounds(cx, "thread tab 1");
    assert!(cx.debug_bounds("tab scroll").is_none());
    for id in [9, 11, 13, 15] {
        let mut row = thread(id);
        row.title = thread(1).title;
        app.push(ServerMsg::Thread(row), cx);
    }
    assert_eq!(bounds(cx, "thread tab 1"), first);
    let strip = bounds(cx, "thread tabs");
    let right = bounds(cx, "tab viewport").right();
    let line = bounds(cx, "tab scroll");
    assert_eq!(line.left(), first.left());
    assert!(line.left() > strip.left());
    assert_eq!(line.bottom(), strip.bottom());
    assert_eq!(line.size.height, px(2.));
    let width = right - first.left();
    let expected = width * (width / (first.size.width * 8.));
    assert!((line.size.width - expected).abs() < px(1.));
    let scroll = |cx: &mut VisualTestContext, amount| {
        cx.simulate_event(ScrollWheelEvent {
            position: first.center(),
            delta: ScrollDelta::Pixels(point(px(0.), amount)),
            ..Default::default()
        });
        cx.run_until_parked();
        bounds(cx, "tab scroll")
    };
    let middle = scroll(cx, -first.size.width);
    assert_eq!(middle.size, line.size);
    assert!(middle.left() > line.left() && middle.right() < right);
    assert_eq!(scroll(cx, -width).right(), right);
    assert_eq!(scroll(cx, width), line);
}

#[gpui::test]
fn only_visible_tabs_are_built_and_scrolling_leaves_the_plus_in_place(cx: &mut TestAppContext) {
    let mut data = snapshot(5000);
    for thread in &mut data.threads {
        thread.project = ProjectId(1);
    }
    let (app, cx) = setup(cx, data);
    key(cx, TABS);
    assert_eq!(tabs(&app, cx).len(), 5000);
    refresh(cx);
    let plus = bounds(cx, "add tab");
    let right = bounds(cx, "tab viewport").right();
    assert!(right < plus.left());
    let first = bounds(cx, "thread tab 1");
    assert_eq!(bounds(cx, "tab scroll").size.width, px(24.));
    assert!(cx.debug_bounds("thread tab 7").is_none());
    assert!(cx.debug_bounds("thread tab 5000").is_none());
    cx.simulate_event(ScrollWheelEvent {
        position: first.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -first.size.width * 3.)),
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("thread tab 1").is_none());
    assert_eq!(bounds(cx, "thread tab 4"), first);
    assert_eq!(bounds(cx, "add tab"), plus);
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 5000);
    assert_eq!(bounds(cx, "thread tab 5000").right(), right);
    assert_eq!(bounds(cx, "tab scroll").right(), right);
    assert!(cx.debug_bounds("thread tab 1").is_none());
    key(cx, "ctrl-tab");
    assert_eq!(bounds(cx, "thread tab 1"), first);
    click_on(cx, "add tab");
    assert_eq!(bounds(cx, "new thread tab").right(), right);
    assert_eq!(bounds(cx, "add tab"), plus);
    key(cx, "ctrl-b");
    assert_eq!(
        bounds(cx, "new thread tab").right(),
        bounds(cx, "tab viewport").right()
    );
}

#[gpui::test]
fn the_strip_ticks_only_for_a_live_limit_in_its_project(cx: &mut TestAppContext) {
    use std::rc::Rc;

    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = setup(cx, snapshot(3));
    key(cx, "ctrl-b");
    let mut limited = thread(3);
    limited.state = State::Limited {
        until: Some(crate::format::now() + 600_000),
    };
    app.push(ServerMsg::Thread(limited.clone()), cx);
    let strip = app.shell.read_with(cx, |s, _| s.bars.strip.clone());
    let ticks = Rc::new(Cell::new(0));
    let count = ticks.clone();
    let _watch = cx.update(|_, cx| cx.observe(&strip, move |_, _| count.set(count.get() + 1)));
    let minute = |cx: &mut VisualTestContext| {
        ticks.set(0);
        cx.executor().advance_clock(Duration::from_secs(59));
        cx.run_until_parked();
        assert_eq!(ticks.get(), 0);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        ticks.get()
    };
    assert_eq!(minute(cx), 0);
    key(cx, TABS);
    assert!(!app.visible(cx));
    assert_eq!(minute(cx), 1);
    key(cx, "ctrl-1");
    assert_eq!(minute(cx), 0);
    key(cx, "ctrl-2");
    assert_eq!(minute(cx), 1);
    limited.state = State::Limited { until: Some(1) };
    app.push(ServerMsg::Thread(limited), cx);
    assert_eq!(minute(cx), 0);
}

#[gpui::test]
fn the_strip_is_kept_while_typing_streaming_and_idle(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = setup(cx, snapshot(1));
    let one = ThreadId(1);
    app.opened(one, long(one), cx);
    key(cx, TABS);
    refresh(cx);
    bounds(cx, "thread tab 1");
    let mut item = text(TurnId(1), 9000);
    item.ended = None;
    item.status = Status::Running;
    app.push(
        ServerMsg::Change(Change {
            thread: one,
            turns: vec![],
            items: vec![item],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    key(cx, "a");
    let frames = FRAMES.get();
    key(cx, "b");
    assert!(FRAMES.get() > frames);
    assert!(cx.debug_bounds("thread tabs").is_none());
    let frames = FRAMES.get();
    app.push(
        ServerMsg::Append(Append {
            thread: one,
            item: ItemId(9000),
            at: "Line 9000.".len() as u64,
            text: " more".into(),
        }),
        cx,
    );
    assert!(FRAMES.get() > frames);
    assert!(cx.debug_bounds("thread tabs").is_none());
    let mut turn = long(one).page.turns.remove(0);
    turn.end = Some(bc_proto::End {
        at: 5,
        outcome: bc_proto::Outcome::Completed,
    });
    app.push(
        ServerMsg::Change(Change {
            thread: one,
            turns: vec![turn],
            items: vec![text(TurnId(1), 9000)],
            removed: vec![],
            live: None,
        }),
        cx,
    );
    key(cx, "shift-f6");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let frames = FRAMES.get();
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(FRAMES.get(), frames);
}

#[gpui::test]
fn the_next_window_restores_layout_folds_and_last_threads_and_forgets_missing_projects(
    cx: &mut TestAppContext,
) {
    use crate::shell::view::View;
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("view");
    fs::write(&file, r#"{"thread":3}"#).unwrap();
    let load = |app: &Fixture, cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            app.shell
                .update(cx, |s, cx| s.go_on(View::read(&file), file.clone(), w, cx))
        });
        cx.run_until_parked();
    };
    let save = |app: &Fixture, cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|w, cx| app.shell.update(cx, |s, cx| s.save_view_now(w, cx)));
    };
    {
        let (app, cx) = setup(cx, snapshot(6));
        load(&app, cx);
        shown(&app, cx, 3);
        assert_eq!(rows(&app, cx).len(), 6);
        assert!(tabs(&app, cx).is_empty());
        key(cx, "ctrl-6");
        key(cx, BOTH);
        click_on(cx, "project 1");
        save(&app, cx);
    }
    let (app, cx) = setup(cx, snapshot(6));
    load(&app, cx);
    shown(&app, cx, 6);
    assert_eq!(rows(&app, cx), [p(1), p(2), t(1), t(3), t(5)]);
    assert_eq!(tabs(&app, cx), [2, 4, 6]);
    refresh(cx);
    bounds(cx, "selected project 1");
    key(cx, GROUP);
    key(cx, "ctrl-2");
    shown(&app, cx, 3);
    app.push(ServerMsg::ProjectGone(ProjectId(1)), cx);
    save(&app, cx);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["layout"]["folded"], serde_json::json!([]));
    assert_eq!(saved["layout"]["last"], serde_json::json!({"2":3}));
}

#[gpui::test]
fn no_project_means_no_tab_strip(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(0));
    key(cx, TABS);
    assert_eq!(app.showing(cx), None);
    assert!(cx.debug_bounds("thread tabs").is_none());
    key(cx, "ctrl-shift-n enter");
    bounds(cx, "new thread tab");
}

#[gpui::test]
fn closing_a_tab_under_the_pointer_leaves_the_shown_thread_alone(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    key(cx, TABS);
    let at = bounds(cx, "thread tab 3").center();
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    press(cx, "close tab 3");
    cx.run_until_parked();
    close(&app, 3, false, cx);
    shown(&app, cx, 1);
    assert_eq!(tabs(&app, cx), [1, 5]);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn reopening_finds_the_folded_heading_at_the_other_end_of_the_list(cx: &mut TestAppContext) {
    let mut data = snapshot(5000);
    data.threads[1].closed = Some(1);
    let (app, cx) = setup(cx, data);
    key(cx, GROUP);
    key(cx, "f6 home enter escape");
    click_on(cx, "closed threads");
    menu(cx, "row 2", "down down enter");
    let asks = app.asks();
    let [
        (
            id,
            Call::ReopenThread {
                thread: ThreadId(2),
            },
        ),
    ] = &asks[..]
    else {
        panic!("{asks:?}")
    };
    app.push(ServerMsg::Thread(thread(2)), cx);
    app.reply(*id, Reply::Done, cx);
    shown(&app, cx, 2);
    refresh(cx);
    bounds(cx, "selected project 1");
    assert!(!rows(&app, cx).contains(&t(2)));
}

#[gpui::test]
fn a_folded_project_in_the_middle_takes_both_directions(cx: &mut TestAppContext) {
    let mut data = snapshot(8);
    data.threads[0].project = ProjectId(3);
    let (app, cx) = setup(cx, data);
    key(cx, GROUP);
    click_on(cx, "project 3");
    key(cx, "ctrl-tab");
    shown(&app, cx, 3);
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 8);
    let mut ask = thread(1);
    ask.project = ProjectId(3);
    ask.state = State::Question;
    app.push(ServerMsg::Thread(ask), cx);
    key(cx, "ctrl-j ctrl-shift-tab");
    shown(&app, cx, 8);
}

#[gpui::test]
fn closing_the_new_thread_tab_returns_without_closing_a_thread(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    key(cx, TABS);
    click_on(cx, "thread tab 3");
    shown(&app, cx, 3);
    click_on(cx, "add tab");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
    assert!(bounds(cx, "new thread tab title").right() < bounds(cx, "close new thread tab").left());
    click_on(cx, "close new thread tab");
    shown(&app, cx, 3);
    assert_eq!(app.asks(), []);
    assert!(cx.debug_bounds("new thread tab").is_none());

    key(cx, "ctrl-n");
    assert_eq!(app.showing(cx), Some(Showing::New(ProjectId(2))));
    key(cx, "ctrl-w");
    shown(&app, cx, 3);
    assert_eq!(app.asks(), []);
}

#[gpui::test]
fn smart_ctrl_tab_attention_cycles_urgent_across_projects_focuses_asks_and_falls_back(
    cx: &mut TestAppContext,
) {
    use bc_proto::{Ask, AskId, Live, OpenAsk, Transcript};

    let mut data = snapshot(8);
    // 1: Working (p1), 2: Approval (p2, folded), 3: Question (p1), 4: Unread Done (p3),
    // 5: Unread Background (p2), 6: Failed seen (p1), 7: Idle seen (p1), 8: Closed (p2).
    let setup_rows = [
        (1, 1, State::Working, false, 800, None),
        (2, 2, State::Approval, false, 700, None),
        (3, 1, State::Question, false, 600, None),
        (4, 3, State::Idle, true, 500, None),
        (5, 2, State::Background, true, 400, None),
        (6, 1, State::Failed, false, 300, None),
        (7, 1, State::Idle, false, 200, None),
        (8, 2, State::Idle, true, 900, Some(1)),
    ];
    for (i, &(id, proj, state, unseen, returned, closed)) in setup_rows.iter().enumerate() {
        let t = &mut data.threads[i];
        assert_eq!(t.id, ThreadId(id));
        t.project = ProjectId(proj);
        t.state = state;
        t.unseen = unseen;
        t.returned = returned;
        t.closed = closed;
    }

    let (app, cx) = setup(cx, data);
    // Enable both Grouped and Tabs, and fold project 2 so thread 2 and 5 are hidden in sidebar.
    key(cx, BOTH);
    click_on(cx, "project 2");
    // Open Settings > Layout and choose "Needs attention".
    key(cx, "ctrl-,");
    click_on(cx, "section Layout");
    click_on(cx, "tab switch Needs attention false");
    key(cx, "escape");

    // Start on Working thread 1 (in project 1).
    click_on(cx, "row 1");
    shown(&app, cx, 1);

    // Ctrl+Tab jumps across projects to folded Approval thread 2 and focuses its ask card.
    key(cx, "ctrl-tab");
    shown(&app, cx, 2);
    app.opened(
        ThreadId(2),
        Transcript {
            live: Live {
                asks: vec![OpenAsk {
                    id: AskId(1),
                    ask: Ask::Approval {
                        title: "Run tests".into(),
                        subject: "cargo test".into(),
                        reason: String::new(),
                    },
                }],
                ..Default::default()
            },
            ..Default::default()
        },
        cx,
    );
    focused(cx, context::CARD);

    // Ctrl+Tab from the ask card skips to Question (3), then Unread Done (4), Unread Background (5),
    // Failed (6), and wraps back to Approval (2) without visiting Working (1), Idle seen (7) or Closed (8).
    for expected in [3, 4, 5, 6, 2] {
        key(cx, "ctrl-tab");
        shown(&app, cx, expected);
    }

    // Ctrl+Shift+Tab walks backward through the same priority order.
    for expected in [6, 5, 4, 3, 2] {
        key(cx, "ctrl-shift-tab");
        shown(&app, cx, expected);
    }

    // Resolve all attention threads except Failed (6), then stand on 6:
    // with no OTHER attention thread, Ctrl+Tab falls back to normal tabs in project 1.
    for (id, proj, returned) in [(2, 2, 700), (3, 1, 600), (4, 3, 500), (5, 2, 400)] {
        let mut t = thread(id);
        t.project = ProjectId(proj);
        t.state = State::Working;
        t.unseen = false;
        t.returned = returned;
        app.push(ServerMsg::Thread(t), cx);
    }
    key(cx, "ctrl-tab");
    shown(&app, cx, 6);
    // Project 1 tabs are [1, 3, 6, 7]; fallback from 6 advances to 7.
    key(cx, "ctrl-tab");
    shown(&app, cx, 7);
    // From 7, thread 6 still needs attention, so Ctrl+Tab returns to 6.
    key(cx, "ctrl-tab");
    shown(&app, cx, 6);

    // Resolve 6 as well: now nothing needs attention, so Ctrl+Tab falls back cleanly to tabs.
    let mut t6 = thread(6);
    t6.project = ProjectId(1);
    t6.state = State::Idle;
    t6.unseen = false;
    t6.returned = 300;
    app.push(ServerMsg::Thread(t6), cx);
    key(cx, "ctrl-tab");
    shown(&app, cx, 7);
    key(cx, "ctrl-tab");
    shown(&app, cx, 1);
}

#[gpui::test]
fn smart_ctrl_tab_ready_prioritizes_urgent_handles_seen_and_skips_working(cx: &mut TestAppContext) {
    let mut data = snapshot(6);
    // 1: Unread Done (t=500), 2: Unread Done (t=450), 3: Idle seen (t=300),
    // 4: Idle seen (t=200), 5: Working (t=600), 6: Closed (t=700).
    let setup_rows = [
        (1, 1, State::Idle, true, 500, None),
        (2, 2, State::Idle, true, 450, None),
        (3, 1, State::Idle, false, 300, None),
        (4, 2, State::Idle, false, 200, None),
        (5, 1, State::Working, false, 600, None),
        (6, 1, State::Idle, false, 700, Some(1)),
    ];
    for (i, &(id, proj, state, unseen, returned, closed)) in setup_rows.iter().enumerate() {
        let t = &mut data.threads[i];
        assert_eq!(t.id, ThreadId(id));
        t.project = ProjectId(proj);
        t.state = state;
        t.unseen = unseen;
        t.returned = returned;
        t.closed = closed;
    }

    let (app, cx) = setup(cx, data);
    // Choose "Ready for action" from Settings > Shortcuts.
    key(cx, "ctrl-,");
    click_on(cx, "section Shortcuts");
    click_on(cx, "tab switch Ready for action false");
    key(cx, "escape");

    // Start on Working thread 5.
    shown(&app, cx, 5);

    // Ctrl+Tab jumps to newest unread thread 1.
    key(cx, "ctrl-tab");
    shown(&app, cx, 1);

    // User finishes reading thread 1 so unseen clears (tier 1 -> tier 2):
    // Ctrl+Tab jumps straight to the remaining unread thread 2, not idle thread 3.
    let mut t1 = thread(1);
    t1.project = ProjectId(1);
    t1.state = State::Idle;
    t1.unseen = false;
    t1.returned = 500;
    app.push(ServerMsg::Thread(t1), cx);
    key(cx, "ctrl-tab");
    shown(&app, cx, 2);

    // User finishes reading thread 2 as well: now all ready threads are tier 2 [1, 2, 3, 4],
    // so Ctrl+Tab continues cleanly to 3 -> 4 -> 1 (skipping Working 5 and Closed 6).
    let mut t2 = thread(2);
    t2.project = ProjectId(2);
    t2.state = State::Idle;
    t2.unseen = false;
    t2.returned = 450;
    app.push(ServerMsg::Thread(t2), cx);
    for expected in [3, 4, 1] {
        key(cx, "ctrl-tab");
        shown(&app, cx, expected);
    }

    // Ctrl+Shift+Tab walks backward cleanly without visiting Working 5 or Closed 6.
    for expected in [4, 3, 2, 1] {
        key(cx, "ctrl-shift-tab");
        shown(&app, cx, expected);
    }

    // While sitting on clicked idle thread 3, thread 5 asks for Approval:
    // Ctrl+Tab jumps straight to 5, and skipping 5 cycles cleanly without ping-ponging.
    click_on(cx, "row 3");
    shown(&app, cx, 3);
    let mut t5 = thread(5);
    t5.project = ProjectId(1);
    t5.state = State::Approval;
    t5.returned = 800;
    app.push(ServerMsg::Thread(t5), cx);
    key(cx, "ctrl-tab");
    shown(&app, cx, 5);
    for expected in [1, 2, 3, 4, 5] {
        key(cx, "ctrl-tab");
        shown(&app, cx, expected);
    }

    // If all other threads are Working, Ready falls back to normal next thread.
    for (id, proj, returned) in [(1, 1, 500), (2, 2, 450), (3, 1, 300), (4, 2, 200)] {
        let mut t = thread(id);
        t.project = ProjectId(proj);
        t.state = State::Working;
        t.returned = returned;
        app.push(ServerMsg::Thread(t), cx);
    }
    key(cx, "ctrl-tab");
    assert_ne!(app.showing(cx), Some(Showing::Thread(ThreadId(5))));
}

#[gpui::test]
fn smart_ctrl_tab_scales_to_thousands_of_threads(cx: &mut TestAppContext) {
    let mut data = snapshot(5000);
    data.projects = (1..=500)
        .map(|id| project(id, &format!("repo{id}")))
        .collect();
    for t in &mut data.threads {
        t.project = ProjectId((t.id.0 - 1) / 10 + 1);
        t.state = State::Working;
    }
    data.threads[3204].state = State::Approval;
    data.threads[1224].state = State::Idle;
    data.threads[1224].unseen = true;

    let (app, cx) = setup(cx, data);
    key(cx, BOTH);
    cx.dispatch_action(keys::FoldAll(true));
    cx.run_until_parked();
    key(cx, "ctrl-,");
    click_on(cx, "section Layout");
    click_on(cx, "tab switch Needs attention false");
    key(cx, "escape");

    // Thread 3205 (Approval) is opened first because order() sorts needs_you() to the top,
    // so Ctrl+Tab cycles to 1225 (unread) and back to 3205 across folded projects.
    shown(&app, cx, 3205);
    key(cx, "ctrl-tab");
    shown(&app, cx, 1225);
    key(cx, "ctrl-tab");
    shown(&app, cx, 3205);
}
