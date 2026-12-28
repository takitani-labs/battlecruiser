use super::grid::{album, distinct, many, place};
use super::panel::{TILED, WIDE, press, resize};
use super::shortcuts::ONE;
use super::*;
use crate::panel::{Tab, tests::Log};
use crate::shell::view::View;
use bc_proto::{CallError, ErrorCode, Feature::*};

fn off(features: &[Feature]) -> ServerMsg {
    ServerMsg::Off(features.iter().copied().collect())
}

fn open(cx: &mut TestAppContext) -> (Fixture, &mut VisualTestContext) {
    let (app, cx) = setup(cx, snapshot(1));
    resize(cx, WIDE);
    app.opened(ONE, many(2, 2), cx);
    (app, cx)
}

#[gpui::test]
fn each_switch_takes_its_button_and_keys_with_it(cx: &mut TestAppContext) {
    for &feature in Feature::ALL {
        let (button, chord, line, group, opened) = match feature {
            Pictures => (
                "show Pictures",
                "ctrl-shift-g",
                "key Ctrl+Shift+G",
                "group All pictures",
                "panel",
            ),
            Phone => (
                "phone",
                "ctrl-shift-p",
                "key Ctrl+Shift+P",
                "group Phone",
                "phones",
            ),
            BrowserTabs => (
                "",
                "ctrl-shift-i",
                "key Ctrl+Shift+I",
                "group Chrome tabs",
                "Chrome tabs",
            ),
            HidePrivateTabs => continue,
        };
        let (app, cx) = open(cx);
        for on in [true, false, true] {
            if !button.is_empty() {
                assert_eq!(cx.debug_bounds(button).is_some(), on, "{button}");
            }
            assert!(!app.dialog(cx) && app.tab(cx).is_none());
            key(cx, "ctrl-/");
            for name in [line, group] {
                assert_eq!(cx.debug_bounds(name).is_some(), on, "{name}");
            }
            assert!(cx.debug_bounds("group Pictures").is_some());
            if feature == Phone {
                assert_eq!(cx.debug_bounds("key Delete").is_some(), on);
            }
            key(cx, "escape");
            key(cx, chord);
            assert_eq!(cx.debug_bounds(opened).is_some(), on, "{chord}");
            if on {
                app.push(off(&[feature]), cx);
                assert!(!app.dialog(cx) && app.tab(cx).is_none());
                focused(cx, context::COMPOSER);
            } else {
                assert!(!app.dialog(cx) && app.tab(cx).is_none());
                app.push(off(&[]), cx);
            }
        }
    }
}

#[gpui::test]
fn each_row_of_the_settings_switches_its_own_feature(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    key(cx, "ctrl-, ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    for &feature in Feature::ALL {
        let (row, ticks) = match feature {
            Pictures => ("feature Pictures", ["Pictures false", "Pictures true"]),
            Phone => ("feature Phone", ["Phone false", "Phone true"]),
            BrowserTabs => (
                "feature Chrome tabs",
                ["Chrome tabs false", "Chrome tabs true"],
            ),
            HidePrivateTabs => (
                "feature Hide private tabs",
                ["Hide private tabs false", "Hide private tabs true"],
            ),
        };
        for on in [false, true] {
            press(cx, row);
            let (id, call) = app.call();
            assert_eq!(call, Call::Switch { feature, on });
            let now: &[Feature] = if on { &[] } else { &[feature] };
            app.push(off(now), cx);
            app.reply(id, Reply::Done, cx);
            assert!(cx.debug_bounds(ticks[usize::from(on)]).is_some(), "{row}");
        }
    }
}

#[gpui::test]
fn a_saved_tab_waits_for_the_snapshot_and_stays_closed_when_off(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view");
    let view: View = serde_json::from_str(r#"{"thread":1,"panel":"Pictures"}"#).unwrap();
    let store = cx.new(|_| Store::fake_connecting().0);
    let (shell, cx) = mount(cx, store.clone());
    resize(cx, WIDE);
    cx.update(|w, cx| shell.update(cx, |s, cx| s.go_on(view, path.clone(), w, cx)));
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Watch);
    let app = Fixture { shell, store, sent };
    for known in [false, true] {
        if known {
            let mut data = snapshot(1);
            data.off = Feature::ALL.iter().copied().collect();
            data.search = Some(false);
            app.reply(id, Reply::Shell(data), cx);
            app.opened(ONE, many(1, 1), cx);
        }
        key(cx, "ctrl-shift-g ctrl-shift-p ctrl-shift-i");
        assert!(!app.dialog(cx) && app.tab(cx).is_none());
        assert!(cx.debug_bounds("phone").is_none());
        assert!(cx.debug_bounds("show Pictures").is_none());
        key(cx, "ctrl-/");
        for name in [
            "group Phone",
            "group All pictures",
            "group Chrome tabs",
            "key Ctrl+Shift+G",
            "key Ctrl+Shift+P",
            "key Ctrl+Shift+I",
        ] {
            assert!(cx.debug_bounds(name).is_none(), "{name}");
        }
        key(cx, "escape");
    }
    cx.update(|w, cx| app.shell.update(cx, |s, cx| s.save_view_now(w, cx)));
    let saved = serde_json::to_value(View::read(&path)).unwrap();
    assert_eq!(saved["thread"], 1);
    assert!(saved["panel"].is_null());
    app.push(off(&[]), cx);
    assert!(app.tab(cx).is_none());
    assert!(cx.debug_bounds("show Pictures").is_some());
}

#[gpui::test]
fn the_keys_of_what_is_off_go_on_to_the_part_with_the_focus(cx: &mut TestAppContext) {
    let log = Log::default();
    cx.update(|cx| cx.set_global(log.clone()));
    let (app, cx) = open(cx);
    app.push(off(Feature::ALL), cx);
    // Not Ctrl+Shift+I, which opens the inspector of gpui-component in a debug build.
    key(cx, "ctrl-shift-y ctrl-shift-g ctrl-shift-p");
    assert_eq!(log.take(), ["key g", "key p"]);
    focused(cx, context::TERMINAL);
}

#[gpui::test]
fn the_tab_leaves_the_keyboard_where_closing_it_would(cx: &mut TestAppContext) {
    for width in [WIDE, TILED] {
        let (app, cx) = open(cx);
        resize(cx, width);
        key(cx, "shift-f6 ctrl-shift-g");
        focused(cx, context::PICTURES);
        assert_eq!(
            cx.update(|w, cx| app.shell.read(cx).covered(w)),
            width == TILED
        );
        app.push(off(&[Pictures]), cx);
        focused(cx, context::TRANSCRIPT);
        assert!(app.tab(cx).is_none());
        app.shell.read_with(cx, |s, _| {
            assert!(s.panel.made_for(Tab::Pictures).is_none())
        });
    }
    let (app, cx) = open(cx);
    key(cx, "ctrl-shift-g escape a");
    assert_eq!(app.tab(cx), Some(Tab::Pictures));
    focused(cx, context::COMPOSER);
    app.push(off(&[Pictures]), cx);
    focused(cx, context::COMPOSER);
    assert!(app.tab(cx).is_none());
    assert_eq!(app.draft(cx), "a");
}

#[gpui::test]
fn a_tab_out_of_sight_is_dropped_and_does_not_come_back(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    key(cx, "ctrl-shift-g escape");
    resize(cx, TILED);
    app.shell.read_with(cx, |s, _| {
        assert_eq!(s.panel.back, Some(Tab::Pictures));
        assert!(s.panel.made_for(Tab::Pictures).is_some());
        assert!(s.panel.tab().is_none());
    });
    app.push(off(&[Pictures]), cx);
    app.shell.read_with(cx, |s, _| {
        assert!(s.panel.back.is_none());
        assert!(s.panel.made_for(Tab::Pictures).is_none());
    });
    app.push(off(&[]), cx);
    resize(cx, WIDE);
    assert!(app.tab(cx).is_none());
}

#[gpui::test]
fn a_dialog_returns_to_the_composer_only_if_its_tab_went_away(cx: &mut TestAppContext) {
    for in_tab in [false, true] {
        let (app, cx) = open(cx);
        key(cx, "ctrl-shift-g");
        if !in_tab {
            key(cx, "escape shift-f6");
            focused(cx, context::TRANSCRIPT);
        }
        key(cx, "ctrl-, ctrl-,");
        app.push(off(&[Pictures]), cx);
        focused(cx, context::FEATURES);
        key(cx, "escape");
        focused(
            cx,
            if in_tab {
                context::COMPOSER
            } else {
                context::TRANSCRIPT
            },
        );
    }
}

#[gpui::test]
fn the_viewer_keeps_going_after_its_tab_goes(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    key(cx, "ctrl-shift-g home enter");
    focused(cx, context::PHOTO);
    app.push(off(&[Pictures]), cx);
    assert!(app.tab(cx).is_none());
    focused(cx, context::PHOTO);
    app.albums(vec![album(3, 1, vec![distinct(9).into()])], vec![], cx);
    key(cx, "right right right right");
    assert!(place(cx, "number 5 of 5").is_some());
    key(cx, "escape");
    focused(cx, context::COMPOSER);
    app.push(off(&[]), cx);
    key(cx, "ctrl-shift-g");
    assert_eq!(app.tiles(cx).read_with(cx, |g, _| g.count()), (5, 5));
}

#[gpui::test]
fn the_bars_that_are_kept_follow_the_switches(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Keep));
    let (app, cx) = open(cx);
    key(cx, "ctrl-shift-x");
    for features in [Feature::ALL, &[]] {
        app.push(off(features), cx);
        for name in ["title", "tab Sample", "settings"] {
            assert!(cx.debug_bounds(name).is_some(), "{name}");
        }
        for name in ["show Pictures", "tab Pictures", "phone"] {
            assert_eq!(
                cx.debug_bounds(name).is_some(),
                features.is_empty(),
                "{name}"
            );
        }
    }
}

fn refused(app: &Fixture, id: u64, cx: &mut VisualTestContext) {
    let error = CallError {
        code: ErrorCode::Denied,
        message: "No change.".into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
}

#[gpui::test]
fn only_the_answer_changes_a_tick(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(size(px(640.), px(260.)));
    key(cx, "ctrl-b");
    press(cx, "settings");
    focused(cx, context::ACCOUNTS);
    assert_eq!(app.call().1, Call::LookForAccounts);
    press(cx, "section Features");
    focused(cx, context::FEATURES);
    key(cx, "space space enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Switch {
            feature: Pictures,
            on: false
        }
    );
    assert!(app.sent.is_empty());
    assert!(cx.debug_bounds("Pictures true").is_some());
    refused(&app, id, cx);
    let line = cx.debug_bounds("No change.").unwrap();
    let row = cx.debug_bounds("feature Pictures").unwrap();
    assert!(line.top() > row.top() && line.bottom() < row.bottom());
    assert!(cx.debug_bounds("Pictures true").is_some());
    press(cx, "feature Pictures");
    let (id, again) = app.call();
    assert_eq!(again, call);
    assert!(cx.debug_bounds("No change.").is_none());
    app.push(off(&[Pictures]), cx);
    assert!(cx.debug_bounds("Pictures false").is_some());
    key(cx, "space");
    assert!(app.sent.is_empty());
    app.reply(id, Reply::Done, cx);
    key(cx, "enter");
    assert_eq!(
        app.call().1,
        Call::Switch {
            feature: Pictures,
            on: true
        }
    );
    app.store.update(cx, |s, cx| {
        s.receive(vec![Event::Down(Down::Lost("gone".into()))], cx)
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("The connection was lost before the daemon answered.")
            .is_some()
    );
    assert!(cx.debug_bounds("Pictures false").is_some());
    key(cx, "enter");
    assert!(
        cx.debug_bounds("There was no connection to the daemon.")
            .is_some()
    );
    press(cx, "close settings");
    assert!(!app.dialog(cx));
}

#[gpui::test]
fn keys_that_overlap_never_switch_the_row_after(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    key(cx, "ctrl-, ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    let both = |first: &str, then: &str, up: [&str; 2], cx: &mut VisualTestContext| {
        key(cx, "home");
        for name in [first, then] {
            hold(cx, keys::pressed(name));
        }
        for name in up {
            let keystroke = keys::pressed(name);
            cx.simulate_event(gpui::KeyUpEvent { keystroke });
            cx.run_until_parked();
        }
    };
    both("space", "down", ["down", "space"], cx);
    both("space", "down", ["space", "down"], cx);
    assert!(app.sent.is_empty());
    both("down", "space", ["down", "space"], cx);
    let phone = Call::Switch {
        feature: Phone,
        on: false,
    };
    assert_eq!(app.call().1, phone);
}

#[gpui::test]
#[cfg_attr(target_os = "macos", ignore = "the system draws the menu")]
fn a_first_choice_has_no_sections(cx: &mut TestAppContext) {
    let mut data = snapshot(0);
    data.search = None;
    data.accounts[0].used = None;
    let (_, cx) = setup(cx, data);
    key(cx, "ctrl-,");
    focused(cx, context::ACCOUNTS);
    assert!(cx.debug_bounds("section Accounts").is_none());
    assert!(cx.debug_bounds("section Features").is_none());
    key(cx, "escape");
    menu(cx, "phone", "down down enter");
    focused(cx, context::FEATURES);
    assert!(cx.debug_bounds("section Accounts").is_some());
}

#[gpui::test]
#[cfg_attr(target_os = "macos", ignore = "the system draws the menu")]
fn a_look_at_the_features_is_not_the_first_choice(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, Snapshot::default());
    menu(cx, "phone", "down down enter");
    focused(cx, context::FEATURES);
    key(cx, "escape");
    let mut account = snapshot(0).accounts.remove(0);
    account.used = None;
    app.push(ServerMsg::Account(account), cx);
    focused(cx, context::ACCOUNTS);
}

#[gpui::test]
fn settings_keep_the_accounts_between_sections(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.accounts.push(Account {
        id: AccountId(2),
        name: "work".into(),
        used: Some(false),
        ..data.accounts[0].clone()
    });
    let (app, cx) = setup(cx, data);
    key(cx, "ctrl-, w o r k down enter");
    assert_eq!(app.call().1, Call::LookForAccounts);
    key(cx, "ctrl-,");
    focused(cx, context::FEATURES);
    key(cx, "ctrl-,");
    focused(cx, "Input");
    assert_eq!(app.call().1, Call::LookForAccounts);
    assert!(cx.debug_bounds("account row 2").is_none());
    assert!(cx.debug_bounds("account row 1").is_some());
    key(cx, "ctrl-enter");
    assert_eq!(
        app.call().1,
        Call::Choose {
            accounts: vec![(AccountId(1), true), (AccountId(2), true)],
            search: true
        }
    );
}

#[gpui::test]
fn settings_fit_and_the_row_with_the_focus_stays_in_sight(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    let in_sight = |row: &'static str, cx: &mut VisualTestContext| {
        let row = cx.debug_bounds(row).unwrap();
        let list = cx.debug_bounds("features").unwrap();
        assert!(
            row.top() >= list.top()
                && row.bottom() <= list.bottom()
                && row.left() >= list.left()
                && row.right() <= list.right(),
            "{row:?} {list:?}"
        );
    };
    for height in [480., 260.] {
        cx.simulate_resize(size(px(640.), px(height)));
        key(cx, "ctrl-,");
        let fits = |cx: &mut VisualTestContext| {
            let dialog = cx.debug_bounds("settings dialog").unwrap();
            assert!(
                dialog.bottom() <= px(height) && dialog.right() <= px(640.),
                "{dialog:?}"
            );
        };
        fits(cx);
        key(cx, "ctrl-,");
        fits(cx);
        let first = cx.update(|w, cx| w.focused(cx).unwrap());
        for (keys, row) in [
            ("up", "feature Pictures"),
            ("down down down down", "feature Hide private tabs"),
            ("home", "feature Pictures"),
            ("end", "feature Hide private tabs"),
            ("up", "feature Chrome tabs"),
            ("tab", "feature Hide private tabs"),
        ] {
            key(cx, keys);
            focused(cx, context::FEATURES);
            assert_eq!(
                cx.update(|w, _| first.is_focused(w)),
                row == "feature Pictures",
                "{keys}"
            );
            in_sight(row, cx);
        }
        key(cx, "space");
        assert_eq!(app.call().1, Call::LookForAccounts);
        let (id, call) = app.call();
        assert_eq!(
            call,
            Call::Switch {
                feature: HidePrivateTabs,
                on: false
            }
        );
        refused(&app, id, cx);
        fits(cx);
        in_sight("feature Hide private tabs", cx);
        key(cx, "tab");
        focused(cx, context::BUTTON);
        key(cx, "shift-tab");
        focused(cx, context::FEATURES);
        key(cx, "escape");
    }
}

fn menu(cx: &mut VisualTestContext, button: &'static str, choose: &str) {
    let at = cx.debug_bounds(button).unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    key(cx, choose);
}

#[gpui::test]
#[cfg_attr(target_os = "macos", ignore = "the system draws the menu")]
fn no_tooltip_covers_the_menu(cx: &mut TestAppContext) {
    const HINT: &str = "Phone, Ctrl+Shift+P";
    let (_, cx) = open(cx);
    let at = cx.debug_bounds("phone").unwrap().center();
    let wait = |cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    };
    cx.simulate_mouse_move(at, None, Modifiers::none());
    menu(cx, "phone", "");
    wait(cx);
    assert!(cx.debug_bounds(HINT).is_none());
    key(cx, "escape");
    cx.simulate_mouse_move(point(px(0.), px(0.)), None, Modifiers::none());
    cx.simulate_mouse_move(at, None, Modifiers::none());
    wait(cx);
    assert!(cx.debug_bounds(HINT).is_some());
}

#[gpui::test]
#[cfg_attr(target_os = "macos", ignore = "the system draws the menu")]
fn the_button_menu_keeps_the_focus_and_can_open_features(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    for (button, feature) in [
        ("phone", Phone),
        ("show Pictures", Pictures),
        ("tab Pictures", Pictures),
    ] {
        if button == "tab Pictures" {
            key(cx, "ctrl-shift-x");
        }
        let before = cx.update(|w, cx| w.focused(cx).unwrap());
        menu(cx, button, "down enter");
        let (id, call) = app.call();
        assert_eq!(call, Call::Switch { feature, on: false });
        refused(&app, id, cx);
        assert!(cx.debug_bounds(button).is_some());
        assert!(cx.update(|w, _| before.is_focused(w)), "{button}");
    }
    menu(cx, "tab Sample", "");
    focused(cx, "Sample");
    assert!(app.sent.is_empty());
    menu(cx, "tab Pictures", "down down enter");
    focused(cx, context::FEATURES);
    // The key that chose it goes up in the first row.
    assert!(app.sent.is_empty());
    key(cx, "escape");
    focused(cx, "Sample");
}
