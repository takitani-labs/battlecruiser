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
        cx.simulate_keystrokes("secondary-c");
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
fn double_click_selects_inline_code_across_a_link(cx: &mut TestAppContext) {
    let code = "curl https://example.org -I";
    let (f, cx) = setup(cx, ended(&format!("Run `{code}` now")));
    for offset in [5, 12, 4 + code.len() - 1] {
        let position = f.view.read_with(cx, |v, _| v.place(ITEM, offset));
        cx.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
    }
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
    cx.simulate_keystrokes("end secondary-c");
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
    cx.simulate_keystrokes("secondary-c");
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
    cx.simulate_keystrokes("secondary-c");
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
    cx.simulate_keystrokes("secondary-c");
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
    cx.simulate_keystrokes("home down down down secondary-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
    cx.simulate_keystrokes("home down secondary-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), text);
    let first = Key::Body((ITEM, 0), 1);
    let at = f.view.read_with(cx, |v, _| v.frame.position(first, 0));
    cx.simulate_mouse_move(at, None, Modifiers::default());
    assert_eq!(f.view.read_with(cx, |v, _| v.hovered), Some(first));
    cx.simulate_click(point(px(786.), at.y - px(6.)), Modifiers::default());
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn copying_a_block_does_not_open_the_link_under_the_button(cx: &mut TestAppContext) {
    let text = format!("[{}](https://example.org)", "x".repeat(300));
    let mut t = data("");
    t.page.items[0] = Item {
        parts: vec![part(Format::Markdown, &text)],
        ..call()
    };
    let (f, cx) = setup(cx, t);
    cx.simulate_keystrokes("home enter");
    f.body(0, &text, cx);
    let key = Key::Body((ITEM, 0), 0);
    let start = f.view.read_with(cx, |v, _| v.frame.position(key, 0));
    let at = point(px(786.), start.y + px(6.));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    f.view.read_with(cx, |v, cx| {
        assert_eq!(v.hovered, Some(key));
        assert_eq!(
            v.copy_link_at(at, cx).unwrap().0.as_str(),
            "https://example.org"
        );
    });
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), text);
    assert_eq!(cx.opened_url(), None);
    for (at, menu) in [(at, false), (start, true)] {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let left = f
            .view
            .update_in(cx, |v, window, _| !v.focus.is_focused(window));
        assert_eq!(left, menu);
    }
}

#[gpui::test]
fn a_double_click_on_code_stops_where_it_ends_with_its_row(cx: &mut TestAppContext) {
    let code = format!("curl https://e/{}", "x".repeat(1521));
    let (f, cx) = setup(cx, ended(&format!("`{code}`tail")));
    cx.simulate_resize(size(px(900.), px(1600.)));
    cx.run_until_parked();
    let position = f.view.read_with(cx, |v, _| {
        assert_eq!(v.rows[0].text().len(), code.len());
        v.place(ITEM, 1)
    });
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), code);
}

#[gpui::test]
fn a_link_that_moved_since_the_last_frame_is_none(cx: &mut TestAppContext) {
    let table = "| [x] | [abcd](https://b.example) |\n|---|---|\n| 1 | 2 |";
    let (f, cx) = setup(cx, ended(table));
    let at = f.view.read_with(cx, |v, _| v.place(ITEM, 5));
    let next = document::Document::file(&format!("{table}\n\n[x]: https://c.example"));
    f.view.update(cx, |v, cx| {
        assert!(v.copy_link_at(at, cx).is_some());
        if let Kind::Markdown { segment, .. } = &mut v.rows[0].kind {
            *segment = next.rows[0].clone();
        }
        assert!(v.copy_link_at(at, cx).is_none());
    });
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
    assert_eq!(offset(cx), px(243. * crate::theme::code_advance() - 428.));
    cx.simulate_resize(size(px(900.), px(400.)));
    cx.run_until_parked();
    assert_eq!(offset(cx), px(243. * crate::theme::code_advance() - 720.));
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
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "one");
    }
}

#[cfg(target_os = "linux")]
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

#[gpui::test]
fn resting_on_a_link_shows_its_destination_only_once(cx: &mut TestAppContext) {
    let url = "https://example.org/hello?one=two#three";
    let home = std::env::var("HOME").unwrap();
    let path = format!("{home}/docs/read.md");
    let source = format!("[the **site**]({url}) [notes](<{path}>) {url} end");
    let (f, cx) = setup(cx, ended(&source));
    let pos = |i| f.view.read_with(cx, |v, _| v.place(ITEM, i));
    let (first, same, file, bare, off) = (pos(1), pos(5), pos(10), pos(17), pos(16 + url.len()));
    let over = |cx: &mut VisualTestContext, at| {
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.run_until_parked();
    };
    let label = "link https://example.org/hello?one=two#three";
    over(cx, first);
    advance(160, cx);
    assert!(cx.debug_bounds(label).is_none());
    cx.update(|w, _| w.activate_window());
    over(cx, first);
    advance(149, cx);
    assert!(cx.debug_bounds(label).is_none());
    advance(1, cx);
    let bounds = cx.debug_bounds(label).unwrap();
    assert!(bounds.top() > first.y && bounds.left() >= px(8.) && bounds.right() <= px(892.));
    let notified = Rc::new(std::cell::Cell::new(false));
    let tell = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&f.view, move |_, _| tell.set(true)));
    over(cx, same);
    advance(500, cx);
    assert!(!notified.get());
    over(cx, file);
    let short = "link ~/docs/read.md";
    assert!(cx.debug_bounds(short).is_some());
    assert!(cx.debug_bounds(label).is_none());
    over(cx, bare);
    advance(200, cx);
    assert!(cx.debug_bounds(short).is_none());
    assert!(cx.debug_bounds(label).is_none());
    over(cx, first);
    advance(150, cx);
    assert!(cx.debug_bounds(label).is_some());
    over(cx, off);
    assert!(cx.debug_bounds(label).is_none());
    over(cx, first);
    advance(150, cx);
    cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(same, MouseButton::Left, Modifiers::none());
    advance(180, cx);
    assert!(cx.debug_bounds(label).is_none());
    cx.simulate_mouse_up(same, MouseButton::Left, Modifiers::none());
    over(cx, file);
    advance(150, cx);
    assert!(cx.debug_bounds(short).is_some());
    cx.simulate_event(gpui::MouseExitEvent::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds(short).is_none());
    over(cx, file);
    advance(150, cx);
    assert!(cx.debug_bounds(short).is_some());
    cx.simulate_keystrokes("home");
    assert!(cx.debug_bounds(short).is_none());
    over(cx, first);
    advance(150, cx);
    assert!(cx.debug_bounds(label).is_some());
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(cx.debug_bounds(label).is_none());
}

#[gpui::test]
fn a_wrapped_link_keeps_its_box_until_the_text_moves(cx: &mut TestAppContext) {
    let words = "link ".repeat(60);
    let source = format!(
        "[{words}end](https://example.org)\n\n{}",
        "next\n\n".repeat(30)
    );
    let (f, cx) = setup(cx, ended(&source));
    cx.update(|w, _| w.activate_window());
    cx.simulate_keystrokes("home");
    let (first, same, last) = f.view.read_with(cx, |v, _| {
        (
            v.place(ITEM, 2),
            v.place(ITEM, 42),
            v.place(ITEM, words.len() + 1),
        )
    });
    assert!(last.y > first.y && first.y == same.y && same.x > first.x + px(100.));
    let label = "link https://example.org";
    cx.simulate_mouse_move(first, None, Modifiers::none());
    advance(150, cx);
    let bounds = cx.debug_bounds(label).unwrap();
    assert!(bounds.top() > last.y + px(16.));
    let notified = Rc::new(std::cell::Cell::new(false));
    let tell = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&f.view, move |_, _| tell.set(true)));
    cx.simulate_mouse_move(same, None, Modifiers::none());
    cx.run_until_parked();
    assert!(!notified.get());
    f.view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds(label).unwrap(), bounds);
    cx.simulate_event(ScrollWheelEvent {
        position: same,
        delta: ScrollDelta::Pixels(point(px(0.), px(-4.))),
        ..Default::default()
    });
    cx.run_until_parked();
    let moved = cx.debug_bounds(label).unwrap();
    assert_eq!(moved.left(), bounds.left());
    assert_eq!(moved.top(), bounds.top() - px(4.));
}

#[gpui::test]
fn the_box_above_a_link_starts_from_its_first_visible_line(cx: &mut TestAppContext) {
    let label = concat!(
        "link https://example.org/",
        "one/two/three/four/five/six/seven/eight/nine/ten/",
        "one/two/three/four/five/six/seven/eight/nine/ten/",
        "one/two/three/four/five/six/seven/eight/nine/ten/",
        "one/two/three/four/five/six/seven/eight/nine/ten/",
        "one/two/three/four/five/six/seven/eight/nine/ten/",
    );
    let word = "W".repeat(44);
    let url = &label[5..];
    let source = format!("{}{word} [é{word} {word}]({url})", "earlier\n\n".repeat(20));
    let (f, cx) = setup(cx, ended(&source));
    cx.update(|w, _| w.activate_window());
    let (before, first, last) = f.view.read_with(cx, |v, _| {
        let at = |i| v.frame.position(Key::Answer(ITEM, 20), i);
        (
            at(word.len() + 1),
            at(word.len() + 3),
            at(2 * word.len() + 5),
        )
    });
    assert!(
        before.y < first.y && first.y < last.y,
        "{before:?} {first:?} {last:?}"
    );
    cx.simulate_mouse_move(last, None, Modifiers::none());
    advance(150, cx);
    let bounds = cx.debug_bounds(label).unwrap();
    assert!(
        bounds.bottom() > before.y && bounds.bottom() < first.y,
        "{bounds:?} {before:?} {first:?}"
    );
}

#[gpui::test]
fn every_row_of_a_long_message_link_opens_and_copies_the_whole_address(cx: &mut TestAppContext) {
    let url = format!("https://example.org/{}", "x".repeat(3100));
    let mut t = ended("");
    t.page.items[0].content = Content::User(Prompt {
        text: url.clone(),
        pictures: vec![],
    });
    let (f, cx) = setup(cx, t);
    cx.simulate_resize(size(px(900.), px(1600.)));
    cx.run_until_parked();
    for row in 0..3 {
        let at = f
            .view
            .read_with(cx, |v, _| v.frame.position(Key::Message(ITEM, row), 3));
        let copy = f
            .view
            .read_with(cx, |v, cx| v.copy_link_at(at, cx))
            .unwrap();
        cx.dispatch_action(copy);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), url);
        cx.simulate_click(at, Modifiers::none());
        assert_eq!(cx.opened_url().as_deref(), Some(url.as_str()));
    }
}

#[gpui::test]
fn copy_link_and_click_use_the_letter_under_the_pointer(cx: &mut TestAppContext) {
    let url = "https://example.org/notes?q=x&y=1#result";
    let path = format!("{}/file.md", std::env::var("HOME").unwrap());
    let source = format!("plain [link]({url}) [file](<{path}>) `{url}`");
    let (f, cx) = setup(cx, ended(&source));
    cx.update(|w, _| w.activate_window());
    let action = |at, cx: &VisualTestContext| f.view.read_with(cx, |v, cx| v.copy_link_at(at, cx));
    let pos = |n, cx: &VisualTestContext| f.view.read_with(cx, |v, _| v.place(ITEM, n));
    assert!(action(pos(1, cx), cx).is_none());
    for n in [6, 17] {
        let at = pos(n, cx);
        let copy = action(at, cx).unwrap();
        assert_eq!(copy.0.as_str(), url);
        cx.dispatch_action(copy);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(url)
        );
        cx.simulate_click(at, Modifiers::none());
        assert_eq!(cx.opened_url().as_deref(), Some(url));
    }
    let at = pos(11, cx);
    assert!(action(at, cx).is_none());
    let link = f
        .view
        .read_with(cx, |v, cx| v.link_at(at, cx).map(|hit| hit.link));
    assert_eq!(link, Some(links::Link::File(path.as_str().into())));
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), path);
}

#[gpui::test]
fn the_empty_end_of_a_wrapped_link_is_plain(cx: &mut TestAppContext) {
    let word = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
    let source = format!("[{word} {word} {word} {word} {word}](https://example.org)");
    let (f, cx) = setup(cx, ended(&source));
    cx.update(|w, _| w.activate_window());
    let (at, below) = f.view.read_with(cx, |v, _| {
        (v.place(ITEM, 0), v.place(ITEM, word.len() * 4 + 10))
    });
    assert!(below.y > at.y);
    let blank = at + point(px(695.), px(0.));
    cx.simulate_mouse_move(blank, None, Modifiers::none());
    advance(150, cx);
    f.view.read_with(cx, |v, cx| {
        assert!(v.copy_link_at(blank, cx).is_none());
        assert!(v.link.is_none());
    });
    cx.simulate_click(blank, Modifiers::none());
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn a_picture_tag_opens_without_an_address_or_copy_link(cx: &mut TestAppContext) {
    let mut t = ended("");
    t.page.items[0].content = Content::User(Prompt {
        text: "[Image #1]".into(),
        pictures: vec![crate::previews::tests::photo(1)],
    });
    let (f, cx) = setup(cx, t);
    cx.update(|w, _| w.activate_window());
    let at = f.view.read_with(cx, |v, _| v.place_in_message(ITEM, 2));
    cx.simulate_mouse_move(at, None, Modifiers::none());
    advance(150, cx);
    f.view.read_with(cx, |v, cx| {
        assert!(v.link.is_some());
        assert!(v.peek.is_none());
        assert!(v.copy_link_at(at, cx).is_none());
    });
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), "photo 0 of 11");
}

#[gpui::test]
fn file_names_lose_their_address_and_click_but_web_links_stay(cx: &mut TestAppContext) {
    let (f, cx) = setup(
        cx,
        ended("[notes](docs/plan.md) [web](https://example.org)"),
    );
    cx.update(|w, _| w.activate_window());
    let pos = |n| f.view.read_with(cx, |v, _| v.place(ITEM, n));
    let (file, web) = (pos(2), pos(7));
    cx.simulate_mouse_move(file, None, Modifiers::none());
    advance(150, cx);
    let top = f.top(cx);
    for on in [true, false, true] {
        let off = if on {
            Default::default()
        } else {
            [Feature::File].into()
        };
        f.push(ServerMsg::Off(off), cx);
        advance(150, cx);
        assert_eq!(f.top(cx), top);
        f.view.read_with(cx, |v, cx| {
            assert_eq!(v.link_at(file, cx).is_some(), on);
            assert!(v.copy_link_at(web, cx).is_some());
            assert_eq!(v.link.is_some(), on);
            assert_eq!(v.peek.is_some(), on);
        });
        cx.simulate_click(file, Modifiers::none());
        if on {
            assert_eq!(f.events.try_recv().unwrap(), "docs/plan.md");
        } else {
            assert!(f.events.is_empty());
            cx.simulate_click(web, Modifiers::none());
            assert_eq!(cx.opened_url().as_deref(), Some("https://example.org"));
            cx.simulate_mouse_move(file, None, Modifiers::none());
        }
    }
}

#[gpui::test]
fn the_end_of_a_line_range_is_part_of_the_link(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, ended("src/main.rs:12-20. [start](main.rs#L1-L3)"));
    cx.update(|w, _| w.activate_window());
    let at = f.view.read_with(cx, |v, _| v.place(ITEM, 16));
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(f.events.try_recv().unwrap(), "src/main.rs");
    let after = f.view.read_with(cx, |v, _| v.place(ITEM, 17));
    cx.simulate_click(after, Modifiers::none());
    assert!(f.events.is_empty());
    let label = f.view.read_with(cx, |v, _| v.place(ITEM, 20));
    cx.simulate_mouse_move(label, None, Modifiers::none());
    advance(150, cx);
    assert!(cx.debug_bounds("link main.rs:1-3").is_some());
}

#[gpui::test]
fn numbers_stay_out_of_the_code_and_its_selection(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, ended(""));
    let document = cx.new(|_| Conversation::document());
    f.view.update(cx, |view, cx| {
        view.read(document.clone(), Some(&"main.rs".into()), cx)
    });
    let source = "\u{feff}fn main() {\r\n    hello();\r\n}\r\n";
    document.update(cx, |doc, cx| doc.set_document(source.into(), cx));
    cx.run_until_parked();
    let (from, to) = f.view.read_with(cx, |v,_| {
        assert_eq!(v.rows.len(), 3);
        assert_eq!(v.rows[0].text(), "fn main() {");
        assert!(matches!(&v.rows[0].segment().unwrap().shape, document::Shape::Code { tokens, .. } if !tokens.is_empty()));
        (v.frame.position(Key::Answer(ItemId(1), 0), 0), v.frame.position(Key::Answer(ItemId(1), 1), 9))
    });
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "fn main() {\n    hello"
    );
    cx.dispatch_action(keys::Back);
    cx.simulate_keystrokes("home secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "fn main() {\n    hello();\n}\n"
    );
}

#[gpui::test]
fn full_width_shows_the_end_of_a_code_line_that_fits(cx: &mut TestAppContext) {
    let line = format!("{}TAIL", "x".repeat(136));
    let (f, cx) = setup(cx, ended(&format!("```\n{line}\n```")));
    cx.update(|_, cx| cx.set_global(crate::theme::Width::Full));
    cx.simulate_resize(size(px(2100.), px(550.)));
    cx.run_until_parked();
    let key = Key::Answer(ITEM, 0);
    let at = f.view.read_with(cx, |v, _| v.frame.position(key, 4));
    cx.simulate_event(ScrollWheelEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-5000.), px(0.))),
        ..Default::default()
    });
    f.view.read_with(cx, |v, _| {
        assert_eq!(v.horizontal.get(&key).copied().unwrap_or_default(), px(0.));
        assert!(v.frame.line(key, 126).is_some());
        assert!(
            v.frame.line(key, 137).is_some(),
            "The end of a 140-column line cannot be seen or reached by scrolling"
        );
    });
}

#[gpui::test]
fn an_unnamed_document_has_only_web_links(cx: &mut TestAppContext) {
    let (f, cx) = setup(cx, ended(""));
    let document = cx.new(|_| Conversation::document());
    let text = "src/main.rs [file](docs/plan.md) [mail](mailto:info@example.org) [web](https://example.org)";
    document.update(cx, |doc, cx| doc.set_document(text.into(), cx));
    f.view.update(cx, |view, cx| view.read(document, None, cx));
    cx.run_until_parked();
    cx.update(|w, _| w.activate_window());
    for offset in [2, 13, 18] {
        let pos = f.view.read_with(cx, |v, _| v.place(ItemId(1), offset));
        cx.simulate_mouse_move(pos, None, Modifiers::none());
        advance(150, cx);
        f.view.read_with(cx, |v, cx| {
            assert!(v.link_at(pos, cx).is_none());
            assert!(v.link.is_none() && v.peek.is_none());
        });
        cx.simulate_click(pos, Modifiers::none());
        assert!(f.events.is_empty());
        assert_eq!(cx.opened_url(), None);
    }
    let pos = f.view.read_with(cx, |v, _| v.place(ItemId(1), 23));
    cx.simulate_click(pos, Modifiers::none());
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.org"));
}
