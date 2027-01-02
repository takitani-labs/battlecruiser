//! Threads that agents opened, in the sidebar and among the tabs.
use super::layout::*;
use super::*;
use crate::shell::view::View;
use std::sync::Arc;

/// 1 opened 5 and 7, and nobody opened 3. All of them are in project 2.
fn family() -> Snapshot {
    let mut data = snapshot(7);
    data.threads = [1, 2, 3, 5, 7].map(thread).into();
    for at in [3, 4] {
        data.threads[at].opened_by = Some(ThreadId(1));
    }
    data
}

fn opened(id: i64, by: i64) -> Thread {
    Thread {
        opened_by: Some(ThreadId(by)),
        ..thread(id)
    }
}

fn choose(cx: &mut VisualTestContext, name: &'static str) {
    key(cx, "ctrl-,");
    refresh(cx);
    for name in ["section Layout", name] {
        super::panel::press(cx, name);
        cx.run_until_parked();
        refresh(cx);
    }
    key(cx, "escape");
}

const HIDE: &str = "opened Only in Subagents false";
const NEST: &str = "opened Under their thread false";

#[gpui::test]
fn they_stand_under_the_thread_that_opened_them(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    cx.simulate_resize(size(px(1200.), px(900.)));
    press(cx, "family 1 Show 2");
    assert_eq!(rows(&app, cx), [t(1), t(5), t(7), t(2), t(3)]);
    refresh(cx);
    let (above, first, last) = (
        bounds(cx, "row 1"),
        bounds(cx, "nested 5 false"),
        bounds(cx, "nested 7 true"),
    );
    assert_eq!(first.top(), above.bottom());
    assert_eq!(first.bottom(), last.top());
    assert_eq!(first.left(), last.left());
    assert!(bounds(cx, "thread title 5").left() > bounds(cx, "thread title 1").left());
    assert_eq!(
        bounds(cx, "thread title 3").left(),
        bounds(cx, "thread title 1").left()
    );
    assert!(cx.debug_bounds("nested 3 true").is_none());

    key(cx, GROUP);
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(1), t(5), t(7), t(3)]);
    refresh(cx);
    // The line of the project goes by them to its next thread.
    for name in ["branch 1 false", "rail 5", "rail 7", "branch 3 true"] {
        assert_eq!(bounds(cx, name).left(), bounds(cx, "branch 1 false").left());
    }
    assert!(bounds(cx, "nested 5 false").left() > bounds(cx, "rail 5").right());
    key(cx, "ctrl-1 ctrl-tab ctrl-tab");
    shown(&app, cx, 5);

    // Nothing comes after the family any more, so the line ends at its head.
    let mut closed = thread(3);
    closed.closed = Some(1);
    app.push(ServerMsg::Thread(closed), cx);
    refresh(cx);
    bounds(cx, "branch 1 true");
    assert!(cx.debug_bounds("rail 5").is_none());

    key(cx, "ctrl-k i s s");
    refresh(cx);
    assert!(cx.debug_bounds("nested 5 false").is_none());
    assert_eq!(
        bounds(cx, "thread title 5").left(),
        bounds(cx, "thread title 1").left()
    );
}

#[gpui::test]
fn one_that_needs_the_person_brings_its_family_along(cx: &mut TestAppContext) {
    let mut data = snapshot(7);
    data.threads[6].opened_by = Some(ThreadId(5));
    let (app, cx) = setup(cx, data);
    let mut ask = opened(7, 5);
    ask.state = State::Approval;
    assert_eq!(rows(&app, cx), [1, 2, 3, 4, 5, 6].map(t));
    push(&app, cx, ask.clone());
    assert_eq!(rows(&app, cx), [5, 7, 1, 2, 3, 4, 6].map(t));
    push(&app, cx, opened(7, 5));
    press(cx, "family 5 Show 1");
    assert_eq!(rows(&app, cx), [1, 2, 3, 4, 5, 7, 6].map(t));
    push(&app, cx, ask);
    assert_eq!(rows(&app, cx), [5, 7, 1, 2, 3, 4, 6].map(t));
}

#[gpui::test]
fn without_an_open_thread_above_them_they_stand_alone(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    press(cx, "family 1 Show 2");
    let mut above = thread(1);
    above.snoozed = Some(1);
    app.push(ServerMsg::Thread(above.clone()), cx);
    assert_eq!(rows(&app, cx), [2, 3, 5, 7].map(t));
    above.snoozed = None;
    app.push(ServerMsg::Thread(above.clone()), cx);
    assert_eq!(rows(&app, cx), [1, 5, 7, 2, 3].map(t));
    choose(cx, HIDE);
    assert_eq!(rows(&app, cx), [1, 2, 3].map(t));
    // No other row leads to them now.
    above.closed = Some(1);
    app.push(ServerMsg::Thread(above), cx);
    assert_eq!(rows(&app, cx), [2, 3, 5, 7].map(t));
    // The daemon does not say who that was.
    app.push(ServerMsg::Thread(opened(9, 400)), cx);
    assert_eq!(rows(&app, cx), [2, 3, 5, 7, 9].map(t));
}

#[gpui::test]
fn they_can_stay_out_of_the_list_until_one_needs_the_person(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    key(cx, BOTH);
    choose(cx, HIDE);
    let hidden = [p(1), t(2), p(2), t(1), t(3)];
    assert_eq!(rows(&app, cx), hidden);
    assert_eq!(tabs(&app, cx), [1, 3]);

    // What the filter finds is all there is.
    key(cx, "ctrl-k 5 enter");
    shown(&app, cx, 5);
    assert_eq!(rows(&app, cx), [t(5)]);
    refresh(cx);
    bounds(cx, "selected thread 5");
    key(cx, "ctrl-k escape escape");
    assert_eq!(rows(&app, cx), hidden);
    refresh(cx);
    // The row that leads to it stands for it, and it has a tab while it shows.
    bounds(cx, "selected thread 1");
    assert_eq!(tabs(&app, cx), [1, 3, 5]);
    super::panel::press(cx, "project 2");
    cx.run_until_parked();
    // The ring of the row that has the focus goes first.
    key(cx, "escape");
    refresh(cx);
    bounds(cx, "selected project 2");
    super::panel::press(cx, "project 2");
    cx.run_until_parked();

    let mut ask = opened(7, 1);
    ask.state = State::Question;
    app.push(ServerMsg::Thread(ask), cx);
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(1), t(7), t(3)]);
    key(cx, "ctrl-j");
    shown(&app, cx, 7);
    app.push(ServerMsg::Thread(opened(7, 1)), cx);
    assert_eq!(rows(&app, cx), hidden);
    refresh(cx);
    bounds(cx, "selected thread 1");

    choose(cx, NEST);
    assert_eq!(rows(&app, cx), hidden);
    press(cx, "family 1 Show 2");
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(1), t(5), t(7), t(3)]);
}

fn push(app: &Fixture, cx: &mut VisualTestContext, thread: Thread) {
    app.push(ServerMsg::Thread(thread), cx);
    refresh(cx);
}

fn press(cx: &mut VisualTestContext, name: &'static str) {
    refresh(cx);
    super::panel::press(cx, name);
    cx.run_until_parked();
    refresh(cx);
}

#[gpui::test]
fn a_button_folds_them_into_the_thread_that_opened_them(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    key(cx, "ctrl-3");
    shown(&app, cx, 3);
    assert_eq!(rows(&app, cx), [1, 2, 3].map(t));
    press(cx, "family 1 Show 2");
    assert_eq!(rows(&app, cx), [1, 5, 7, 2, 3].map(t));
    key(cx, "ctrl-3");
    shown(&app, cx, 7);
    press(cx, "family 1 Hide 2");
    assert_eq!(rows(&app, cx), [1, 2, 3].map(t));
    // The button opens no thread. The row above stands for the one that shows.
    shown(&app, cx, 7);
    bounds(cx, "selected thread 1");
    assert!(cx.debug_bounds("family 3 Hide 0").is_none());
    key(cx, "ctrl-tab");
    shown(&app, cx, 2);

    // One that needs the person comes back, and is the last one there.
    let mut ask = opened(5, 1);
    ask.state = State::Approval;
    push(&app, cx, ask);
    assert_eq!(rows(&app, cx), [1, 5, 2, 3].map(t));
    bounds(cx, "nested 5 true");
    bounds(cx, "family 1 Show 2");
    push(&app, cx, opened(5, 1));
    push(&app, cx, opened(9, 1));
    assert_eq!(rows(&app, cx), [1, 2, 3].map(t));

    key(cx, "ctrl-k 7");
    assert_eq!(rows(&app, cx), [t(7)]);
    key(cx, "ctrl-k escape escape");
    press(cx, "family 1 Show 3");
    assert_eq!(rows(&app, cx), [1, 5, 7, 9, 2, 3].map(t));

    // Without a row below it there is nothing to fold.
    for id in [5, 7, 9] {
        let mut closed = opened(id, 1);
        closed.closed = Some(1);
        push(&app, cx, closed);
    }
    for name in ["family 1 Hide 1", "family 1 Hide 0"] {
        assert!(cx.debug_bounds(name).is_none());
    }
    push(&app, cx, opened(5, 1));
    bounds(cx, "family 1 Hide 1");
    choose(cx, HIDE);
    refresh(cx);
    assert_eq!(rows(&app, cx), [1, 2, 3].map(t));
    assert!(cx.debug_bounds("family 1 Hide 1").is_none());
}

#[gpui::test]
fn a_folded_family_keeps_its_tabs_and_its_place(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    cx.simulate_resize(size(px(1200.), px(900.)));
    key(cx, BOTH);
    refresh(cx);
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(1), t(3)]);
    assert_eq!(tabs(&app, cx), [1, 3, 5, 7]);
    bounds(cx, "branch 1 false");
    bounds(cx, "branch 3 true");

    // The line for what is held counts only the rows that are there.
    let from = bounds(cx, "row 1").center();
    let to = bounds(cx, "row 3");
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for at in [
        from + point(px(4.), px(0.)),
        to.bottom_right() - point(px(9.), px(9.)),
    ] {
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }
    refresh(cx);
    let line = bounds(cx, "drop line");
    assert!((line.top() - to.bottom()).abs() <= px(3.));
    let at = to.bottom_right() - point(px(9.), px(9.));
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(3), t(1)]);
    assert_eq!(tabs(&app, cx), [3, 1, 5, 7]);
    press(cx, "family 1 Show 2");
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(3), t(1), t(5), t(7)]);
}

#[gpui::test]
fn closing_goes_past_what_is_folded(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    key(cx, GROUP);
    let beside = |id: i64, cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, cx| s.threads.read(cx).beside(t(id), cx))
    };
    assert_eq!(beside(3, cx), Some(ThreadId(1)));
    assert_eq!(beside(7, cx), Some(ThreadId(1)));
    press(cx, "family 1 Show 2");
    assert_eq!(beside(3, cx), Some(ThreadId(7)));
}

#[gpui::test]
fn the_next_window_keeps_them_unfolded(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    let load = |app: &Fixture, cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            app.shell
                .update(cx, |s, cx| s.go_on(View::read(&path), path.clone(), w, cx))
        });
        cx.run_until_parked();
    };
    let saved = || {
        let view: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        view["layout"]["unfolded_families"].clone()
    };
    {
        let (app, cx) = setup(cx, family());
        load(&app, cx);
        press(cx, "family 1 Show 2");
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved(), serde_json::json!([1]));
    }
    {
        let (app, cx) = setup(cx, family());
        load(&app, cx);
        assert_eq!(rows(&app, cx), [1, 5, 7, 2, 3].map(t));
    }
    // The daemon has none of that number any more.
    let (app, cx) = setup(cx, snapshot(0));
    load(&app, cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(saved(), serde_json::json!([]));
}

#[gpui::test]
fn the_choice_is_kept_and_an_unknown_one_nests(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    let load = |app: &Fixture, cx: &mut VisualTestContext| {
        cx.update(|w, cx| {
            app.shell
                .update(cx, |s, cx| s.go_on(View::read(&path), path.clone(), w, cx))
        });
        cx.run_until_parked();
    };
    let (app, cx) = setup(cx, family());
    load(&app, cx);
    choose(cx, HIDE);
    for (view, expected) in [
        (None, vec![1, 2, 3]),
        (
            Some(r#"{"layout":{"opened":"later","unfolded_families":[1]}}"#),
            vec![1, 5, 7, 2, 3],
        ),
        (
            Some(r#"{"layout":{"unfolded_families":[1]}}"#),
            vec![1, 5, 7, 2, 3],
        ),
    ] {
        if let Some(view) = view {
            std::fs::write(&path, view).unwrap();
        }
        load(&app, cx);
        let expected: Vec<_> = expected.into_iter().map(t).collect();
        assert_eq!(rows(&app, cx), expected);
    }
}

#[gpui::test]
fn the_choice_goes_with_the_features(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
    press(cx, "family 1 Show 2");
    choose(cx, HIDE);
    let hidden = [1, 2, 3].map(t);
    assert_eq!(rows(&app, cx), hidden);
    key(cx, "ctrl-,");
    refresh(cx);
    super::panel::press(cx, "section Layout");
    cx.run_until_parked();
    // Without the Subagents tab the sidebar is the only list that has them.
    for (off, expected) in [
        (Feature::Agents, hidden.to_vec()),
        (Feature::Subagents, [1, 5, 7, 2, 3].map(t).to_vec()),
    ] {
        app.push(ServerMsg::Off([off].into()), cx);
        assert_eq!(rows(&app, cx), expected);
        refresh(cx);
        bounds(cx, "layout");
        assert!(cx.debug_bounds("opened Only in Subagents true").is_none());
    }
    app.push(ServerMsg::Off([].into()), cx);
    assert_eq!(rows(&app, cx), hidden);
    refresh(cx);
    bounds(cx, "opened Only in Subagents true");
}

#[gpui::test]
fn thousands_of_them_stay_with_their_own_thread(cx: &mut TestAppContext) {
    let mut data = snapshot(6000);
    for thread in &mut data.threads[2000..] {
        // Of the same project, two for each.
        thread.opened_by = Some(ThreadId((thread.id.0 - 1) % 2000 + 1));
    }
    let (app, cx) = setup(cx, data);
    let threads = |cx: &VisualTestContext| -> Vec<_> {
        let rows = rows(&app, cx);
        rows.iter().filter_map(|row| row.thread()).collect()
    };
    assert_eq!(threads(cx).len(), 2000);
    app.shell.update(cx, |s, cx| {
        s.threads.update(cx, |list, cx| {
            Arc::make_mut(&mut list.layout).unfolded_families = (1..=2000).map(ThreadId).collect();
            list.sync("", cx);
        })
    });
    for grouped in [false, true] {
        if grouped {
            key(cx, GROUP);
        }
        let threads = threads(cx);
        assert_eq!(threads.len(), 6000);
        for family in threads.chunks(3) {
            let head = family[0].0;
            assert!(head <= 2000);
            assert_eq!(family, [head, head + 2000, head + 4000].map(ThreadId));
        }
    }
}
