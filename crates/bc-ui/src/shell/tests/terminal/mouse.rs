use super::*;
use gpui::{InputEvent as _, MouseDownEvent, MouseMoveEvent, MouseUpEvent};

fn drag(app: &Fixture, cx: &mut VisualTestContext, from: (f32, f32), to: (f32, f32)) {
    let (from, to) = (cell(app, cx, from.0, from.1), cell(app, cx, to.0, to.1));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
}

fn release(app: &Fixture, cx: &mut VisualTestContext) {
    let at = cell(app, cx, 0., 0.);
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

pub(super) fn clicks(
    app: &Fixture,
    cx: &mut VisualTestContext,
    column: f32,
    row: f32,
    times: usize,
) {
    let position = cell(app, cx, column, row);
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: times,
        ..Default::default()
    });
    release(app, cx);
}

#[gpui::test]
fn a_drag_selects_and_the_key_copies(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 0);
    host.lines = vec![
        row("make all", false),
        row("cc -o src/ma", false),
        row("in.o  ", true),
        row("done", false),
    ];
    host.serve(&app, cx);
    drag(&app, cx, (5., 0.), (3.6, 3.));
    release(&app, cx);
    // What comes below leaves it as it is.
    host.print(&["more"], &app, cx);
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "all\ncc -o src/main.o\ndone");
    assert_eq!(host.serve(&app, cx), [], "none of it is for the program");
    clicks(&app, cx, 1., 2., 2);
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "src/main.o");
    clicks(&app, cx, 1., 2., 3);
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "cc -o src/main.o");
}

#[gpui::test]
fn a_selection_stays_on_its_cells_until_its_lines_are_gone(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 100);
    let selects = |cx: &VisualTestContext| {
        let view = app.terminal(cx);
        view.read_with(cx, |view, _| view.has_selection())
    };
    let copied = |cx: &mut VisualTestContext| {
        key(cx, "ctrl-shift-c");
        app.copied(cx).unwrap()
    };
    let at = host.lines.len() - usize::from(host.size.rows);
    // As `top` does, also while the button is down.
    drag(&app, cx, (0., 1.), (3., 1.));
    for i in 0..=20 {
        host.lines[at + 1] = row(&format!("load {i:02}"), false);
        host.serve(&app, cx);
    }
    let to = cell(&app, cx, 6.6, 1.);
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    release(&app, cx);
    assert_eq!(copied(cx), "load 20");
    host.lines[at + 1] = row("load 21", false);
    host.serve(&app, cx);
    assert_eq!(copied(cx), "load 21");
    // It moves up with its line, out of sight.
    let more: Vec<_> = (0..200).map(|i| format!("more {i}")).collect();
    let more: Vec<_> = more.iter().map(String::as_str).collect();
    host.print(&more, &app, cx);
    key(cx, "ctrl-shift-c");
    host.serve(&app, cx);
    assert_eq!(app.copied(cx).unwrap(), "load 21");
    host.oldest = at as u64 + 1;
    host.print(&["one"], &app, cx);
    assert!(selects(cx));
    host.oldest += 1;
    host.print(&["two"], &app, cx);
    assert!(!selects(cx));
    // A program that covers the lines is not what was selected.
    clicks(&app, cx, 1., 0., 2);
    host.alternate = true;
    host.serve(&app, cx);
    assert!(!selects(cx));
}

#[gpui::test]
fn without_a_selection_nothing_is_copied(cx: &mut TestAppContext) {
    let (app, _host, cx) = running(cx, 9);
    cx.write_to_clipboard(ClipboardItem::new_string("precious".into()));
    clicks(&app, cx, 1., 0., 1);
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "precious");
    assert_eq!(app.sees(cx).1, "Nothing is selected.");
    clicks(&app, cx, 1., 0., 3);
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "line 0");
    assert_eq!(app.sees(cx).1, "");
}

#[gpui::test]
fn a_drag_between_two_frames_is_not_lost(cx: &mut TestAppContext) {
    let (app, _host, cx) = running(cx, 9);
    let [from, to, after] = [0., 6., 9.].map(|column| cell(&app, cx, column, 0.));
    let button = MouseButton::Left;
    let to_there = |position| MouseMoveEvent {
        position,
        ..Default::default()
    };
    let (down, up) = (
        MouseDownEvent {
            position: from,
            button,
            click_count: 1,
            ..Default::default()
        },
        MouseUpEvent {
            position: to,
            button,
            ..Default::default()
        },
    );
    cx.update(|window, cx| {
        window.dispatch_event(down.to_platform_input(), cx);
        window.dispatch_event(to_there(to).to_platform_input(), cx);
        window.dispatch_event(up.to_platform_input(), cx);
        window.dispatch_event(to_there(after).to_platform_input(), cx);
    });
    key(cx, "ctrl-shift-c");
    assert_eq!(app.copied(cx).unwrap(), "line 0");
}

#[gpui::test]
fn a_selection_goes_on_over_the_edge_into_the_scrollback(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 5000);
    let end = app.sees(cx).0;
    drag(&app, cx, (0., 2.), (0., -10.));
    // The pointer rests above, and it goes on.
    while app.sees(cx).0 > 1000 {
        cx.executor().advance_clock(Duration::from_millis(50));
        host.serve(&app, cx);
    }
    // Back inside it stops.
    let first = app.sees(cx).0;
    let inside = cell(&app, cx, 0.6, 3.);
    cx.simulate_mouse_move(inside, MouseButton::Left, Modifiers::none());
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(app.sees(cx).0, first);
    release(&app, cx);
    host.print(&["more", "and more"], &app, cx);
    key(cx, "ctrl-shift-c");
    let asked = host.serve(&app, cx);
    let pieces = asked
        .iter()
        .filter(|call| matches!(call, proto::Call::Lines { .. }))
        .count();
    assert!(pieces >= 7, "{pieces}");
    let expected: Vec<_> = (first + 3..end + 2)
        .map(|line| format!("line {line}"))
        .collect();
    let copied = app.copied(cx).unwrap();
    // It began within the first letter of one line, and before the first letter of the other.
    assert_eq!(
        copied.split_once('\n').unwrap().1,
        expected[1..].join("\n") + "\n"
    );
}

#[gpui::test]
fn what_is_gone_meanwhile_is_said(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 5000);
    drag(&app, cx, (0., 2.), (0., -100.));
    while app.sees(cx).0 > 10 {
        cx.executor().advance_clock(Duration::from_millis(50));
        host.serve(&app, cx);
    }
    release(&app, cx);
    let first = app.sees(cx).0;
    // The daemon dropped them, and its update is on the way.
    host.oldest = 1000;
    host.next = None;
    key(cx, "ctrl-shift-c");
    host.serve(&app, cx);
    assert!(app.copied(cx).unwrap().starts_with("line 1000\n"));
    let gone = crate::format::counted(1000 - first, "line");
    assert_eq!(
        app.sees(cx).1,
        format!("Copied without {gone} that the shell no longer has.")
    );
}

#[gpui::test]
fn the_wheel_takes_a_selection_along(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 300);
    let end = app.sees(cx).0;
    drag(&app, cx, (0., 5.), (0., 4.));
    let position = cell(&app, cx, 0., 4.);
    let delta = ScrollDelta::Pixels(point(px(0.), px(code_line() * 50.)));
    cx.simulate_event(ScrollWheelEvent {
        position,
        delta,
        ..Default::default()
    });
    host.serve(&app, cx);
    release(&app, cx);
    key(cx, "ctrl-shift-c");
    let copied = app.copied(cx).unwrap();
    assert_eq!(copied.lines().count(), 51);
    assert!(
        copied.ends_with(&format!("\nline {}\n", end + 4)),
        "{copied}"
    );
}
