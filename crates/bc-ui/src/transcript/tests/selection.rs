use super::*;

#[gpui::test]
fn selection_keys_copy_and_reset(cx: &mut TestAppContext) {
    let source = "one **two**\n\n`path with spaces`\n\nthree";
    let (f, cx) = setup(cx, ended(source));
    let pos = |n, offset, cx: &VisualTestContext| {
        f.view
            .read_with(cx, |v, _| v.frame.position(Key::Answer(ITEM, n), offset))
    };
    let a = pos(0, 4, cx);
    let b = pos(2, 3, cx);
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::default());
    f.reset(ended(source), cx);
    let copy = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("ctrl-c");
        cx.read_from_clipboard().unwrap().text().unwrap()
    };
    assert_eq!(copy(cx), "two\npath with spaces\nthr");
    cx.dispatch_action(keys::Back);
    assert_eq!(copy(cx), source);
    for (n, clicks, expected) in [(1, 2, "path with spaces"), (0, 2, "one"), (0, 3, "one two")] {
        let at = pos(n, 1, cx);
        cx.simulate_event(MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count: clicks,
            ..Default::default()
        });
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        assert_eq!(copy(cx), expected);
    }
    cx.dispatch_action(keys::Back);
    cx.dispatch_action(keys::Back);
    assert_eq!(f.events.try_recv().unwrap(), "leave");
}

#[gpui::test]
fn code_scrolls_together_without_scrolling_the_page(cx: &mut TestAppContext) {
    let code = format!("first line\n{}\n", "test ".repeat(100));
    let source = format!("{}\n```\n{code}```", "earlier\n\n".repeat(24));
    let (f, cx) = setup(cx, data(&source));
    let top = f.top(cx);
    let first = Key::Answer(ITEM, 24);
    let at = f
        .view
        .read_with(cx, |v, _| v.frame.position(Key::Answer(ITEM, 25), 3));
    cx.simulate_mouse_move(at, None, Modifiers::default());
    assert_eq!(f.view.read_with(cx, |v, _| v.hovered), Some(first));
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
        delta: ScrollDelta::Pixels(point(px(0.), px(120.))),
        ..Default::default()
    });
    assert_eq!(top, f.top(cx));
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-160.), px(0.))),
        ..Default::default()
    });
    assert_eq!(
        f.view
            .read_with(cx, |v, _| v.horizontal.get(&first).copied()),
        Some(px(160.))
    );
    cx.simulate_keystrokes("end ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
}

#[gpui::test]
fn dragging_past_the_edge_keeps_the_original_anchor(cx: &mut TestAppContext) {
    let source = "start\n\n".to_string() + &"line\n\n".repeat(100);
    let (f, cx) = setup(cx, data(&source));
    cx.simulate_keystrokes("home");
    let start = f
        .view
        .read_with(cx, |v, _| v.frame.position(Key::Answer(ITEM, 0), 0));
    let outside = point(px(240.), px(455.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
    for _ in 0..18 {
        advance(17, cx);
    }
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    let top = f.top(cx);
    assert_ne!(top.0, Key::Answer(ITEM, 0));
    advance(200, cx);
    assert_eq!(top, f.top(cx));
    cx.simulate_keystrokes("ctrl-c");
    let copy = cx.read_from_clipboard().unwrap().text().unwrap();
    assert!(copy.starts_with("start\nline\n"), "{copy}");
    assert!(copy.lines().count() > 20, "{copy}");
}

#[gpui::test]
fn triple_click_includes_the_offscreen_parts_of_the_line(cx: &mut TestAppContext) {
    let source = "one long line ".repeat(440);
    let (f, cx) = setup(cx, data(&source));
    cx.simulate_keystrokes("home");
    let at = f
        .view
        .read_with(cx, |v, _| v.frame.position(Key::Answer(ITEM, 0), 4));
    cx.simulate_event(MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 3,
        ..Default::default()
    });
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        source.trim_end()
    );
}

#[gpui::test]
fn a_drag_can_start_beside_text_but_clicks_do_nothing_there(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data("[first](https://example.org)\n\nsecond"));
    let (start, end) = f.view.read_with(cx, |v, _| {
        (
            v.frame.position(Key::Answer(ITEM, 0), 0) - point(px(25.), px(0.)),
            v.frame.position(Key::Answer(ITEM, 1), 3),
        )
    });
    cx.simulate_keystrokes("home down");
    for click_count in [1, 2] {
        cx.simulate_event(MouseDownEvent {
            position: start,
            button: MouseButton::Left,
            click_count,
            ..Default::default()
        });
        cx.simulate_mouse_up(start, MouseButton::Left, Modifiers::default());
        f.view.read_with(cx, |v, _| {
            assert_eq!(v.cursor, Some(Key::Answer(ITEM, 1)));
            assert_eq!(v.selection.text(&v.rows), None);
        });
        assert_eq!(cx.opened_url(), None);
    }
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(
        start + point(px(25.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    assert_eq!(cx.opened_url(), None);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "first\nsec"
    );
}

#[gpui::test]
fn copy_in_a_markdown_part_uses_the_code_block(cx: &mut TestAppContext) {
    let mut t = data("");
    let code = "one\ntwo\n".repeat(25);
    let text = format!("intro\n\n```\n{code}```\n\nafter");
    t.page.items[0] = Item {
        parts: vec![part(Format::Markdown, &text)],
        ..call()
    };
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home enter");
    f.body(0, &text, cx);
    cx.simulate_keystrokes("home down down down ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
    cx.simulate_keystrokes("home down ctrl-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), text);
    let first = Key::Body((ITEM, 0), 1);
    let at = f.view.read_with(cx, |v, _| v.frame.position(first, 0));
    cx.simulate_mouse_move(at, None, Modifiers::default());
    assert_eq!(f.view.read_with(cx, |v, _| v.hovered), Some(first));
    cx.simulate_click(point(px(786.), at.y - px(6.)), Modifiers::default());
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
}

#[gpui::test]
fn horizontal_scroll_reaches_the_end_and_clamps_after_resize_and_replacement(
    cx: &mut TestAppContext,
) {
    let mut t = data("");
    let text = format!("{}end", "界\t".repeat(60));
    t.page.items[0] = Item {
        parts: vec![part(Format::Output, &text)],
        ..call()
    };
    let (f, cx) = setup(cx, t.clone());
    cx.simulate_resize(size(px(500.), px(400.)));
    cx.simulate_keystrokes("home enter");
    f.body(0, &text, cx);
    let key = Key::Body((ITEM, 0), 0);
    let at = f.view.read_with(cx, |v, _| v.frame.position(key, 0));
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
        ..Default::default()
    });
    let offset = |cx: &VisualTestContext| f.view.read_with(cx, |v, _| v.horizontal[&key]);
    assert_eq!(offset(cx), px(243. * 7.2 - 428.));
    cx.simulate_resize(size(px(900.), px(400.)));
    cx.run_until_parked();
    assert_eq!(offset(cx), px(243. * 7.2 - 720.));
    t.page.items[0].parts[0] = part(Format::Output, "ok");
    f.reset(t, cx);
    f.body(0, "ok", cx);
    assert_eq!(offset(cx), px(0.));
    assert_eq!(
        f.view.read_with(cx, |v, _| v.frame.position(key, 0).x),
        px(91.)
    );
}

#[gpui::test]
fn a_carriage_return_is_drawn_and_not_copied(cx: &mut TestAppContext) {
    let text = "@@ -1,2 +1,2 @@\n same\r\n-one\n+one\r\n";
    for (text, drawn) in [(text.to_owned(), true), (text.replace('\r', ""), false)] {
        let mut t = data("");
        t.page.items[0] = Item {
            parts: vec![part(Format::Diff, &text)],
            ..call()
        };
        let (f, cx) = setup(cx, t);
        cx.simulate_keystrokes("home enter");
        f.body(0, &text, cx);
        assert_eq!(cx.debug_bounds("return").is_some(), drawn);
        let last = Key::Body((ITEM, 0), 3);
        let from = f.view.read_with(cx, |v, _| v.frame.position(last, 1));
        let end = from + point(px(300.), px(0.));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        cx.simulate_keystrokes("ctrl-c");
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "one");
    }
}

#[gpui::test]
fn the_middle_button_pastes_what_was_selected_last(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, data("one two\n\nthree"));
    let place = |row, at, cx: &VisualTestContext| {
        f.view
            .read_with(cx, |v, _| v.frame.position(Key::Answer(ITEM, row), at))
    };
    let primary = |cx: &mut VisualTestContext| {
        let item = cx.update(|_, cx| cx.read_from_primary());
        item.and_then(|item| item.text())
    };
    let (from, to, below) = (place(0, 0, cx), place(0, 3, cx), place(1, 1, cx));
    cx.simulate_click(from, Modifiers::default());
    assert_eq!(primary(cx), None);
    // The button can go up anywhere.
    for end in [from, point(from.x, px(-20.))] {
        cx.update(|_, cx| cx.write_to_primary(gpui::ClipboardItem::new_string(String::new())));
        cx.simulate_mouse_down(to, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        assert_eq!(primary(cx).unwrap(), "one");
    }
    cx.simulate_event(MouseDownEvent {
        position: below,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
    assert_eq!(primary(cx).unwrap(), "three");
}
