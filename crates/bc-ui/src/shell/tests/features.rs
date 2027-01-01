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
        let (button, chord, line, group) = match feature {
            Subagents => (
                "show Subagents",
                "ctrl-shift-s",
                "key Ctrl+Shift+S",
                "group Subagents and background",
            ),
            Background => (
                "show Background",
                "ctrl-shift-b",
                "key Ctrl+Shift+B",
                "group Subagents and background",
            ),
            Terminal => (
                "show Terminal",
                "ctrl-shift-t",
                "key Ctrl+Shift+T",
                "group Terminal",
            ),
            Changes => (
                "show Changes",
                "ctrl-shift-d",
                "key Ctrl+Shift+D",
                "group Changes",
            ),
            File => (
                "tab File",
                "ctrl-shift-f",
                "key Ctrl+Shift+F",
                "group Panel",
            ),
            Pictures => (
                "show Pictures",
                "ctrl-shift-g",
                "key Ctrl+Shift+G",
                "group All pictures",
            ),
            Prompts => (
                "show Prompts",
                "ctrl-shift-y",
                "key Ctrl+Shift+Y",
                "group Prompts",
            ),
            Continue => (
                "continue",
                "ctrl-shift-o",
                "key Ctrl+Shift+O",
                "group Threads",
            ),
            Worktree => (
                "start",
                "ctrl-shift-w",
                "key Ctrl+Shift+W",
                "group Composer",
            ),
            Phone => ("phone", "ctrl-shift-p", "key Ctrl+Shift+P", "group Phone"),
            Dictation => (
                "microphone",
                "ctrl-shift-h",
                "key Ctrl+Shift+H",
                "group Dictation",
            ),
            Translate => (
                "translate",
                "ctrl-shift-k",
                "key Ctrl+Shift+K",
                "group Translation",
            ),
            BrowserTabs => ("", "ctrl-shift-i", "key Ctrl+Shift+I", "group Chrome tabs"),
            Links => ("links inbox", "ctrl-l", "key Ctrl+L", "group Inbox"),
            Agents | HtmlInBrowser | HidePrivateTabs | AutoName | Highlights | QuickReplies
            | NextPrompt | Releases | Machines | Resume => {
                continue;
            }
        };
        let (app, cx) = open(cx);
        match feature {
            Subagents | Background => {
                let mut job = super::subagents::agent(2000, 0, bc_proto::Status::Running);
                if feature == Background {
                    job.work = Some(bc_proto::Work {
                        sort: bc_proto::Sort::Command,
                        command: "make".into(),
                        note: String::new(),
                    });
                }
                app.news(vec![job], vec![], cx);
            }
            Worktree => {
                key(cx, "ctrl-n");
                loop {
                    let (id, call) = next_call(&app.sent);
                    if matches!(call, Call::InRepository { .. }) {
                        app.reply(id, Reply::InRepository(true), cx);
                        break;
                    }
                }
            }
            _ => {}
        }
        for on in [true, false, true] {
            if feature == File {
                key(cx, "ctrl-shift-d");
            }
            if !button.is_empty() {
                assert_eq!(place(cx, button).is_some(), on, "{button}");
            }
            if feature == File {
                key(cx, "ctrl-shift-d");
            }
            assert!(!app.dialog(cx) && app.tab(cx).is_none());
            key(cx, "ctrl-/");
            assert_eq!(cx.debug_bounds(line).is_some(), on, "{line}");
            let shared = matches!(feature, Subagents | Background | Worktree | Continue | File);
            assert_eq!(cx.debug_bounds(group).is_some(), on || shared, "{group}");
            assert!(cx.debug_bounds("group Pictures").is_some());
            key(cx, "escape");
            key(cx, chord);
            match feature {
                Worktree => assert_eq!(place(cx, "start").is_some(), on),
                Phone => assert_eq!(place(cx, "phones").is_some(), on),
                Continue => assert_eq!(place(cx, "sessions dialog").is_some(), on),
                BrowserTabs => assert_eq!(place(cx, "Chrome tabs").is_some(), on),
                Links => assert_eq!(place(cx, "links view").is_some(), on),
                // These open nothing.
                Dictation | Translate => {}
                _ => assert_eq!(place(cx, "panel").is_some(), on, "{chord}"),
            }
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

fn second_click(cx: &mut VisualTestContext, row: &'static str) {
    let position = cx.debug_bounds(row).unwrap().center();
    cx.simulate_event(gpui::MouseDownEvent {
        position,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position,
        click_count: 2,
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn each_row_of_the_settings_switches_its_own_feature(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(size(px(WIDE), px(2200.)));
    key(cx, "ctrl-, ctrl-,");
    assert_eq!(app.call().1, Call::LookForAccounts);
    for &feature in Feature::ALL {
        let (row, ticks) = match feature {
            Subagents => ("feature Subagents", ["Subagents false", "Subagents true"]),
            Background => (
                "feature Background",
                ["Background false", "Background true"],
            ),
            Agents => (
                "feature Agents open threads",
                ["Agents open threads false", "Agents open threads true"],
            ),
            Terminal => ("feature Terminal", ["Terminal false", "Terminal true"]),
            Changes => ("feature Changes", ["Changes false", "Changes true"]),
            File => ("feature File", ["File false", "File true"]),
            Continue => ("feature Continue", ["Continue false", "Continue true"]),
            Worktree => ("feature Worktrees", ["Worktrees false", "Worktrees true"]),
            Machines => ("feature Machines", ["Machines false", "Machines true"]),
            HtmlInBrowser => (
                "feature HTML in the browser",
                ["HTML in the browser false", "HTML in the browser true"],
            ),
            Pictures => ("feature Pictures", ["Pictures false", "Pictures true"]),
            Prompts => ("feature Prompts", ["Prompts false", "Prompts true"]),
            Phone => ("feature Phone", ["Phone false", "Phone true"]),
            BrowserTabs => (
                "feature Chrome tabs",
                ["Chrome tabs false", "Chrome tabs true"],
            ),
            Dictation => ("feature Dictation", ["Dictation false", "Dictation true"]),
            Translate => (
                "feature Translation",
                ["Translation false", "Translation true"],
            ),
            HidePrivateTabs => (
                "feature Hide private tabs",
                ["Hide private tabs false", "Hide private tabs true"],
            ),
            Links => ("feature Inbox", ["Inbox false", "Inbox true"]),
            AutoName => (
                "feature Auto-name threads",
                ["Auto-name threads false", "Auto-name threads true"],
            ),
            QuickReplies => (
                "feature Quick replies",
                ["Quick replies false", "Quick replies true"],
            ),
            Releases => (
                "feature New versions",
                ["New versions false", "New versions true"],
            ),
            Resume => (
                "feature Resume stopped agents",
                ["Resume stopped agents false", "Resume stopped agents true"],
            ),
            NextPrompt => (
                "feature Next prompt",
                ["Next prompt false", "Next prompt true"],
            ),
            Highlights => (
                "feature Session highlights",
                ["Session highlights false", "Session highlights true"],
            ),
        };
        for on in [false, true] {
            if on {
                second_click(cx, row);
            } else {
                press(cx, row);
            }
            let (id, call) = app.call();
            assert_eq!(
                call,
                Call::Switch {
                    feature,
                    on,
                    stop: false
                }
            );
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
        assert!(cx.debug_bounds("microphone").is_none());
        assert!(cx.debug_bounds("show Pictures").is_none());
        key(cx, "ctrl-/");
        for name in [
            "group Phone",
            "group All pictures",
            "group Chrome tabs",
            "group Dictation",
            "key Ctrl+Shift+G",
            "key Ctrl+Shift+H",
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
    key(cx, "ctrl-shift-9");
    for letter in ["s", "b", "t", "d", "f", "g", "y", "k", "o", "w", "p"] {
        key(cx, &format!("ctrl-shift-{letter}"));
        assert_eq!(log.take(), [format!("key {letter}")]);
    }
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
    key(cx, super::panel::SAMPLE);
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
            stop: false,
            feature: Subagents,
            on: false
        }
    );
    assert!(app.sent.is_empty());
    assert!(cx.debug_bounds("Subagents true").is_some());
    refused(&app, id, cx);
    let line = cx.debug_bounds("No change.").unwrap();
    let row = cx.debug_bounds("feature Subagents").unwrap();
    assert!(line.top() > row.top() && line.bottom() < row.bottom());
    assert!(cx.debug_bounds("Subagents true").is_some());
    press(cx, "feature Subagents");
    let (id, again) = app.call();
    assert_eq!(again, call);
    assert!(cx.debug_bounds("No change.").is_none());
    app.push(off(&[Subagents]), cx);
    assert!(cx.debug_bounds("Subagents false").is_some());
    key(cx, "space");
    assert!(app.sent.is_empty());
    app.reply(id, Reply::Done, cx);
    key(cx, "enter");
    assert_eq!(
        app.call().1,
        Call::Switch {
            stop: false,
            feature: Subagents,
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
    assert!(cx.debug_bounds("Subagents false").is_some());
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
    let background = Call::Switch {
        stop: false,
        feature: Background,
        on: false,
    };
    assert_eq!(app.call().1, background);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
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
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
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
    assert!(cx.debug_bounds("layout").is_some());
    key(cx, "ctrl-,");
    focused(cx, context::THEMES);
    key(cx, "ctrl-,");
    assert!(cx.debug_bounds("starts").is_some());
    key(cx, "ctrl-,");
    focused(cx, context::SCRIBES);
    assert_eq!(app.call().1, Call::Dictation);
    key(cx, "ctrl-,");
    focused(cx, context::TRANSLATION);
    assert_eq!(app.call().1, Call::Translation);
    key(cx, "ctrl-,");
    assert_eq!(app.call().1, Call::AgentHint);
    key(cx, "ctrl-,");
    assert!(cx.debug_bounds("skills").is_some());
    key(cx, "ctrl-,");
    assert_eq!(app.call().1, Call::LinkSyncSettings);
    key(cx, "ctrl-,");
    focused(cx, context::SHORTCUTS);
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
    for height in [480., 296.] {
        cx.simulate_resize(size(px(640.), px(height)));
        key(cx, "ctrl-,");
        let fits = |cx: &mut VisualTestContext| {
            let dialog = cx.debug_bounds("settings dialog").unwrap();
            assert!(
                dialog.bottom() <= px(height) && dialog.right() <= px(640.),
                "{dialog:?}"
            );
            for name in ["section Translation", "section Shortcuts", "close settings"] {
                let place = cx.debug_bounds(name).unwrap();
                assert!(place.right() < dialog.right(), "{name}: {place:?}");
            }
        };
        fits(cx);
        key(cx, "ctrl-,");
        fits(cx);
        let first = cx.update(|w, cx| w.focused(cx).unwrap());
        for (keys, row) in [
            ("up", "feature Subagents"),
            ("down down", "feature Terminal"),
            ("home", "feature Subagents"),
            ("end", "feature New versions"),
            ("up", "feature Resume stopped agents"),
            ("tab", "feature New versions"),
        ] {
            key(cx, keys);
            focused(cx, context::FEATURES);
            assert_eq!(
                cx.update(|w, _| first.is_focused(w)),
                row == "feature Subagents",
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
                feature: Releases,
                on: false,
                stop: false
            }
        );
        refused(&app, id, cx);
        fits(cx);
        in_sight("feature New versions", cx);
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
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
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
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_button_menu_keeps_the_focus_and_can_open_features(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    for (button, feature) in [
        ("phone", Phone),
        ("microphone", Dictation),
        ("show Pictures", Pictures),
        ("tab Pictures", Pictures),
    ] {
        if button == "tab Pictures" {
            key(cx, super::panel::SAMPLE);
        }
        let before = cx.update(|w, cx| w.focused(cx).unwrap());
        menu(cx, button, "down enter");
        let (id, call) = app.call();
        assert_eq!(
            call,
            Call::Switch {
                feature,
                on: false,
                stop: false
            }
        );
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

#[gpui::test]
fn the_conversation_and_the_composer_work_with_every_switch_off(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    app.push(off(Feature::ALL), cx);
    key(
        cx,
        "ctrl-shift-s ctrl-shift-b ctrl-shift-t ctrl-shift-d ctrl-shift-f ctrl-shift-g ctrl-shift-y ctrl-shift-k ctrl-shift-o ctrl-shift-p ctrl-shift-w ctrl-shift-h",
    );
    assert!(!app.dialog(cx) && app.tab(cx).is_none());
    key(cx, "ctrl-/");
    for group in [
        "Phone",
        "Subagents and background",
        "Changes",
        "Terminal",
        "All pictures",
        "Prompts",
        "Dictation",
        "Chrome tabs",
    ] {
        assert!(place(cx, format!("group {group}")).is_none());
    }
    for &feature in Feature::ALL {
        assert!(place(cx, format!("key {}", crate::features::about(feature).key)).is_none());
    }
    assert!(place(cx, "group Pictures").is_some());
    key(cx, "escape h i enter");
    assert!(matches!(app.call().1, Call::Send { thread: ONE, .. }));
    key(cx, "ctrl-, ctrl-,");
    focused(cx, context::FEATURES);
}

const QUESTION: &str = "A shell is open. Press again to turn it off.";

fn busy(app: &Fixture, feature: Feature, cx: &mut VisualTestContext) {
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Switch {
            feature,
            on: false,
            stop: false
        }
    );
    let error = CallError {
        code: ErrorCode::Busy,
        message: "A shell is open.".into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
}

#[gpui::test]
fn only_a_second_press_on_that_row_ends_the_shells(cx: &mut TestAppContext) {
    for how in ["enter", "space", "click"] {
        let (app, cx) = setup(cx, snapshot(1));
        key(cx, "ctrl-, ctrl-, down down enter");
        assert_eq!(app.call().1, Call::LookForAccounts);
        busy(&app, Terminal, cx);
        assert!(cx.debug_bounds(QUESTION).is_some());
        second_click(cx, "feature Terminal");
        assert!(app.sent.is_empty());
        if how == "click" {
            press(cx, "feature Terminal");
        } else {
            key(cx, how);
        }
        assert_eq!(
            app.call().1,
            Call::Switch {
                feature: Terminal,
                on: false,
                stop: true
            }
        );
        assert!(cx.debug_bounds(QUESTION).is_none());
    }
}

#[gpui::test]
fn the_row_that_asks_is_in_sight_as_the_settings_open(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    cx.simulate_resize(size(px(1200.), px(400.)));
    cx.update(|w, cx| w.dispatch_action(Box::new(keys::TurnOff(Terminal)), cx));
    cx.run_until_parked();
    busy(&app, Terminal, cx);
    assert!(cx.debug_bounds(QUESTION).is_some());
    let row = cx.debug_bounds("feature Terminal").unwrap();
    let list = cx.debug_bounds("features").unwrap();
    assert!(
        row.top() >= list.top() && row.bottom() <= list.bottom(),
        "{row:?} {list:?}"
    );
}

#[gpui::test]
fn a_question_belongs_to_this_press_in_this_section(cx: &mut TestAppContext) {
    for leave in ["section", "close", "other", "off"] {
        let (app, cx) = setup(cx, snapshot(1));
        key(cx, "ctrl-, ctrl-, enter");
        assert_eq!(app.call().1, Call::LookForAccounts);
        busy(&app, Subagents, cx);
        assert!(cx.debug_bounds(QUESTION).is_some());
        match leave {
            "section" | "close" => {
                if leave == "close" {
                    key(cx, "escape ctrl-, ctrl-,");
                } else {
                    key(cx, "ctrl-, ctrl-, ctrl-, ctrl-,");
                    assert_eq!(app.call().1, Call::Dictation);
                    key(cx, "ctrl-,");
                    assert_eq!(app.call().1, Call::Translation);
                    key(cx, "ctrl-,");
                    assert_eq!(app.call().1, Call::AgentHint);
                    key(cx, "ctrl-, ctrl-,");
                    assert_eq!(app.call().1, Call::LinkSyncSettings);
                    key(cx, "ctrl-, ctrl-, ctrl-,");
                }
                assert_eq!(app.call().1, Call::LookForAccounts);
            }
            "other" => {
                key(cx, "down enter");
                let (id, call) = app.call();
                assert_eq!(
                    call,
                    Call::Switch {
                        feature: Background,
                        on: false,
                        stop: false
                    }
                );
                app.reply(id, Reply::Done, cx);
                key(cx, "home");
            }
            _ => {
                app.push(off(&[Subagents]), cx);
                assert!(cx.debug_bounds(QUESTION).is_none());
                app.push(off(&[]), cx);
            }
        }
        assert!(cx.debug_bounds(QUESTION).is_none(), "{leave}");
        key(cx, "space");
        busy(&app, Subagents, cx);
        assert!(cx.debug_bounds(QUESTION).is_some());
    }
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_menu_that_needs_an_answer_opens_the_row_with_the_question(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    menu(cx, "show Terminal", "down enter");
    busy(&app, Terminal, cx);
    assert!(cx.debug_bounds(QUESTION).is_some());
    focused(cx, context::FEATURES);
    assert!(app.sent.is_empty());
    key(cx, "enter");
    assert_eq!(
        app.call().1,
        Call::Switch {
            feature: Terminal,
            on: false,
            stop: true
        }
    );
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_denied_terminal_switch_shows_the_reason_without_offering_to_stop_claude(
    cx: &mut TestAppContext,
) {
    let (app, cx) = open(cx);
    menu(cx, "show Terminal", "down enter");
    let switch = Call::Switch {
        feature: Terminal,
        on: false,
        stop: false,
    };
    let (id, call) = app.call();
    assert_eq!(call, switch);
    refused(&app, id, cx);
    focused(cx, context::FEATURES);
    assert!(cx.debug_bounds("No change.").is_some());
    key(cx, "enter");
    assert_eq!(app.call().1, switch);
}

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn a_late_question_leaves_the_new_title_alone(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    menu(cx, "show Terminal", "down enter");
    key(cx, "f2 n e w");
    busy(&app, Terminal, cx);
    focused(cx, context::RENAME);
    key(cx, "enter");
    assert_eq!(
        app.call().1,
        Call::Rename {
            thread: ONE,
            title: "new".into()
        }
    );
}

const FOUR: &str = "down down down down ";

#[gpui::test]
#[cfg_attr(not(target_os = "linux"), ignore = "the system draws the menu")]
fn the_folder_pill_and_continue_have_the_menu_too(cx: &mut TestAppContext) {
    let (app, cx) = open(cx);
    key(cx, "ctrl-n");
    loop {
        let (id, call) = next_call(&app.sent);
        if matches!(call, Call::InRepository { .. }) {
            app.reply(id, Reply::InRepository(true), cx);
            break;
        }
    }
    // The one for the place has four rows of its own first.
    for (button, feature, own) in [("continue", Continue, ""), ("start", Worktree, FOUR)] {
        assert!(place(cx, button).is_some());
        menu(cx, button, &format!("{own}down enter"));
        focused(cx, context::COMPOSER);
        let (id, call) = app.call();
        assert_eq!(
            call,
            Call::Switch {
                feature,
                on: false,
                stop: false
            }
        );
        refused(&app, id, cx);
        assert!(place(cx, button).is_some());
        menu(cx, button, &format!("{own}down down enter"));
        focused(cx, context::FEATURES);
        key(cx, "escape");
        focused(cx, context::COMPOSER);
    }
}
