//! Threads that agents opened, in the sidebar and among the tabs.
use super::layout::*;
use super::*;
use crate::shell::view::View;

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
    assert_eq!(rows(&app, cx), [1, 2, 3, 4, 5, 7, 6].map(t));
    let mut ask = opened(7, 5);
    ask.state = State::Approval;
    app.push(ServerMsg::Thread(ask), cx);
    assert_eq!(rows(&app, cx), [5, 7, 1, 2, 3, 4, 6].map(t));
}

#[gpui::test]
fn without_an_open_thread_above_them_they_stand_alone(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, family());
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
    assert_eq!(rows(&app, cx), [p(1), t(2), p(2), t(1), t(5), t(7), t(3)]);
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
            Some(r#"{"layout":{"opened":"later"}}"#),
            vec![1, 5, 7, 2, 3],
        ),
        (Some(r#"{"layout":{}}"#), vec![1, 5, 7, 2, 3]),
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
    for grouped in [false, true] {
        if grouped {
            key(cx, GROUP);
        }
        let rows = rows(&app, cx);
        let threads: Vec<_> = rows.iter().filter_map(|row| row.thread()).collect();
        assert_eq!(threads.len(), 6000);
        for family in threads.chunks(3) {
            let head = family[0].0;
            assert!(head <= 2000);
            assert_eq!(family, [head, head + 2000, head + 4000].map(ThreadId));
        }
    }
}
