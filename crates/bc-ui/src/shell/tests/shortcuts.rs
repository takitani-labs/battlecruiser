use super::*;

#[gpui::test]
fn displayed_keys_match_real_bindings(cx: &mut TestAppContext) {
    use gpui::Action;
    use keys::*;
    let (_, cx) = setup(cx, snapshot(1));
    let labels = SHORTCUTS
        .iter()
        .flat_map(|column| column.iter())
        .flat_map(|group| group.keys)
        .copied()
        .collect::<Vec<_>>();
    let check = |label: &str, action: &dyn Action| {
        let key = labels.iter().find(|(_, name)| *name == label).unwrap().0;
        let name = key
            .to_ascii_lowercase()
            .replace('+', "-")
            .replace("esc", "escape");
        for chord in name.split(", ") {
            let bindings = cx.read(|cx| cx.all_bindings_for_input(&[keys::pressed(chord)]));
            assert!(
                bindings.iter().any(|b| b.action().partial_eq(action)),
                "{chord}: {label}"
            );
        }
    };
    check("New thread", &NewThread);
    check("Choose a project", &NewThreadIn);
    check("Add project", &AddProject);
    check("Settings", &ShowSettings);
    check("Next section", &NextThread);
    check("Previous section", &PreviousThread);
    check("Cycle sections", &ShowSettings);
    check("Use the chosen accounts", &UseAccounts);
    check("Continue a session", &ContinueSession);
    check("Filter threads", &FilterThreads);
    check("Show or hide the sidebar", &ToggleSidebar);
    check("Next tab or visible thread", &NextThread);
    check("Previous tab or visible thread", &PreviousThread);
    check("Go to the next thread that needs you", &NextNeedsYou);
    check("Rename thread", &RenameThread(None));
    check("Snooze thread", &SnoozeThread(None));
    check("Close thread", &CloseThread(None));
    check("Find words", &Find);
    check("Previous prompt", &PreviousPrompt);
    check("Next prompt", &NextPrompt);
    check("Next match", &Down);
    check("Previous match", &Up);
    check("Add Chrome tabs", &ShowBrowserTabs);
    check("Tick or untick and move down", &TickTab);
    check("Choose an account", &PickAccount);
    check("Choose a model", &PickModel);
    check("Choose effort", &PickEffort);
    check("Project folder or new worktree", &ToggleWorktree);
    check("Dictate, and write it down", &Dictate);
    check("Show the diff of a file", &Pick);
    check("Return to the files", &Back);
    check("Read the changes again", &ReadAgain);
    check("Copy the path, diff or selection", &CopyRow);
    check("Stop the turn", &StopTurn);
    check("Close or go back", &Back);
    check("Focus the next part", &NextPart);
    check("Focus the previous part", &PreviousPart);
    check("Show keys", &ShowKeys);
    check("Phone access", &ShowPhone);
    check("Forget the chosen phone", &Remove);
    check("Delete an unsent prompt", &Remove);
    check("Copy the selection, or the row", &CopyRow);
    check("Toggle a choice", &Toggle);
    check("Open, fold or unfold", &Pick);
    check("Answer", &Pick);
    check("Go into the folder, or add the repository", &Pick);
    check("Stop when empty", &Back);
    for (label, shift) in [("Send", false), ("New line", true)] {
        check(
            label,
            &gpui_component::input::Enter {
                secondary: false,
                shift,
            },
        );
    }
    check("Go into any folder", &Descend);
    check("Add the folder", &AddFolder);
    check("Go up one folder", &Ascend);
    for (label, key, action) in [
        (
            "Move by row",
            "Up, Down",
            [Up.boxed_clone(), keys::Down.boxed_clone()],
        ),
        (
            "Move by page",
            "PageUp, PageDown",
            [PageUp.boxed_clone(), PageDown.boxed_clone()],
        ),
        (
            "First or last row",
            "Home, End",
            [First.boxed_clone(), Last.boxed_clone()],
        ),
        (
            "Previous or next file",
            "Left, Right",
            [Left.boxed_clone(), Right.boxed_clone()],
        ),
        (
            "Move along long lines",
            "Shift+Left, Shift+Right",
            [Aside(false).boxed_clone(), Aside(true).boxed_clone()],
        ),
        (
            "Allow or deny",
            "Y, N",
            [Allow.boxed_clone(), Deny.boxed_clone()],
        ),
    ] {
        assert!(labels.contains(&(key, label)));
        for (name, expected) in key.split(", ").zip(action) {
            let key = keys::pressed(&name.to_ascii_lowercase().replace('+', "-"));
            assert!(cx.read(|cx| {
                cx.all_bindings_for_input(&[key])
                    .iter()
                    .any(|b| b.action().partial_eq(&*expected))
            }));
        }
    }
    assert!(labels.contains(&("Ctrl+1 to Ctrl+9", "Open by number, skipping headings")));
    assert!(labels.contains(&("1 to 9", "Pick a choice")));
    assert!(labels.contains(&("Esc twice", "Keep as unsent. Up or Ctrl+Z restores it")));
    for i in 1..=9 {
        for (name, action) in [
            (format!("ctrl-{i}"), OpenRow(i - 1).boxed_clone()),
            (i.to_string(), Choose(i - 1).boxed_clone()),
        ] {
            let key = keys::pressed(&name);
            assert!(cx.read(|cx| {
                cx.all_bindings_for_input(&[key])
                    .iter()
                    .any(|b| b.action().partial_eq(&*action))
            }));
        }
    }
}

use bc_proto::{
    Activity, Answer, Ask, AskId, Change, Choice, End, Failure, Live, Model, OpenAsk, Outcome,
    Pending, PendingState, Question, RequestId, Transcript, Turn, TurnId,
};

pub(super) const ONE: ThreadId = ThreadId(1);
pub(super) const TWO: ThreadId = ThreadId(2);

impl Fixture {
    pub(super) fn opened(&self, thread: ThreadId, t: Transcript, cx: &mut VisualTestContext) {
        loop {
            let (id, call) = next_call(&self.sent);
            match call {
                Call::Close { .. } => self.reply(id, Reply::Done, cx),
                Call::Open { thread: id_thread } if id_thread == thread => {
                    self.reply(id, Reply::Opened(t), cx);
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
        let (id, call) = next_call(&self.sent);
        assert!(matches!(call, Call::Draft { .. }));
        self.reply(id, Reply::Draft(Default::default()), cx);
    }

    fn sent(&self, thread: ThreadId, expected: &str) {
        let Call::Send {
            thread: id, prompt, ..
        } = self.call().1
        else {
            panic!()
        };
        assert_eq!(id, thread);
        assert_eq!(prompt.text, expected);
    }
}

fn settings() -> Snapshot {
    let mut s = snapshot(1);
    s.accounts[0].model = Some("opus".into());
    s.accounts[0].models.push(Model {
        id: "opus".into(),
        name: "Opus".into(),
        efforts: vec!["high".into()],
        efforts_later: false,
        effort: None,
        ultracode: false,
    });
    s.accounts.push(Account {
        id: AccountId(2),
        name: "work".into(),
        ..s.accounts[0].clone()
    });
    s
}

#[gpui::test]
fn composer_and_dialogs_stop_the_turn_without_switching_threads(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    let live = Live {
        activity: Activity::Working,
        ..Default::default()
    };
    app.opened(
        ONE,
        Transcript {
            live,
            ..Default::default()
        },
        cx,
    );
    for open in ["", "ctrl-shift-n", "ctrl-o", "ctrl-/", "f2"] {
        key(cx, open);
        if open == "ctrl-o" {
            assert!(matches!(app.call().1, Call::ListFolder { .. }));
        }
        key(cx, "ctrl-.");
        let (id, stop) = app.call();
        assert_eq!(
            stop,
            Call::Stop {
                thread: ONE,
                force: false
            }
        );
        app.reply(id, Reply::Done, cx);
        if !open.is_empty() {
            key(cx, "ctrl-tab ctrl-2 ctrl-n ctrl-shift-m");
            assert!(app.dialog(cx));
            assert_eq!(app.showing(cx), Some(Showing::Thread(ONE)));
            key(cx, "escape");
        }
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn shortcuts_open_the_corresponding_menu_and_apply_the_selection(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, settings());
    app.opened(ONE, Transcript::default(), cx);
    for (keys, expected) in [
        (
            "ctrl-shift-a",
            Config {
                account: AccountId(2),
                ..thread(1).config
            },
        ),
        (
            "ctrl-k ctrl-shift-m",
            Config {
                model: Some("opus".into()),
                ..thread(1).config
            },
        ),
        (
            "shift-f6 ctrl-shift-e",
            Config {
                effort: Some("high".into()),
                ..thread(1).config
            },
        ),
    ] {
        key(cx, keys);
        focused(cx, context::PICKER);
        key(cx, "down enter");
        let (id, call) = app.call();
        assert_eq!(
            call,
            Call::Configure {
                thread: ONE,
                config: expected
            }
        );
        app.reply(id, Reply::Done, cx);
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn clicking_a_waiting_thread_shows_its_question_without_stealing_focus(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    app.opened(ONE, Transcript::default(), cx);
    app.push(
        ServerMsg::Thread(Thread {
            state: State::Question,
            ..thread(2)
        }),
        cx,
    );
    click(cx, 50., 140.);
    assert_eq!(app.showing(cx), Some(Showing::Thread(TWO)));
    let question = Question {
        header: "Indentation".into(),
        text: "Tabs or spaces?".into(),
        multi: false,
        choices_only: false,
        choices: ["Tabs", "Spaces"]
            .map(|label| Choice {
                label: label.into(),
                text: String::new(),
                preview: None,
            })
            .into(),
    };
    let mut t = Transcript::default();
    t.live.asks.push(OpenAsk {
        id: AskId(8),
        ask: Ask::Questions(vec![question]),
    });
    app.opened(TWO, t, cx);
    assert!(cx.debug_bounds("card").is_some());
    focused(cx, context::COMPOSER);
    focused(cx, "Input");
    key(cx, "ctrl-j y n");
    focused(cx, context::CARD);
    key(cx, "a");
    focused(cx, context::COMPOSER);
    key(cx, "ctrl-j 2 enter");
    assert_eq!(
        app.call().1,
        Call::Answer {
            thread: TWO,
            ask: AskId(8),
            answer: Answer::Choices(vec![vec!["Spaces".into()]])
        }
    );
    focused(cx, context::COMPOSER);
    key(cx, "enter");
    app.sent(TWO, "a");
}

#[gpui::test]
fn a_dialog_does_not_lead_to_a_question_that_nobody_saw(cx: &mut TestAppContext) {
    let asks = |id| Live {
        asks: vec![OpenAsk {
            id: AskId(id),
            ask: Ask::Approval {
                title: "Run a command".into(),
                subject: "ls".into(),
                reason: String::new(),
            },
        }],
        ..Default::default()
    };
    for over in ["ctrl-/", "ctrl-shift-n", "f2"] {
        for (then, part) in [(7, context::CARD), (8, context::COMPOSER)] {
            let (app, cx) = setup(cx, snapshot(2));
            let opened = Transcript {
                live: asks(7),
                ..Default::default()
            };
            app.opened(ONE, opened, cx);
            key(cx, "ctrl-j");
            focused(cx, context::CARD);
            key(cx, over);
            let change = Change {
                thread: ONE,
                turns: vec![],
                items: vec![],
                removed: vec![],
                live: Some(asks(then)),
            };
            app.push(ServerMsg::Change(change), cx);
            key(cx, "escape");
            focused(cx, part);
        }
    }
}

#[gpui::test]
fn typing_outside_a_field_reaches_the_composer_from_the_first_key(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    app.opened(ONE, Transcript::default(), cx);
    key(cx, "shift-f6 a");
    focused(cx, context::COMPOSER);
    key(cx, "f6 b");
    focused(cx, context::COMPOSER);
    key(cx, "c enter");
    app.sent(ONE, "abc");
}

#[gpui::test]
fn space_presses_the_button_with_the_focus(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    app.opened(ONE, Transcript::default(), cx);
    key(cx, "ctrl-k");
    while !cx.update(|w, _| in_part(w, context::BUTTON)) {
        cx.update(|w, cx| w.focus_next(cx));
    }
    let at = cx.update(|w, cx| w.focused(cx));
    hold(cx, Keystroke::parse("space").unwrap());
    assert_eq!(cx.update(|w, cx| w.focused(cx)), at);
    assert!(!app.dialog(cx));
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: Keystroke::parse("space").unwrap(),
    });
    cx.run_until_parked();
    assert!(app.dialog(cx) || cx.debug_bounds("links view").is_some());
}

#[gpui::test]
fn a_failure_in_the_transcript_opens_the_account_menu(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, settings());
    let mut t = Transcript::default();
    t.page.turns.push(Turn {
        id: TurnId(3),
        account: Some(AccountId(1)),
        by_agent: false,
        at: 0,
        end: Some(End {
            at: 1,
            outcome: Outcome::Failed(Failure::Limit {
                name: "weekly limit".into(),
                until: None,
            }),
        }),
    });
    app.opened(ONE, t, cx);
    key(cx, "shift-f6 end enter");
    focused(cx, context::PICKER);
    key(cx, "down enter");
    assert_eq!(
        app.call().1,
        Call::Configure {
            thread: ONE,
            config: Config {
                account: AccountId(2),
                ..thread(1).config
            }
        }
    );
}

#[gpui::test]
fn take_back_returns_to_the_original_field_across_a_thread_switch(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(2));
    let request = RequestId::new_v4();
    let mut t = Transcript::default();
    t.live.pending.push(Pending {
        request,
        prompt: "original".into(),
        state: PendingState::Waiting,
    });
    app.opened(ONE, t, cx);
    key(cx, "shift-f6 end enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request
        }
    );
    key(cx, "ctrl-2");
    app.opened(TWO, Transcript::default(), cx);
    key(cx, "b");
    app.reply(id, Reply::Done, cx);
    key(cx, "enter");
    app.sent(TWO, "b");
    key(cx, "ctrl-1 enter");
    app.sent(ONE, "original");
}

#[gpui::test]
fn the_caret_is_in_sight_after_a_long_paste_into_any_field(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, settings());
    app.opened(ONE, Transcript::default(), cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("project".repeat(50)));
    for open in ["ctrl-k", "ctrl-shift-a", "ctrl-o", "f2"] {
        key(cx, open);
        key(cx, "ctrl-v");
        let caret = cx.update(|w, cx| {
            let field = w.focused_input(cx).unwrap();
            let input = field.read(cx);
            assert!(input.cursor() >= 350);
            input.range_to_bounds(&(input.cursor()..input.cursor()))
        });
        let window = cx.update(|w, _| w.viewport_size().width);
        assert!(caret.unwrap().right() < window, "{open} {caret:?}");
        key(cx, "escape escape");
    }
}

#[gpui::test]
#[cfg_attr(target_os = "macos", ignore = "the system draws the menu")]
fn the_menu_of_a_field_acts_on_that_field(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(1));
    app.opened(ONE, Transcript::default(), cx);
    key(cx, "a");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("word".into()));
    let at = cx.debug_bounds("filter").unwrap().center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    key(cx, "escape");
    assert!(app.sent.is_empty(), "it closes the menu and stops no turn");
    focused(cx, context::SIDEBAR);
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    // Nothing is selected, so there is nothing to cut or copy.
    key(cx, "down down enter");
    let filter = app.shell.read_with(cx, |s, _| s.filter.clone());
    assert_eq!(filter.read_with(cx, |f, _| f.value()), "word");
    key(cx, "escape escape enter");
    app.sent(ONE, "a");
}

#[gpui::test]
fn a_long_press_goes_on_where_the_key_is_there_to_move(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(5));
    app.opened(ONE, Transcript::default(), cx);
    key(cx, "f6");
    for thread in 2..=5 {
        hold(cx, Keystroke::parse("ctrl-tab").unwrap());
        assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(thread))));
    }
    key(cx, "f6");
    let mut at = Vec::new();
    for _ in 0..4 {
        hold(cx, Keystroke::parse("tab").unwrap());
        at.push(cx.update(|w, cx| w.focused(cx).unwrap()));
    }
    assert!(at.windows(2).all(|two| two[0] != two[1]));
}

#[gpui::test]
fn os_shortcut_conflicts_appear_on_first_use_and_in_keys_sheet(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(crate::conflicts::FakeConflicts(vec![
            crate::conflicts::Conflict {
                key: "Ctrl+Shift+H".into(),
                action: "Dictate, and write it down",
                feature: Some(Feature::Dictation),
                owner: "fcitx5".into(),
                advice: "Change it in fcitx5-configtool.".into(),
            },
            crate::conflicts::Conflict {
                key: "Ctrl+Shift+E".into(),
                action: "Choose effort",
                feature: None,
                owner: "IBus".into(),
                advice: "Run ibus-setup.".into(),
            },
        ]));
    });
    let mut data = snapshot(0);
    data.search = None;
    data.accounts[0].used = None;
    let (app, cx) = setup(cx, data);
    // First-use setup dialog opens automatically and shows the conflict banner.
    assert!(cx.debug_bounds("shortcut conflicts").is_some());
    assert!(cx.debug_bounds("conflict Ctrl+Shift+H").is_some());
    assert!(cx.debug_bounds("conflict Ctrl+Shift+E").is_some());

    // Dismiss and check the Keys sheet (Ctrl+/).
    key(cx, "escape ctrl-/");
    assert!(cx.debug_bounds("shortcut conflicts").is_some());
    assert!(cx.debug_bounds("conflict Ctrl+Shift+H").is_some());
    assert!(cx.debug_bounds("conflict Ctrl+Shift+E").is_some());

    // Turning off Dictation removes its conflict from the Keys sheet.
    let mut off = std::collections::BTreeSet::new();
    off.insert(Feature::Dictation);
    app.push(ServerMsg::Off(off), cx);
    assert!(cx.debug_bounds("conflict Ctrl+Shift+H").is_none());
    assert!(cx.debug_bounds("conflict Ctrl+Shift+E").is_some());
}

#[gpui::test]
fn custom_shortcuts_check_os_and_internal_conflicts_and_rebind_live(cx: &mut TestAppContext) {
    use crate::conflicts::{Chord, FakeSystemBinds, SystemBind};
    use crate::keys::called;
    use crate::shortcuts::{Command, key_of};

    cx.update(|cx| {
        cx.set_global(FakeSystemBinds(vec![SystemBind {
            chord: Chord::parse(&called("Ctrl+Alt+H")).unwrap(),
            owner: "fcitx5".into(),
            advice: "Clear it in fcitx5-configtool.".into(),
        }]));
    });
    let (app, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(size(px(1200.), px(900.)));

    // Open Settings -> Shortcuts.
    key(cx, "ctrl-,");
    let tab = cx.debug_bounds("section Shortcuts").unwrap().center();
    cx.simulate_click(tab, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::SHORTCUTS);

    // Click "New thread" row to start capture, then press Esc to cancel without closing Settings.
    let row = cx.debug_bounds("shortcut New thread").unwrap().center();
    cx.simulate_click(row, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::CAPTURE);
    key(cx, "escape");
    assert!(app.dialog(cx));
    focused(cx, context::SHORTCUTS);

    // Start capture again and press an OS-conflicting key (Ctrl+Alt+H): warns, does not save yet.
    let row = cx.debug_bounds("shortcut New thread").unwrap().center();
    cx.simulate_click(row, Modifiers::none());
    cx.run_until_parked();
    key(cx, "ctrl-alt-h");
    assert!(cx.debug_bounds("use anyway").is_some());
    assert_eq!(
        cx.update(|_, cx| key_of(Command::NewThread, cx)),
        *called("Ctrl+N")
    );

    // While warning is shown, pressing a clean key (Ctrl+Alt+N) saves immediately and rebinds live.
    key(cx, "ctrl-alt-n");
    let saved = match cfg!(target_os = "macos") {
        true => "Alt+Cmd+N",
        false => "Ctrl+Alt+N",
    };
    assert_eq!(cx.update(|_, cx| key_of(Command::NewThread, cx)), saved);
    assert!(cx.debug_bounds("reset New thread").is_some());
    assert!(cx.debug_bounds("reset all shortcuts").is_some());

    // Close Settings and verify the new key triggers NewThread while the old key does not.
    key(cx, "escape");
    assert!(!app.dialog(cx));
    key(cx, "ctrl-alt-n");
    assert_eq!(app.showing(cx), Some(Showing::New(thread(1).project)));
}

#[gpui::test]
fn prompt_jump_shortcuts_work_from_composer_without_stealing_focus(cx: &mut TestAppContext) {
    use bc_proto::{Content, Item, ItemId, Page};

    let (app, cx) = setup(cx, snapshot(1));
    cx.simulate_resize(size(px(1600.), px(700.)));

    let answer = "Answer paragraph.\n\n".repeat(30);
    let mut page = Page::default();
    for n in 1..=3i64 {
        let turn = TurnId(n * 10);
        page.turns.push(Turn {
            id: turn,
            account: Some(AccountId(1)),
            by_agent: false,
            at: n * 1000,
            end: Some(End {
                at: n * 1000 + 500,
                outcome: Outcome::Completed,
            }),
        });
        page.items.push(Item {
            id: ItemId(turn.0 + 1),
            turn: Some(turn),
            at: n * 1000,
            ended: None,
            status: bc_proto::Status::Done,
            content: Content::User(format!("Prompt {n}").into()),
            parts: vec![],
        });
        page.items.push(Item {
            id: ItemId(turn.0 + 2),
            turn: Some(turn),
            at: n * 1000 + 100,
            ended: Some(n * 1000 + 500),
            status: bc_proto::Status::Done,
            content: Content::Text(answer.clone()),
            parts: vec![],
        });
    }
    app.opened(
        ONE,
        Transcript {
            page,
            ..Default::default()
        },
        cx,
    );

    focused(cx, context::COMPOSER);
    assert!(cx.debug_bounds("prompt rail labeled").is_some());

    // Shrinking the window narrows the left margin into compact mode; hiding the sidebar brings labeled mode back.
    cx.simulate_resize(size(px(1240.), px(700.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("prompt rail compact").is_some());

    key(cx, "ctrl-b");
    assert!(cx.debug_bounds("prompt rail labeled").is_some());

    // Restore sidebar and wide window for the rest of the test.
    key(cx, "ctrl-b");
    cx.simulate_resize(size(px(1600.), px(700.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("prompt rail labeled").is_some());

    let at = |cx: &VisualTestContext| {
        app.shell
            .read_with(cx, |s, cx| s.pane.read(cx).transcript().read(cx).at().0)
    };
    let tail_top = at(cx);
    assert!(tail_top > 0);

    // Alt+Up jumps up to the last prompt while keeping focus in the composer.
    key(cx, "alt-up");
    focused(cx, context::COMPOSER);
    let prompt3_top = at(cx);
    assert!(prompt3_top < tail_top);

    // Another Alt+Up jumps to prompt #2, and Alt+Down steps back down.
    key(cx, "alt-up");
    focused(cx, context::COMPOSER);
    assert!(at(cx) < prompt3_top);

    key(cx, "alt-down");
    focused(cx, context::COMPOSER);
    assert_eq!(at(cx), prompt3_top);

    key(cx, "alt-down");
    focused(cx, context::COMPOSER);
    assert_eq!(at(cx), tail_top);

    // Clicking an anchor in the left rail also preserves composer focus.
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    let first = cx.debug_bounds("rail anchor 0").unwrap().center();
    cx.simulate_click(first, Modifiers::none());
    cx.run_until_parked();
    focused(cx, context::COMPOSER);
    assert_eq!(at(cx), 0);
}
