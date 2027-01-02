use super::layout::*;
use super::*;
use crate::shell::view::{Layout, View};
use bc_proto::Activity;
use gpui::{Pixels, Point, ScrollDelta, ScrollWheelEvent};
use std::fs;

fn over(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn grab(cx: &mut VisualTestContext, name: &'static str) -> Point<Pixels> {
    refresh(cx);
    let at = bounds(cx, name).center();
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let at = at + point(px(4.), px(0.));
    over(cx, at);
    at
}

fn release(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    refresh(cx);
    for name in ["held", "drop line", "tab drop line"] {
        assert!(cx.debug_bounds(name).is_none(), "{name}");
    }
}

/// To the first or the last pixels of another one.
fn drag(cx: &mut VisualTestContext, name: &'static str, to: &'static str, after: bool) {
    grab(cx, name);
    let to = bounds(cx, to);
    let at = if after {
        to.bottom_right() - point(px(9.), px(9.))
    } else {
        to.origin + point(px(9.), px(9.))
    };
    over(cx, at);
    bounds(cx, "held");
    release(cx, at);
}

fn layout(app: &Fixture, cx: &VisualTestContext) -> Layout {
    let layout = |s: &Shell, cx: &App| s.threads.read(cx).layout.as_ref().clone();
    app.shell.read_with(cx, layout)
}

fn stack(app: &Fixture, cx: &VisualTestContext, project: i64) -> Vec<i64> {
    let rows = rows(app, cx)
        .into_iter()
        .skip_while(|&row| row != p(project));
    rows.skip(1)
        .map_while(|row| row.thread().map(|id| id.0))
        .collect()
}

fn wheel(cx: &mut VisualTestContext, position: Point<Pixels>, x: f32, y: f32) {
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(x), px(y))),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_tabs_and_the_stack_have_the_order_that_the_person_gives_either(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, BOTH);
    assert_eq!(tabs(&app, cx), [1, 3, 5, 7]);

    grab(cx, "thread tab 7");
    let first = bounds(cx, "thread tab 1");
    let at = first.origin + point(px(9.), px(9.));
    over(cx, at);
    let line = bounds(cx, "tab drop line");
    assert!((line.left() - first.left()).abs() <= px(1.));
    assert!(cx.debug_bounds("drop line").is_none());
    release(cx, at);
    assert_eq!(tabs(&app, cx), [7, 1, 3, 5]);
    assert_eq!(stack(&app, cx, 2), [7, 1, 3, 5]);
    assert_eq!(stack(&app, cx, 1), [2, 4, 6, 8]);
    shown(&app, cx, 1);
    key(cx, "ctrl-shift-tab");
    shown(&app, cx, 7);

    let mut ask = thread(5);
    ask.state = State::Question;
    app.push(ServerMsg::Thread(ask), cx);
    app.push(ServerMsg::Thread(thread(9)), cx);
    assert_eq!(tabs(&app, cx), [7, 1, 3, 5, 9]);
    assert_eq!(stack(&app, cx, 2), [7, 1, 3, 5, 9]);

    grab(cx, "row 5");
    let first = bounds(cx, "row 7");
    let at = first.origin + point(px(90.), px(9.));
    over(cx, at);
    let line = bounds(cx, "drop line");
    assert!((line.top() - first.top()).abs() <= px(3.));
    assert!(cx.debug_bounds("tab drop line").is_none());
    release(cx, at);
    assert_eq!(tabs(&app, cx), [5, 7, 1, 3, 9]);
    drag(cx, "row 5", "row 3", true);
    assert_eq!(tabs(&app, cx), [7, 1, 3, 5, 9]);

    // Over the threads of another project it stops at the end of its own.
    drag(cx, "row 9", "row 4", false);
    assert_eq!(tabs(&app, cx), [9, 7, 1, 3, 5]);
    assert_eq!(stack(&app, cx, 2), [9, 7, 1, 3, 5]);
    assert_eq!(stack(&app, cx, 1), [2, 4, 6, 8]);
}

#[gpui::test]
fn a_project_goes_with_its_threads_and_a_new_one_comes_last(cx: &mut TestAppContext) {
    let mut data = snapshot(4);
    data.threads[3].project = ProjectId(3);
    let (app, cx) = setup(cx, data);
    key(cx, GROUP);
    assert_eq!(rows(&app, cx), [p(1), t(2), p(3), t(4), p(2), t(1), t(3)]);
    drag(cx, "project 2", "project 1", false);
    assert_eq!(rows(&app, cx), [p(2), t(1), t(3), p(1), t(2), p(3), t(4)]);

    grab(cx, "project 2");
    let last = bounds(cx, "row 4");
    let at = last.center();
    over(cx, at);
    let line = bounds(cx, "drop line");
    assert!((line.top() - last.bottom()).abs() <= px(3.));
    release(cx, at);
    let before = [p(1), t(2), p(3), t(4), p(2), t(1), t(3)];
    assert_eq!(rows(&app, cx), before);

    app.push(ServerMsg::Project(project(4, "another")), cx);
    let mut new = thread(5);
    new.project = ProjectId(4);
    app.push(ServerMsg::Thread(new), cx);
    assert_eq!(rows(&app, cx), [&before[..], &[p(4), t(5)]].concat());
}

#[gpui::test]
fn the_line_stays_at_the_edge_when_the_place_is_out_of_view(cx: &mut TestAppContext) {
    let mut data = snapshot(101);
    data.threads[0].project = ProjectId(1);
    for thread in &mut data.threads[1..] {
        thread.project = ProjectId(2);
    }
    let (app, cx) = setup(cx, data);
    key(cx, GROUP);
    refresh(cx);
    let list = bounds(cx, "threads bar");
    grab(cx, "project 1");
    wheel(cx, list.center(), 0., -3200.);
    over(cx, list.center());
    let line = bounds(cx, "drop line");
    assert_eq!(line.bottom(), list.bottom());
    release(cx, list.center());
    assert_eq!(rows(&app, cx)[0], p(2));
}

#[gpui::test]
fn headings_without_stacks_are_dragged_too(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, TABS);
    assert_eq!(rows(&app, cx), [p(1), p(2)]);
    drag(cx, "project 2", "project 1", false);
    assert_eq!(rows(&app, cx), [p(2), p(1)]);
    drag(cx, "thread tab 1", "thread tab 3", true);
    assert_eq!(tabs(&app, cx), [3, 1]);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_menu_of_a_project_brings_the_automatic_order_back(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(4));
    key(cx, BOTH);
    drag(cx, "row 3", "row 1", false);
    drag(cx, "project 2", "project 1", false);
    assert_eq!(rows(&app, cx), [p(2), t(3), t(1), p(1), t(2), t(4)]);
    // Its threads sort themselves, so there is only the entry for the projects.
    menu(cx, "project 1", "down down down down enter");
    assert_eq!(rows(&app, cx), [p(1), t(2), t(4), p(2), t(3), t(1)]);
    assert_eq!(tabs(&app, cx), [3, 1]);
    menu(cx, "project 2", "down down down down enter");
    assert_eq!(rows(&app, cx), [p(1), t(2), t(4), p(2), t(1), t(3)]);
    assert_eq!(tabs(&app, cx), [1, 3]);
    menu(cx, "project 2", "down down down down enter");
    bounds(cx, "layout");
}

#[gpui::test]
fn a_click_that_shakes_is_a_click_and_a_drop_elsewhere_is_nothing(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, BOTH);
    for (name, id) in [("thread tab 5", 5), ("row 3", 3)] {
        let at = grab(cx, name);
        bounds(cx, "held");
        release(cx, at);
        shown(&app, cx, id);
    }
    let at = grab(cx, "project 1");
    release(cx, at);
    assert_eq!(rows(&app, cx).len(), 6);
    let at = grab(cx, "project 1");
    release(cx, at);
    assert_eq!(rows(&app, cx).len(), 10);

    grab(cx, "thread tab 7");
    let away = point(px(700.), px(400.));
    over(cx, away);
    bounds(cx, "held");
    assert!(cx.debug_bounds("tab drop line").is_none());
    release(cx, away);
    assert_eq!(tabs(&app, cx), [1, 3, 5, 7]);
    shown(&app, cx, 3);
    let layout = layout(&app, cx);
    assert!(layout.threads.is_empty() && layout.projects.is_empty());
}

#[gpui::test]
fn escape_lets_go_and_stops_no_turn(cx: &mut TestAppContext) {
    let (app, cx) = finding::open(cx, 1200., Activity::Working);
    key(cx, BOTH);
    let before = rows(&app, cx);
    let tab = bounds(cx, "thread tab 1");
    for name in ["thread tab 1", "row 1", "project 2"] {
        key(cx, "ctrl-k escape");
        while app.sent.try_recv().is_ok() {}
        grab(cx, name);
        over(cx, tab.bottom_right() + point(px(20.), px(-9.)));
        bounds(cx, "held");
        key(cx, "escape");
        assert!(cx.debug_bounds("held").is_none(), "{name}");
        key(cx, "escape");
        assert!(app.sent.is_empty(), "{name}");
        release(cx, tab.center());
    }
    assert_eq!(rows(&app, cx), before);
    assert_eq!(layout(&app, cx).threads.len(), 0);
    focused(cx, context::COMPOSER);
    key(cx, "left escape");
    assert!(matches!(app.call().1, Call::Stop { .. }));
}

#[gpui::test]
fn a_tab_can_be_dragged_while_a_filter_is_on(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, BOTH);
    key(cx, "ctrl-k n u m b e r space 4");
    assert_eq!(rows(&app, cx), [t(4)]);
    drag(cx, "thread tab 7", "thread tab 1", false);
    assert_eq!(rows(&app, cx), [t(4)]);
    assert_eq!(tabs(&app, cx), [7, 1, 3, 5]);
    key(cx, "ctrl-k escape escape");
    assert_eq!(stack(&app, cx, 2), [7, 1, 3, 5]);
}

#[gpui::test]
fn what_sorts_itself_stays_and_the_button_of_a_tab_is_no_handle(cx: &mut TestAppContext) {
    let mut data = snapshot(9);
    data.threads[8].closed = Some(1);
    let (app, cx) = setup(cx, data);
    let stays = |cx: &mut VisualTestContext, name| {
        let at = grab(cx, name);
        over(cx, at + point(px(0.), px(120.)));
        assert!(cx.debug_bounds("held").is_none(), "{name}");
        release(cx, at + point(px(0.), px(120.)));
    };
    stays(cx, "row 3");
    key(cx, BOTH);
    stays(cx, "close tab 1");
    key(cx, "ctrl-k i s s");
    refresh(cx);
    stays(cx, "row 3");
    key(cx, "ctrl-k escape escape");
    click(cx, 0., 0.);
    let closed = bounds(cx, "closed threads").center();
    cx.simulate_click(closed, Modifiers::none());
    stays(cx, "row 9");
    assert_eq!(tabs(&app, cx), [1, 3, 5, 7]);
}

#[gpui::test]
fn a_thread_that_goes_while_it_is_held_leaves_the_others_alone(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(8));
    key(cx, BOTH);
    let first = bounds(cx, "thread tab 1").origin + point(px(9.), px(9.));
    grab(cx, "thread tab 7");
    over(cx, first);
    let mut closed = thread(7);
    closed.closed = Some(1);
    app.push(ServerMsg::Thread(closed), cx);
    release(cx, first);
    assert_eq!(tabs(&app, cx), [1, 3, 5]);
    assert_eq!(stack(&app, cx, 2), [1, 3, 5]);
}

#[gpui::test]
fn thousands_of_threads_scroll_while_one_is_held(cx: &mut TestAppContext) {
    let mut data = snapshot(5000);
    for thread in &mut data.threads {
        thread.project = ProjectId(1);
    }
    let (app, cx) = setup(cx, data);
    key(cx, BOTH);

    let view = bounds(cx, "tab viewport");
    let right = point(view.right() - px(6.), view.center().y);
    grab(cx, "thread tab 1");
    over(cx, right);
    let thumb = bounds(cx, "tab scroll").left();
    for i in 0..40 {
        over(cx, right + point(px((i % 2) as f32), px(0.)));
    }
    assert!(bounds(cx, "tab scroll").left() >= thumb);
    assert!(cx.debug_bounds("thread tab 2").is_none());
    wheel(cx, right, -9e6, 0.);
    bounds(cx, "thread tab 5000");
    release(cx, right);
    assert_eq!(tabs(&app, cx)[4997..], [4999, 5000, 1]);

    let list = bounds(cx, "threads bar");
    let bottom = point(list.center().x, list.bottom() - px(6.));
    key(cx, "f6 home");
    grab(cx, "row 2");
    over(cx, bottom);
    for i in 0..40 {
        over(cx, bottom + point(px((i % 2) as f32), px(0.)));
    }
    assert!(cx.debug_bounds("project 1").is_none());
    wheel(cx, bottom, 0., -9e6);
    bounds(cx, "row 1");
    bounds(cx, "drop line");
    release(cx, bottom);
    assert_eq!(tabs(&app, cx)[4997..], [5000, 1, 2]);
    assert_eq!(stack(&app, cx, 1)[..2], [3, 4]);
}

#[gpui::test]
fn the_next_window_has_the_order_and_forgets_the_projects_that_went(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("view");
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
    let order = [p(2), t(3), t(1), p(1), t(2), t(4)];
    {
        let (app, cx) = setup(cx, snapshot(4));
        load(&app, cx);
        key(cx, BOTH);
        drag(cx, "row 3", "row 1", false);
        drag(cx, "project 2", "project 1", false);
        assert_eq!(rows(&app, cx), order);
        save(&app, cx);
    }
    let (app, cx) = setup(cx, snapshot(4));
    load(&app, cx);
    assert_eq!(rows(&app, cx), order);
    app.push(ServerMsg::ProjectGone(ProjectId(2)), cx);
    save(&app, cx);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["layout"]["projects"], serde_json::json!([1]));
    assert_eq!(saved["layout"]["threads"], serde_json::json!({}));
}

fn unfold(cx: &mut VisualTestContext, name: &'static str) {
    refresh(cx);
    super::panel::press(cx, name);
    cx.run_until_parked();
}

#[gpui::test]
fn a_thread_goes_with_those_that_its_agent_opened(cx: &mut TestAppContext) {
    let mut data = snapshot(9);
    for (at, by) in [(4, 1), (6, 1)] {
        data.threads[at].opened_by = Some(ThreadId(by));
    }
    let (app, cx) = setup(cx, data);
    key(cx, BOTH);
    unfold(cx, "family 1 Show 2");
    assert_eq!(stack(&app, cx, 2), [1, 5, 7, 3, 9]);

    // Under the last of them, never between them.
    grab(cx, "row 9");
    let end = bounds(cx, "row 7");
    let at = bounds(cx, "row 5").bottom_right() - point(px(9.), px(3.));
    over(cx, at);
    let line = bounds(cx, "drop line");
    assert!((line.top() - end.bottom()).abs() <= px(3.));
    release(cx, at);
    assert_eq!(stack(&app, cx, 2), [1, 5, 7, 9, 3]);

    drag(cx, "row 1", "row 3", true);
    assert_eq!(stack(&app, cx, 2), [9, 3, 1, 5, 7]);
    assert_eq!(tabs(&app, cx), [9, 3, 1, 5, 7]);

    // They have no place of their own to go to.
    for (name, to) in [("row 5", "row 9"), ("thread tab 7", "thread tab 9")] {
        grab(cx, name);
        assert!(cx.debug_bounds("held").is_none());
        let at = bounds(cx, to).center();
        release(cx, at);
        assert_eq!(stack(&app, cx, 2), [9, 3, 1, 5, 7]);
        assert_eq!(tabs(&app, cx), [9, 3, 1, 5, 7]);
    }

    let mut new = thread(11);
    new.opened_by = Some(ThreadId(3));
    app.push(ServerMsg::Thread(new), cx);
    unfold(cx, "family 3 Show 1");
    assert_eq!(stack(&app, cx, 2), [9, 3, 11, 1, 5, 7]);
    assert_eq!(tabs(&app, cx), [9, 3, 11, 1, 5, 7]);
    drag(cx, "thread tab 3", "thread tab 5", false);
    assert_eq!(stack(&app, cx, 2), [9, 1, 5, 7, 3, 11]);
    assert_eq!(tabs(&app, cx), [9, 1, 5, 7, 3, 11]);
}
