//! The diff of a file.

use super::*;

#[gpui::test]
fn text_can_be_selected_and_copied(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("src/a.rs"), changed("src/b.rs")]);
    let copied = |cx: &mut VisualTestContext| {
        key(cx, "ctrl-c");
        cx.read_from_clipboard().and_then(|item| item.text())
    };
    key(cx, "down");
    assert_eq!(copied(cx).unwrap(), "src/b.rs");
    key(cx, "enter");
    let text = "@@ -1,2 +1,2 @@\n fn maçã() {\n-    old(one)\n+    new(one)\n }\n";
    app.reply(app.asks_for("src/b.rs"), diff(text), cx);
    assert_eq!(copied(cx).unwrap(), text);
    let lines = app.lines(cx);
    let place = |row, at, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| lines.read(cx).place(row, at, window, cx))
    };
    let drag = |from, to, cx: &mut VisualTestContext| {
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    };
    // Backwards and forwards, over the end of a line.
    let (from, to) = (place(1, 6, cx), place(2, 8, cx));
    for (from, to) in [(from, to), (to, from)] {
        drag(from, to, cx);
        assert_eq!(copied(cx).unwrap(), "çã() {\n-    old");
    }
    let old = place(2, 6, cx);
    cx.simulate_event(gpui::MouseDownEvent {
        position: old,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    assert_eq!(copied(cx).unwrap(), "old");
    // The first press takes back the selection, the second one leaves the file.
    key(cx, "escape");
    assert_eq!(copied(cx).unwrap(), text);
    key(cx, "escape");
    assert_eq!(app.see(cx, Changes::open), None);
}

#[gpui::test]
fn a_selection_outlives_an_answer_that_brings_nothing_new(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    let text = numbered(1..9);
    app.reply(app.asks_for("a"), diff(&text), cx);
    let lines = app.lines(cx);
    let at = cx.update(|window, cx| lines.read(cx).place(3, 2, window, cx));
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    let selected = |cx: &mut VisualTestContext| lines.read_with(cx, |diff, _| diff.selection());
    assert_eq!(selected(cx).unwrap(), "line");
    app.turn(Some(Outcome::Completed), cx);
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    app.reply(app.asks_for("a"), diff(&text), cx);
    assert_eq!(selected(cx).unwrap(), "line");
}

#[gpui::test]
fn long_lines_go_aside_as_far_as_they_reach(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a"), changed("b")]);
    key(cx, "enter");
    let text = format!("@@ -1 +1 @@\n+{}\n+short\n", "word ".repeat(100_000));
    app.reply(app.asks_for("a"), diff(&text), cx);
    let left =
        |app: &Fixture, cx: &VisualTestContext| app.lines(cx).read_with(cx, |diff, _| diff.left());
    key(cx, "shift-left");
    assert_eq!(left(&app, cx), px(0.));
    key(cx, "shift-right shift-right");
    assert_eq!(left(&app, cx), px(2. * 8. * crate::theme::code_advance()));
    key(cx, "shift-left");
    assert_eq!(left(&app, cx), px(8. * crate::theme::code_advance()));
    // Without the long line nothing is left there to see.
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a"), changed("b")]), cx);
    app.reply(app.asks_for("a"), diff("@@ -1 +1 @@\n+short\n"), cx);
    assert_eq!(left(&app, cx), px(0.));
    key(cx, "right");
    app.reply(app.asks_for("b"), diff("@@ -1 +1 @@\n+short\n"), cx);
    key(cx, "shift-right");
    assert_eq!(left(&app, cx), px(0.));
}

#[gpui::test]
fn dragging_the_scroll_bar_selects_nothing(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    app.reply(app.asks_for("a"), diff(&numbered(1..2000)), cx);
    let panel = cx.debug_bounds("panel").unwrap();
    let from = point(panel.right() - px(6.), panel.top() + px(140.));
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for by in [100., 200.] {
        let to = from + point(px(0.), px(by));
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    }
    let lines = app.lines(cx);
    assert_eq!(lines.read_with(cx, |diff, _| diff.selection()), None);
    let top: (_, _, Pixels) = lines.read_with(cx, |diff, _| diff.top());
    assert!(top.0.unwrap() > 10, "{top:?}");
}

#[gpui::test]
fn two_fingers_that_go_down_do_not_go_aside(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    let text = format!("{}+{}\n", numbered(1..500), "word ".repeat(1000));
    app.reply(app.asks_for("a"), diff(&text), cx);
    let lines = app.lines(cx);
    let position = cx.update(|window, cx| lines.read(cx).place(5, 1, window, cx));
    let mut turn = |x: f32, y: f32| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(x), px(y))),
            ..Default::default()
        });
        lines.read_with(cx, |diff, _| (diff.left(), diff.top().0.unwrap()))
    };
    let (left, top) = turn(-3., -180.);
    assert_eq!(left, px(0.));
    assert!(top > 5, "{top}");
    assert_eq!(turn(-40., -3.), (px(40.), top));
}

#[gpui::test]
fn a_hidden_diff_does_not_go_on_with_a_drag(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    app.reply(app.asks_for("a"), diff(&numbered(1..5000)), cx);
    let lines = app.lines(cx);
    let top = |cx: &VisualTestContext| lines.read_with(cx, |diff, _| diff.top().0);
    let from = cx.update(|window, cx| lines.read(cx).place(5, 2, window, cx));
    let below = point(from.x, cx.debug_bounds("panel").unwrap().bottom() + px(50.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(below, MouseButton::Left, Modifiers::none());
    wait(cx, Duration::from_millis(100));
    let before = top(cx);
    assert!(before.unwrap() > 5, "{before:?}");
    key(cx, KEY);
    let before = top(cx);
    wait(cx, Duration::from_secs(1));
    assert_eq!(top(cx), before);
}

#[gpui::test]
fn a_diff_that_is_cut_says_how_much_there_is_now(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    let cut = |total| match diff("@@ -1 +1 @@\n-one\r\n+one\n") {
        Reply::Diff { part, text } => Reply::Diff {
            part: Part { total, ..part },
            text,
        },
        _ => panic!(),
    };
    app.reply(app.asks_for("a"), cut(9 << 20), cx);
    let says = |app: &Fixture, cx: &VisualTestContext| app.see(cx, Changes::open).unwrap().1;
    assert_eq!(
        says(&app, cx),
        "Cut: the first 23 bytes of 9.0 MB are here."
    );
    let drawn = |cx: &mut VisualTestContext| cx.debug_bounds("next-file").is_some();
    key(cx, "ctrl-r");
    app.reply(app.asks_all(), all(vec![changed("a")]), cx);
    let before = FRAMES.get();
    app.reply(app.asks_for("a"), cut(12 << 20), cx);
    assert_eq!(
        says(&app, cx),
        "Cut: the first 23 bytes of 12.0 MB are here."
    );
    assert!(FRAMES.get() > before && drawn(cx));
}

#[gpui::test]
fn the_ends_of_lines_show_and_are_not_copied(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    let text = "@@ -1,2 +1,2 @@\n same\r\n-one\r\n+one\n";
    app.reply(app.asks_for("a"), diff(text), cx);
    let says = app.see(cx, Changes::open).unwrap().1;
    assert_eq!(says, "Only the ends of its lines have changed.");
    let lines = app.lines(cx);
    cx.update(|window, cx| {
        let text = |row| lines.read(cx).text(row, window, cx);
        assert_eq!([1, 2, 3].map(text), ["same", "one\u{240d}", "one"]);
    });
    let from = cx.update(|window, cx| lines.read(cx).place(2, 1, window, cx));
    let end = from + point(px(300.), px(0.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    let selected = lines.read_with(cx, |diff, _| diff.selection());
    assert_eq!(selected.unwrap(), "one");
    // Beside the end there is nothing to select.
    cx.simulate_mouse_down(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        from + point(px(26.), px(0.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert_eq!(lines.read_with(cx, |diff, _| diff.selection()), None);
}

#[gpui::test]
fn the_lines_have_the_colours_of_the_file_that_is_open(cx: &mut TestAppContext) {
    let path = "src/my module.py";
    let (app, cx) = with(cx, vec![changed(path)]);
    key(cx, "enter");
    let lines = diff("@@ -1 +1 @@\n-def old():\n+def new():\n");
    app.reply(app.asks_for(path), lines, cx);
    for row in [1, 2] {
        let first = app.lines(cx).read_with(cx, |diff, _| diff.tokens(row)[0]);
        assert_eq!(
            (first.range(), first.token),
            (1..4, crate::code::Token::Word)
        );
    }
}

#[gpui::test]
fn shrinking_the_font_keeps_the_end_of_an_open_diff_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = with(cx, vec![changed("a")]);
    key(cx, "enter");
    let text = format!("@@ -1 +1 @@\n+{}END\n", "x".repeat(320));
    app.reply(app.asks_for("a"), diff(&text), cx);
    for _ in 0..46 {
        key(cx, "shift-right");
    }
    let left = |cx: &VisualTestContext| app.lines(cx).read_with(cx, |d, _| d.left());
    let old = left(cx);
    cx.update(|_, cx| {
        crate::theme::set_fonts(
            &mut crate::theme::Fonts {
                size: 11,
                ..Default::default()
            },
            cx,
        );
        cx.refresh_windows();
    });
    cx.run_until_parked();
    let new = left(cx);
    key(cx, "shift-right");
    assert_eq!(
        new,
        left(cx),
        "Offset after shrinking is out of range. Before shrinking: {old:?}"
    );
}
