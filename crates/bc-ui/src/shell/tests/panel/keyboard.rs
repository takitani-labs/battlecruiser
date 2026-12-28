//! Who has the keyboard when something else moves.

use super::*;

fn asks(ids: &[i64]) -> Live {
    let ask = |id: &i64| OpenAsk {
        id: AskId(*id),
        ..asking(ONE).live.asks[0].clone()
    };
    Live {
        activity: Activity::Working,
        asks: ids.iter().map(ask).collect(),
        ..Default::default()
    }
}

#[gpui::test]
fn what_somebody_writes_never_arrives_in_a_tab(cx: &mut TestAppContext) {
    // Another window beside this one takes the room, or the sidebar does.
    for size in [WIDE, 1200.] {
        let turn = |cx: &mut VisualTestContext, to: f32| {
            if size == WIDE {
                resize(cx, to);
            } else {
                key(cx, "ctrl-b");
            }
        };
        for (tab, inside) in [(SAMPLE, Tab::Sample), (CONSOLE, Tab::Console)] {
            let (app, log, cx) = open(cx, size);
            turn(cx, WIDE);
            key(cx, tab);
            press(cx, "field");
            key(cx, "m a k e");
            log.take();
            turn(cx, TILED);
            assert_eq!(app.tab(cx), None);
            key(cx, "space i t");
            assert_eq!(app.draft(cx), "make it");
            turn(cx, WIDE);
            assert_eq!(app.tab(cx), Some(inside));
            key(cx, "s");
            assert_eq!(app.draft(cx), "make its");
            assert!(!log.take().iter().any(|what| what.starts_with("key")));
        }
    }
}

#[gpui::test]
fn who_works_in_a_tab_keeps_it_with_and_without_room(cx: &mut TestAppContext) {
    for (tab, inside) in [(SAMPLE, "Sample"), (CONSOLE, context::TERMINAL)] {
        let (_, _, cx) = open(cx, WIDE);
        key(cx, tab);
        for size in [TILED, 700., WIDE] {
            resize(cx, size);
            focused(cx, inside);
        }
    }
}

#[gpui::test]
fn the_filter_and_a_dialog_lead_back_to_the_composer(cx: &mut TestAppContext) {
    for over in ["ctrl-k", "ctrl-/", "f2"] {
        for size in [TILED, 700.] {
            let (app, log, cx) = open(cx, WIDE);
            key(cx, &format!("{CONSOLE} ctrl-shift-a escape {over}"));
            resize(cx, size);
            key(cx, "escape");
            log.take();
            key(cx, "a");
            assert_eq!(app.draft(cx), "a");
            assert_eq!(app.tab(cx), None);
            resize(cx, WIDE);
            focused(cx, context::COMPOSER);
            assert_eq!(app.tab(cx), Some(Tab::Console));
            assert!(log.take().is_empty());
        }
    }
}

#[gpui::test]
fn a_tab_comes_back_with_the_room_unless_somebody_closed_it(cx: &mut TestAppContext) {
    let (app, log, cx) = open(cx, WIDE);
    key(cx, &format!("{SAMPLE} escape"));
    // For whatever thread is open by then.
    for go in ["ctrl-2", "ctrl-n ctrl-1"] {
        resize(cx, TILED);
        key(cx, go);
        assert_eq!(app.tab(cx), None);
        focused(cx, context::COMPOSER);
        log.take();
        resize(cx, WIDE);
        assert_eq!(app.tab(cx), Some(Tab::Sample));
        assert!(!log.take().iter().any(|what| what.starts_with("opened")));
        focused(cx, context::COMPOSER);
    }
    // Also when no thread was open while the room went.
    key(cx, "ctrl-n");
    resize(cx, TILED);
    key(cx, "ctrl-1");
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    key(cx, &format!("{SAMPLE} {SAMPLE}"));
    resize(cx, WIDE);
    assert_eq!(app.tab(cx), None);
}

#[gpui::test]
fn a_tab_that_made_way_for_the_conversation_comes_back_with_the_room(cx: &mut TestAppContext) {
    for (way, part) in [("ctrl-j", context::CARD), ("ctrl-shift-a", context::PICKER)] {
        let (app, _, cx) = open(cx, WIDE);
        key(cx, SAMPLE);
        resize(cx, TILED);
        app.live(asks(&[7]), cx);
        key(cx, way);
        assert_eq!(app.tab(cx), None);
        focused(cx, part);
        resize(cx, WIDE);
        assert_eq!(app.tab(cx), Some(Tab::Sample), "after {way}");
        focused(cx, part);
    }
}

#[gpui::test]
fn a_tab_goes_and_comes_with_the_room_under_a_dialog_too(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, &format!("{SAMPLE} escape ctrl-shift-n"));
    resize(cx, TILED);
    // It ends with another thread, and not with the focus where it was.
    key(cx, "enter ctrl-1");
    assert_eq!(app.showing(cx), Some(Showing::Thread(ONE)));
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-/");
    resize(cx, WIDE);
    key(cx, "escape");
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::COMPOSER);
    // Also when another thread opens under the dialog.
    key(cx, "ctrl-n ctrl-/");
    resize(cx, TILED);
    let Some(Showing::New(project)) = app.showing(cx) else {
        panic!("it shows {:?}", app.showing(cx))
    };
    app.push(ServerMsg::ProjectGone(project), cx);
    key(cx, "escape");
    assert_eq!(app.tab(cx), None);
    resize(cx, WIDE);
    assert_eq!(app.tab(cx), Some(Tab::Sample));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn who_writes_in_a_project_that_goes_does_not_end_in_a_tab(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, &format!("{SAMPLE} ctrl-n a"));
    let Some(Showing::New(project)) = app.showing(cx) else {
        panic!("it shows {:?}", app.showing(cx))
    };
    app.push(ServerMsg::ProjectGone(project), cx);
    assert!(matches!(app.showing(cx), Some(Showing::Thread(_))));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn escape_does_not_lead_to_a_question_that_nobody_saw(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    for (then, part) in [
        (&[7][..], context::CARD),
        (&[8], context::COMPOSER),
        (&[], context::COMPOSER),
    ] {
        app.live(asks(&[7]), cx);
        key(cx, "ctrl-j");
        focused(cx, context::CARD);
        key(cx, SAMPLE);
        app.live(asks(then), cx);
        key(cx, "escape");
        assert_eq!(app.tab(cx), None);
        focused(cx, part);
        app.live(asks(&[]), cx);
    }
}

const WHY: &str = "That Esc stopped nothing. Ctrl+. stops.";

#[gpui::test]
fn escapes_out_of_a_tab_stop_no_turn(cx: &mut TestAppContext) {
    let button = |cx: &mut VisualTestContext| width(cx, "stop").unwrap();
    for (size, way) in [
        (WIDE, "escape"),
        (TILED, "escape"),
        // From the sidebar into the tab, and out of it.
        (TILED, "f6 escape escape"),
    ] {
        for end in ["left", "click", "ctrl-."] {
            let (app, _, cx) = open(cx, size);
            let esc = button(cx);
            key(cx, &format!("{SAMPLE} {way}"));
            focused(cx, context::COMPOSER);
            // It names the key that works, and why the other one did not.
            assert!(button(cx) > esc);
            assert!(cx.debug_bounds(WHY).is_none());
            cx.executor().advance_clock(Duration::from_secs(60));
            key(cx, "escape escape escape");
            assert!(app.sent.is_empty());
            assert!(cx.debug_bounds(WHY).is_some());
            if end == "click" {
                press(cx, "field");
            } else {
                key(cx, end);
            }
            if end != "ctrl-." {
                assert!(app.sent.is_empty());
                assert!(cx.debug_bounds(WHY).is_none());
                assert_eq!(button(cx), esc);
                key(cx, "escape");
            }
            let stop = Call::Stop {
                thread: ONE,
                force: false,
            };
            assert_eq!(app.call().1, stop);
        }
    }
}

#[gpui::test]
fn an_escape_that_stays_down_leaves_the_tab_without_a_word(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, SAMPLE);
    for _ in 0..5 {
        hold(cx, Keystroke::parse("escape").unwrap());
    }
    focused(cx, context::COMPOSER);
    assert!(app.sent.is_empty());
    assert!(cx.debug_bounds(WHY).is_none());
}

#[gpui::test]
fn a_terminal_leaves_the_window_its_keys_with_ctrl_and_shift(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        for letter in ["n", "a", "m", "e"] {
            let (_, log, cx) = open(cx, size);
            key(cx, &format!("{CONSOLE} ctrl-shift-{letter}"));
            focused(cx, context::PICKER);
            assert!(log.take().is_empty(), "{letter}");
        }
    }
}

#[gpui::test]
fn a_tab_that_draws_no_place_for_the_focus_leaves_the_window_its_keys(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        let (app, _, cx) = open(cx, size);
        key(cx, SAMPLE);
        app.sample(cx).update(cx, |s, cx| {
            s.bare = true;
            cx.notify();
        });
        cx.run_until_parked();
        key(cx, "f6");
        focused(cx, context::SIDEBAR);
        key(cx, "shift-f6 escape");
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn tab_passes_the_field_of_a_tab_in_both_directions(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, SAMPLE);
    app.put::<Filtered>(cx);
    key(cx, "f6 f6");
    let field = |cx: &mut VisualTestContext| {
        cx.update(|w, _| in_part(w, context::PANEL) && in_part(w, "Input"))
    };
    for step in ["tab", "shift-tab"] {
        assert!(field(cx));
        key(cx, step);
        assert!(!field(cx), "{step} stays in it");
        let mut steps = 1;
        while !field(cx) {
            key(cx, step);
            steps += 1;
            assert!(steps < 50, "{step} never comes back");
        }
    }
}

#[gpui::test]
fn a_tab_has_the_keys_of_a_list_and_of_its_filter(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    let has = |cx: &mut VisualTestContext, stroke: &str, action: &dyn gpui::Action| {
        cx.update(|w, cx| {
            let stroke = [Keystroke::parse(stroke).unwrap()];
            let keys = cx.key_bindings();
            let (found, _) = (keys.borrow()).bindings_for_input(&stroke, &w.context_stack());
            found.first().is_some_and(|b| b.action().partial_eq(action))
        })
    };
    let all: [(&str, &dyn gpui::Action); 7] = [
        ("up", &keys::Up),
        ("down", &keys::Down),
        ("pageup", &keys::PageUp),
        ("pagedown", &keys::PageDown),
        ("home", &keys::First),
        ("end", &keys::Last),
        ("enter", &keys::Pick),
    ];
    key(cx, CONSOLE);
    for (stroke, action) in all {
        assert!(!has(cx, stroke, action), "{stroke} in a terminal");
    }
    key(cx, SAMPLE);
    for (stroke, action) in all {
        assert!(has(cx, stroke, action), "{stroke} in a list");
    }
    app.put::<Filtered>(cx);
    key(cx, &format!("escape {SAMPLE}"));
    focused(cx, "Input");
    for (stroke, action) in all {
        assert!(has(cx, stroke, action), "{stroke} in a filter");
    }
}

#[gpui::test]
fn the_panel_has_a_ring_while_it_has_the_keyboard(cx: &mut TestAppContext) {
    for size in [WIDE, TILED] {
        for tab in [SAMPLE, CONSOLE] {
            let (_, _, cx) = open(cx, size);
            let ring = |cx: &mut VisualTestContext| cx.debug_bounds("panel ring").is_some();
            key(cx, tab);
            assert!(ring(cx));
            key(cx, "ctrl-shift-n");
            assert!(!ring(cx));
            key(cx, "escape");
            assert!(ring(cx));
            if size == WIDE {
                press(cx, "field");
                assert!(!ring(cx));
            }
        }
    }
}

#[gpui::test]
fn a_tab_opens_without_the_floating_sidebar_over_it(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, 700.);
    key(cx, "ctrl-b");
    assert!(app.visible(cx));
    key(cx, SAMPLE);
    assert!(!app.visible(cx));
}

#[gpui::test]
fn the_filter_and_a_dialog_keep_the_keyboard_in_a_smaller_window(cx: &mut TestAppContext) {
    for (over, part) in [("f2", context::RENAME), ("ctrl-k", context::SIDEBAR)] {
        let (_, _, cx) = open(cx, WIDE);
        key(cx, &format!("{SAMPLE} escape {over}"));
        focused(cx, part);
        resize(cx, TILED);
        focused(cx, part);
    }
}

#[gpui::test]
fn another_thread_does_not_know_the_place_in_the_one_before(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, TILED);
    key(cx, &format!("shift-f6 {SAMPLE} ctrl-tab escape"));
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn f6_forgets_the_place_from_before(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, &format!("shift-f6 {SAMPLE} f6 shift-f6 {SAMPLE}"));
    assert_eq!(app.tab(cx), None);
    focused(cx, context::COMPOSER);
}

#[gpui::test]
fn dragging_the_border_leaves_the_focus_in_the_panel(cx: &mut TestAppContext) {
    let (_, _, cx) = open(cx, WIDE);
    key(cx, SAMPLE);
    drag(cx, -40.);
    focused(cx, "Sample");
}

#[gpui::test]
fn a_picker_keeps_the_keys_of_the_tabs(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, WIDE);
    key(cx, "ctrl-shift-a");
    focused(cx, context::PICKER);
    key(cx, SAMPLE);
    assert_eq!(app.tab(cx), None);
    focused(cx, context::PICKER);
}

#[gpui::test]
fn closing_it_with_the_mouse_leaves_the_focus_in_the_sidebar(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, &format!("{SAMPLE} f6"));
    focused(cx, context::SIDEBAR);
    press(cx, "close panel");
    cx.run_until_parked();
    assert_eq!(app.tab(cx), None);
    focused(cx, context::SIDEBAR);
}

#[gpui::test]
fn a_key_without_a_thread_opens_nothing_later(cx: &mut TestAppContext) {
    let (app, _, cx) = open(cx, TILED);
    key(cx, &format!("ctrl-n {SAMPLE} ctrl-1"));
    assert_eq!(app.showing(cx), Some(Showing::Thread(ONE)));
    assert_eq!(app.tab(cx), None);
}

#[gpui::test]
fn adding_a_tab_from_a_terminal_returns_to_the_composer(cx: &mut TestAppContext) {
    for width in [WIDE, TILED] {
        let (app, log, cx) = open(cx, width);
        key(cx, &format!("{CONSOLE} ctrl-shift-i"));
        focused(cx, context::BROWSER_TABS);
        assert!(log.take().is_empty());
        let (id, call) = app.call();
        assert_eq!(call, Call::Tabs);
        app.reply(
            id,
            Reply::Tabs {
                list: vec![bc_proto::BrowserTab {
                    id: "page".into(),
                    title: "News".into(),
                    address: "https://site/".into(),
                }],
                unsure: 0,
            },
            cx,
        );
        key(cx, "enter");
        let (id, call) = app.call();
        assert_eq!(call, Call::KeepTab { id: "page".into() });
        app.reply(id, Reply::Tab("[Tab #1 News]".into()), cx);
        focused(cx, context::COMPOSER);
        assert_eq!(
            app.shell.read_with(cx, |s, cx| s.pane.read(cx).text(cx)),
            "[Tab #1 News] "
        );
    }
}
