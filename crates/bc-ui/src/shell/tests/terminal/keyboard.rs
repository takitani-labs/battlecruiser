use super::*;

const END: &str = "ctrl-shift-q";
const ASKED: &str = "A program runs in it. Once more ends both.";

/// A shell in which a program runs.
fn busy(cx: &mut TestAppContext, width: f32) -> (Fixture, Host, &mut VisualTestContext) {
    let (app, mut host, cx) = running(cx, 100);
    resize(cx, width);
    host.serve(&app, cx);
    let runs = true;
    app.push(ServerMsg::Program { thread: ONE, runs }, cx);
    (app, host, cx)
}

/// With the keyboard on the button.
fn to_button(cx: &mut VisualTestContext) {
    key(cx, "ctrl-shift-l ctrl-k");
    for _ in 0..50 {
        cx.update(|window, cx| window.focus_prev(cx));
        cx.run_until_parked();
        if cx.update(|w, _| in_part(w, context::BUTTON) && in_part(w, context::SCREEN)) {
            return;
        }
    }
    panic!("no key leads to the button");
}

#[gpui::test]
fn a_program_ends_with_its_shell_only_at_the_second_press(cx: &mut TestAppContext) {
    let (app, mut host, cx) = busy(cx, WIDE);
    let click = |cx: &mut VisualTestContext| push(&app, cx, "end shell");
    let mut ends = |cx: &mut VisualTestContext| {
        let asked = host.serve(&app, cx);
        asked.contains(&proto::Call::End)
    };
    let says = |cx: &VisualTestContext| app.sees(cx).1;
    // The key and the button, in any order, and however long it takes.
    for first in [true, false] {
        for second in [true, false] {
            for (is_key, done) in [(first, false), (second, true)] {
                match is_key {
                    true => key(cx, END),
                    false => click(cx),
                }
                assert_eq!(ends(cx), done, "{first} {second}");
                assert_eq!(says(cx) == ASKED, !done);
                cx.executor().advance_clock(Duration::from_secs(60));
            }
        }
    }
    // Any other one between them, for the shell or for the window.
    for other in [
        "a",
        "escape",
        "shift-pageup",
        "ctrl-shift-c",
        "f6",
        "ctrl-shift-a",
    ] {
        key(cx, END);
        assert_eq!(says(cx), ASKED);
        key(cx, other);
        assert_ne!(says(cx), ASKED, "{other}");
        key(cx, "escape");
        // That list gives the keyboard to the composer.
        if other == "ctrl-shift-a" {
            key(cx, OPEN);
        }
        focused(cx, TERMINAL);
        assert!(!ends(cx), "{other}");
    }
    for place in ["screen", "field"] {
        let elsewhere = |cx: &mut VisualTestContext| match place {
            "screen" => push(&app, cx, place),
            _ => press(cx, place),
        };
        key(cx, END);
        elsewhere(cx);
        assert_ne!(says(cx), ASKED, "{place}");
        click(cx);
        assert_eq!(says(cx), ASKED);
        elsewhere(cx);
        assert!(!ends(cx), "{place}");
    }
    // A word of an input method comes without a key.
    key(cx, OPEN);
    key(cx, END);
    app.terminal(cx).update_in(cx, |view, window, cx| {
        view.replace_text_in_range(None, "日本", window, cx);
    });
    cx.run_until_parked();
    assert_ne!(says(cx), ASKED);
    // A key that stays down is one press.
    for _ in 0..5 {
        hold(cx, Keystroke::parse(END).unwrap());
    }
    assert!(!ends(cx));
    assert_eq!(says(cx), ASKED);
    // With the keyboard on the button it is the same.
    to_button(cx);
    ends(cx);
    key(cx, "enter");
    assert_eq!(says(cx), ASKED);
    key(cx, "enter");
    assert_eq!(host.serve(&app, cx), [proto::Call::End], "and no Enter");
}

#[gpui::test]
fn a_new_shell_is_asked_about_anew(cx: &mut TestAppContext) {
    let (app, mut host, cx) = busy(cx, WIDE);
    key(cx, END);
    host.up = false;
    host.serve(&app, cx);
    assert_eq!(app.sees(cx).1, "The shell ended.");
    push(&app, cx, "new shell");
    host.serve(&app, cx);
    key(cx, END);
    assert_eq!(host.serve(&app, cx), []);
    assert_eq!(app.sees(cx).1, ASKED);
}

#[gpui::test]
fn a_key_leads_from_the_shell_to_the_composer_and_one_back(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    for sidebar in [true, false] {
        assert_eq!(app.visible(cx), sidebar);
        key(cx, "ctrl-shift-l");
        focused(cx, context::COMPOSER);
        assert_eq!(app.tab(cx), Some(Tab::Terminal));
        key(cx, "x");
        assert_eq!(app.draft(cx), "x");
        key(cx, "backspace");
        key(cx, "ctrl-b");
        key(cx, OPEN);
        focused(cx, TERMINAL);
    }
    let asked = host.serve(&app, cx);
    let typed = |call: &proto::Call| matches!(call, proto::Call::Input(_));
    assert!(!asked.iter().any(typed), "{asked:?}");
}

#[gpui::test]
fn the_daemon_knows_whether_keys_go_there(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 3);
    let mut told = |cx: &mut VisualTestContext| {
        host.serve(&app, cx);
        std::mem::take(&mut host.focus)
    };
    assert_eq!(told(cx), [true]);
    press(cx, "field");
    assert_eq!(told(cx), [false]);
    key(cx, OPEN);
    assert_eq!(told(cx), [true]);
    // Another window of the desktop.
    cx.deactivate_window();
    cx.run_until_parked();
    assert_eq!(told(cx), [false]);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(told(cx), [true]);
    // Without its tab, and with it again.
    key(cx, OPEN);
    assert_eq!(told(cx), [false]);
    key(cx, OPEN);
    assert_eq!(told(cx), [true]);
    // It comes along with another thread, and the keyboard stays in the composer.
    press(cx, "field");
    assert_eq!(told(cx), [false]);
    key(cx, "ctrl-2");
    assert!(told(cx).is_empty());
    assert_eq!(app.tab(cx), Some(Tab::Terminal));
}

#[gpui::test]
fn the_key_that_closes_a_thread_is_one_of_the_shell(cx: &mut TestAppContext) {
    let (app, mut host, cx) = running(cx, 10);
    for_the_program(cx, "ctrl-w");
    let asked = host.serve(&app, cx);
    assert_eq!(asked, [pressed(Key::Char('w'), false, true)]);
    key(cx, "ctrl-shift-l ctrl-w");
    let stop = false;
    let close = Call::CloseThread { thread: ONE, stop };
    assert_eq!(app.asks().pop().map(|(_, call)| call), Some(close));
}
