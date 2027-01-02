use super::*;
use bc_proto::{Feature, Interactive, terminal::Call as Pty};

#[gpui::test]
fn claude_terminal_and_split_share_a_view_and_keep_the_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    assert!(ui.cx.debug_bounds("Native").is_none());
    assert!(ui.cx.debug_bounds("screen").is_none());
    ui.keys("a b");
    ui.update(|p, w, cx| p.choose_view(AgentView::Split, w, cx));
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Interact {
            place: Place::Thread(ONE),
            config: config(1),
            worktree: false
        }
    );
    ui.reply(id, Ok(Reply::Thread(ONE)));
    let instance = RequestId::new_v4();
    ui.live(Live {
        interactive: Some(Interactive {
            instance,
            ready: true,
            detached: false,
            recorded: false,
            prompt: None,
        }),
        ..Default::default()
    });
    assert!(ui.cx.debug_bounds("read-only transcript").is_some());
    let terminal = ui.update(|pane, _, _| pane.terminal.clone().unwrap());
    assert!(ui.update(|_, w, cx| terminal.focus_handle(cx).is_focused(w)));
    ui.update(|p, w, cx| p.choose_view(AgentView::Terminal, w, cx));
    assert!(ui.cx.debug_bounds("read-only transcript").is_none());
    assert!(ui.cx.debug_bounds("screen").is_some());
    ui.update(|p, w, cx| p.choose_view(AgentView::Split, w, cx));
    assert_eq!(
        ui.update(|pane, _, _| pane.terminal.clone()),
        Some(terminal)
    );
    ui.update(|p, w, cx| p.send(w, cx));
    ui.live(Live::default());
    assert!(ui.cx.debug_bounds("screen").is_none());
    assert_eq!(ui.text(), "ab");
    let mut attached = 0;
    while !ui.calls.is_empty() {
        let (_, call) = next_call(&ui.calls);
        match call {
            Call::AgentTerminal {
                instance: key,
                call,
            } => {
                assert_eq!(key, instance);
                if let Pty::Show(_) = call {
                    attached += 1;
                }
                assert!(!matches!(call, Pty::Open(_) | Pty::End));
            }
            Call::SaveDraft { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(attached, 1);
}

#[gpui::test]
fn new_interactive_threads_require_an_enabled_account_and_terminal(cx: &mut TestAppContext) {
    let mut data = shell();
    data.projects[0].config = Some(config(1));
    data.accounts.truncate(1);
    data.in_worktrees = true;
    let mut ui = Ui::new(cx, data);
    ui.show(NEW);
    ui.draft("not sent");
    ui.click("agent view");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Interact {
            place: Place::NewIn(PROJECT),
            config: config(1),
            worktree: true
        }
    );
    ui.error(id, ErrorCode::Denied);
    assert_eq!(ui.text(), "not sent");
    ui.push(ServerMsg::Off([Feature::Terminal].into_iter().collect()));
    assert!(ui.cx.debug_bounds("agent view").is_none());
    ui.push(ServerMsg::Off(Default::default()));
    let mut other = shell().accounts[0].clone();
    for engine in [
        "codex",
        "kimi",
        "grok",
        "antigravity",
        "gemini",
        "opencode",
        "muse",
    ] {
        other.engine = engine.into();
        ui.push(ServerMsg::Account(other.clone()));
        assert!(ui.cx.debug_bounds("agent view").is_some(), "{engine}");
        assert!(ui.cx.debug_bounds("Split").is_none(), "{engine}");
    }
    other.used = Some(false);
    ui.push(ServerMsg::Account(other));
    assert!(ui.cx.debug_bounds("agent view").is_none());
}

#[gpui::test]
fn a_first_send_starts_the_selected_view_only_once_and_keeps_the_worktree(cx: &mut TestAppContext) {
    for view in AgentView::ALL {
        let mut data = shell();
        data.projects[0].config = Some(config(1));
        data.in_worktrees = true;
        let mut ui = Ui::new(cx, data);
        ui.update(|p, _, _| p.default_view = view);
        ui.show(NEW);
        ui.draft("first message");
        assert!(ui.cx.debug_bounds("agent view").is_some());
        for other in AgentView::ALL {
            assert!(ui.cx.debug_bounds(other.name()).is_none());
        }
        ui.keys("enter enter");
        let (id, call) = ui.next();
        let first = match call {
            Call::Start {
                prompt,
                worktree: true,
                ..
            } if view == AgentView::Native => prompt,
            Call::StartInteractive {
                prompt,
                worktree: true,
                ..
            } if view != AgentView::Native => prompt,
            other => panic!("{other:?}"),
        };
        assert_eq!(first.text, "first message");
        assert!(ui.calls.is_empty());
        ui.reply(id, Ok(Reply::Thread(ONE)));
        let live = if view == AgentView::Native {
            Live::default()
        } else {
            terminal_live()
        };
        ui.opened(bc_proto::Transcript {
            live,
            ..Default::default()
        });
        ui.draft("");
        assert_eq!(ui.update(|p, _, cx| p.agent_view(cx)), view);
        assert_eq!(ui.text(), "");
        assert_eq!(
            ui.cx.debug_bounds("field").is_some(),
            matches!(view, AgentView::Native | AgentView::Hybrid)
        );
    }
}

#[gpui::test]
fn turning_terminal_off_keeps_the_native_send_path(cx: &mut TestAppContext) {
    let mut data = shell();
    data.projects[0].config = Some(config(1));
    data.off.insert(Feature::Terminal);
    let mut ui = Ui::new(cx, data);
    ui.update(|p, _, _| p.default_view = AgentView::Hybrid);
    ui.show(NEW);
    ui.draft("first message");
    assert!(ui.cx.debug_bounds("agent view").is_none());
    ui.keys("enter");
    assert!(matches!(ui.next().1, Call::Start { .. }));
}

#[gpui::test]
fn opening_split_moves_the_pane_to_the_new_thread_without_sending_the_project_draft(
    cx: &mut TestAppContext,
) {
    use bc_proto::terminal::{Frame, Input, Key, Update};
    let mut data = shell();
    data.projects[0].config = Some(config(1));
    let mut ui = Ui::new(cx, data);
    ui.show(NEW);
    ui.draft("keep this in New");
    ui.update(|p, w, cx| p.choose_view(AgentView::Split, w, cx));
    let (id, call) = ui.next();
    assert!(matches!(
        call,
        Call::Interact {
            place: Place::NewIn(PROJECT),
            ..
        }
    ));
    ui.reply(id, Ok(Reply::Thread(ONE)));
    assert_eq!(ui.update(|p, _, _| p.showing()), Some(Showing::Thread(ONE)));
    let instance = RequestId::new_v4();
    ui.opened(bc_proto::Transcript {
        live: Live {
            interactive: Some(Interactive {
                instance,
                ready: true,
                detached: false,
                recorded: false,
                prompt: None,
            }),
            ..Default::default()
        },
        ..Default::default()
    });
    ui.draft("");
    assert!(ui.cx.debug_bounds("new-thread").is_none());
    assert!(ui.cx.debug_bounds("read-only transcript").is_some());
    assert!(ui.update(|p, w, cx| p.terminal.as_ref().unwrap().focus_handle(cx).is_focused(w)));
    let (id, call) = ui.next();
    let Call::AgentTerminal {
        instance: key,
        call: Pty::Show(size),
    } = call
    else {
        panic!("{call:?}");
    };
    assert_eq!(key, instance);
    ui.reply(
        id,
        Ok(Reply::Terminal(Update {
            frame: Frame {
                size,
                ..Default::default()
            },
            rows: vec![],
        })),
    );
    ui.keys("a enter");
    assert_eq!(ui.text(), "");
    ui.show(NEW);
    let mut enters = 0;
    while !ui.calls.is_empty() {
        let (id, call) = next_call(&ui.calls);
        match call {
            Call::Draft {
                place: Place::NewIn(PROJECT),
            } => {
                ui.reply(id, Ok(Reply::Draft("keep this in New".into())));
            }
            Call::AgentTerminal {
                instance: key,
                call,
            } => {
                assert_eq!(instance, key);
                if matches!(
                    call,
                    Pty::Input(Input::Key {
                        key: Key::Enter,
                        ..
                    })
                ) {
                    enters += 1;
                }
            }
            Call::Close { .. } | Call::Seen { .. } | Call::InRepository { .. } => {}
            other => panic!("unexpected call: {other:?}"),
        }
    }
    assert_eq!(enters, 1);
    assert_eq!(ui.text(), "keep this in New");
}

fn terminal_live() -> Live {
    Live {
        interactive: Some(Interactive {
            instance: RequestId::new_v4(),
            ready: true,
            detached: false,
            recorded: false,
            prompt: None,
        }),
        ..Default::default()
    }
}

#[gpui::test]
fn a_new_thread_waits_for_translation_before_changing_modes(cx: &mut TestAppContext) {
    let mut data = shell();
    data.projects[0].config = Some(config(1));
    let mut ui = Ui::new(cx, data);
    ui.show(NEW);
    ui.draft("hello");
    ui.push(ServerMsg::TranslationFlags(bc_proto::TranslationFlags {
        on_dictation: false,
        on_send: true,
    }));
    ui.keys("enter");
    let (id, call) = ui.next();
    assert!(matches!(call, Call::Translate { .. }));
    ui.update(|p, w, cx| p.choose_view(AgentView::Split, w, cx));
    ui.update(|p, w, cx| p.choose_view(AgentView::Terminal, w, cx));
    ui.reply(id, Ok(Reply::Translated("translated".into())));
    let mut starts = vec![];
    while !ui.calls.is_empty() {
        match next_call(&ui.calls).1 {
            Call::SaveDraft { .. } | Call::KeepUnsent { .. } => {}
            Call::Start { prompt, .. } => starts.push(prompt.text),
            other => panic!("unexpected call: {other:?}"),
        }
    }
    assert_eq!(starts, ["translated"]);
}

#[gpui::test]
fn terminal_ownership_cancels_pending_translation_and_ignores_shortcuts(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.push(ServerMsg::TranslationFlags(bc_proto::TranslationFlags {
        on_dictation: false,
        on_send: true,
    }));
    ui.keys("a enter");
    let (id, call) = ui.next();
    assert!(matches!(call, Call::Translate { .. }));
    ui.live(terminal_live());
    assert!(ui.cx.debug_bounds("transcript status").is_none());
    ui.reply(id, Ok(Reply::Translated("too late".into())));
    ui.update(|p, w, cx| p.focus_transcript(w, cx));
    ui.keys("ctrl-shift-h ctrl-shift-k");
    ui.live(Live::default());
    assert_eq!(ui.text(), "a");
    while !ui.calls.is_empty() {
        let (_, call) = next_call(&ui.calls);
        assert!(
            matches!(
                call,
                Call::AgentTerminal { .. } | Call::SaveDraft { .. } | Call::Seen { .. }
            ),
            "{call:?}"
        );
    }
}

#[gpui::test]
fn recording_blocks_the_handoff_and_another_window_stops_the_microphone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("a ctrl-shift-h");
    let (id, call) = ui.next();
    assert_eq!(call, Call::Listen);
    ui.reply(id, Ok(Reply::Done));
    let (hear, call) = ui.next();
    assert_eq!(call, Call::Hear);
    ui.update(|p, w, cx| p.choose_view(AgentView::Terminal, w, cx));
    assert!(ui.cx.debug_bounds("recording bar").is_some());
    ui.live(terminal_live());
    assert_eq!(ui.next().1, Call::StopListening { keep: false });
    ui.reply(
        hear,
        Ok(Reply::Heard {
            text: "late".into(),
            translated: None,
        }),
    );
    assert!(!ui.update(|p, _, _| p.is_dictating()));
    ui.live(Live::default());
    assert_eq!(ui.text(), "a");
}

#[gpui::test]
fn native_asks_for_the_same_terminal_and_a_busy_answer_keeps_it_open(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let mut live = terminal_live();
    live.activity = bc_proto::Activity::Working;
    let instance = live.interactive.unwrap().instance;
    ui.live(live.clone());
    let terminal = ui.update(|pane, _, _| pane.terminal.clone().unwrap());
    assert!(matches!(
        ui.next().1,
        Call::AgentTerminal {
            call: Pty::Show(_),
            ..
        }
    ));
    ui.update(|p, w, cx| p.choose_view(AgentView::Native, w, cx));
    ui.update(|p, w, cx| p.choose_view(AgentView::Native, w, cx));
    let (id, call) = loop {
        let pair = ui.next();
        if !matches!(pair.1, Call::AgentTerminal { .. }) {
            break pair;
        }
    };
    assert_eq!(call, Call::ReturnToNative { instance });
    ui.error(id, ErrorCode::Busy);
    assert!(ui.cx.debug_bounds("transcript status").is_some());
    live.activity = bc_proto::Activity::Resting;
    ui.live(live);
    assert!(ui.cx.debug_bounds("transcript status").is_none());
    assert_eq!(
        ui.update(|pane, _, _| pane.terminal.clone()),
        Some(terminal)
    );
    ui.update(|p, w, cx| p.choose_view(AgentView::Split, w, cx));
    ui.update(|p, w, cx| p.choose_view(AgentView::Native, w, cx));
    let (id, call) = loop {
        let pair = ui.next();
        if !matches!(pair.1, Call::AgentTerminal { .. }) {
            break pair;
        }
    };
    assert_eq!(call, Call::ReturnToNative { instance });
    ui.reply(id, Ok(Reply::Done));
    ui.live(Live::default());
    assert!(ui.cx.debug_bounds("transcript").is_some());
    assert!(ui.cx.debug_bounds("screen").is_none());
    assert!(ui.cx.debug_bounds("transcript status").is_none());
    while !ui.calls.is_empty() {
        let (_, call) = next_call(&ui.calls);
        assert!(
            matches!(call, Call::AgentTerminal { .. } | Call::Seen { .. }),
            "{call:?}"
        );
    }
}

#[gpui::test]
fn a_paused_transcript_keeps_hybrid_and_its_draft_until_the_person_switches(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::open(cx, Default::default());
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    let (id, _) = ui.next();
    ui.reply(id, Ok(Reply::Thread(ONE)));
    let mut live = terminal_live();
    ui.live(live.clone());
    ui.keys("d r a f t");
    let terminal = ui.update(|pane, _, _| pane.terminal.clone().unwrap());
    live.interactive.as_mut().unwrap().detached = true;
    ui.live(live.clone());
    assert!(ui.cx.debug_bounds("screen").is_none());
    assert!(ui.cx.debug_bounds("transcript status").is_some());
    assert!(ui.update(|p, _, cx| p.hybrid(cx) && !p.can_submit(cx)));
    ui.keys("enter");
    assert_eq!(ui.text(), "draft");
    ui.click("open paused terminal");
    assert!(ui.cx.debug_bounds("screen").is_some());
    ui.update(|p, w, cx| p.choose_view(p.agent_toggle(cx).unwrap(), w, cx));
    assert!(ui.update(|p, _, cx| p.hybrid(cx)));
    live.interactive.as_mut().unwrap().detached = false;
    ui.live(live);
    assert!(ui.cx.debug_bounds("transcript status").is_none());
    assert_eq!(ui.text(), "draft");
    assert_eq!(ui.update(|p, _, _| p.terminal.clone()), Some(terminal));
    assert!(ui.update(|p, _, cx| p.can_submit(cx)));
}

#[gpui::test]
fn hybrid_keeps_one_terminal_and_sends_only_on_enter(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    let (id, call) = ui.next();
    assert!(matches!(
        call,
        Call::Interact {
            place: Place::Thread(ONE),
            ..
        }
    ));
    ui.reply(id, Ok(Reply::Thread(ONE)));
    let live = terminal_live();
    let instance = live.interactive.unwrap().instance;
    ui.live(live.clone());
    let terminal = ui.update(|pane, _, _| pane.terminal.clone().unwrap());
    assert!(ui.cx.debug_bounds("transcript").is_some());
    assert!(ui.cx.debug_bounds("screen").is_none());
    assert!(ui.cx.debug_bounds("field").is_some());
    assert!(ui.update(|p, w, cx| p.field.focus_handle(cx).is_focused(w)));
    let mut attached = 0;
    let mut submit = |ui: &mut Ui<'_>| loop {
        let (id, call) = ui.next();
        match call {
            Call::AgentTerminal {
                instance: key,
                call,
            } => {
                assert_eq!(key, instance);
                match call {
                    Pty::Submit(prompt) => {
                        assert_eq!(prompt, "a\nb".into());
                        return id;
                    }
                    Pty::Show(_) => attached += 1,
                    Pty::Input(bc_proto::terminal::Input::Focus(_))
                    | Pty::Colors(_)
                    | Pty::Resize(_) => {}
                    other => panic!("{other:?}"),
                }
            }
            Call::SaveDraft { .. } => {}
            other => panic!("{other:?}"),
        }
    };
    ui.keys("a shift-enter b");
    assert_eq!(ui.text(), "a\nb");
    let mut busy = live.clone();
    busy.activity = bc_proto::Activity::Working;
    ui.live(busy);
    assert!(ui.cx.debug_bounds("screen").is_none());
    ui.keys("enter");
    assert!(ui.update(|p, _, _| p.current().unwrap().submitting));
    assert!(ui.cx.debug_bounds("terminal request").is_none());
    assert!(ui.cx.debug_bounds("screen").is_none());
    assert!(ui.focused());
    assert_eq!(ui.text(), "a\nb");
    ui.keys("enter");
    let id = submit(&mut ui);
    ui.error(id, ErrorCode::Busy);
    assert_eq!(ui.text(), "a\nb");
    ui.update(|p, w, cx| p.choose_view(AgentView::Terminal, w, cx));
    assert!(ui.cx.debug_bounds("screen").is_some());
    assert!(ui.update(|_, w, cx| terminal.focus_handle(cx).is_focused(w)));
    ui.update(|p, w, cx| p.choose_view(AgentView::Split, w, cx));
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    assert_eq!(ui.update(|p, _, _| p.terminal.clone()), Some(terminal));
    assert_eq!(ui.text(), "a\nb");
    ui.click("send");
    let id = submit(&mut ui);
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");
    ui.live(live);
    assert_eq!(attached, 1);
    ui.keys("x");
    ui.live(Live::default());
    assert_eq!(ui.text(), "x");
    assert!(ui.cx.debug_bounds("composer").is_some());
}

fn hybrid_call(ui: &Ui<'_>) -> (u64, Call) {
    loop {
        let pair = ui.next();
        match &pair.1 {
            Call::AgentTerminal {
                call:
                    Pty::Show(_)
                    | Pty::Colors(_)
                    | Pty::Resize(_)
                    | Pty::Input(bc_proto::terminal::Input::Focus(_)),
                ..
            }
            | Call::SaveDraft { .. } => {}
            _ => return pair,
        }
    }
}

#[gpui::test]
fn hybrid_inserts_the_codex_skill_name_before_sending_to_the_same_terminal(
    cx: &mut TestAppContext,
) {
    let mut data = shell();
    data.accounts[0].engine = "codex".into();
    let mut ui = Ui::new(cx, data);
    ui.update(|p, _, _| p.default_view = AgentView::Hybrid);
    ui.show(Showing::Thread(ONE));
    let live = terminal_live();
    let instance = live.interactive.unwrap().instance;
    ui.opened(bc_proto::Transcript {
        live,
        ..Default::default()
    });
    ui.draft("");
    ui.cx.simulate_input("/check");
    let (id, call) = hybrid_call(&ui);
    assert!(matches!(
        call,
        Call::Commands {
            account: AccountId(1),
            ..
        }
    ));
    ui.reply(
        id,
        Ok(Reply::Commands(vec![bc_proto::SlashCommand {
            name: "$check".into(),
            description: "Read the diff".into(),
            aliases: vec![],
        }])),
    );
    ui.keys("enter");
    assert_eq!(ui.text(), "$check ");
    ui.cx.simulate_input("now");
    ui.keys("enter");
    assert_eq!(
        hybrid_call(&ui).1,
        Call::AgentTerminal {
            instance,
            call: Pty::Submit("$check now".into()),
        }
    );
}

#[gpui::test]
fn hybrid_waits_for_pictures_and_keeps_them_until_the_terminal_accepts(cx: &mut TestAppContext) {
    use crate::previews::tests::photo;
    let mut ui = Ui::open(cx, Default::default());
    let live = terminal_live();
    let instance = live.interactive.unwrap().instance;
    ui.live(live);
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    ui.paste_picture(1, "ctrl-v");
    ui.keys("a enter");
    let (keep, call) = hybrid_call(&ui);
    assert!(matches!(call, Call::KeepPicture { .. }));
    ui.update(|p, _, _| assert!(p.current().unwrap().draft.hold.is_some()));
    ui.reply(keep, Ok(Reply::Picture(photo(1))));
    let (submit, call) = hybrid_call(&ui);
    assert_eq!(
        call,
        Call::AgentTerminal {
            instance,
            call: Pty::Submit(pictures::prompt("[Image #1] a", &[1]))
        }
    );
    ui.error(submit, ErrorCode::Busy);
    assert_eq!(ui.tiles(), pictures::shown([1]));
    assert_eq!(ui.text(), "[Image #1] a");
    ui.keys("ctrl-a backspace enter");
    let (submit, call) = hybrid_call(&ui);
    assert_eq!(
        call,
        Call::AgentTerminal {
            instance,
            call: Pty::Submit(pictures::prompt("", &[1]))
        }
    );
    ui.reply(submit, Ok(Reply::Done));
    assert!(ui.tiles().is_empty());
    assert_eq!(ui.text(), "");
}

#[gpui::test]
fn a_pending_picture_cannot_send_to_a_replacement_terminal(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.live(terminal_live());
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    ui.paste_picture(2, "ctrl-v");
    ui.keys("enter");
    let (keep, call) = hybrid_call(&ui);
    assert!(matches!(call, Call::KeepPicture { .. }));
    ui.live(terminal_live());
    ui.reply(keep, Ok(Reply::Picture(crate::previews::tests::photo(2))));
    ui.update(|p, _, _| {
        let local = p.current().unwrap();
        assert!(local.draft.hold.is_none() && !local.submitting);
        assert!(local.draft.fault().is_some());
    });
    assert_eq!(ui.tiles(), pictures::shown([2]));
}

#[gpui::test]
fn hybrid_settings_reopen_only_the_idle_instance_and_keep_the_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let mut live = terminal_live();
    live.sessions.push(AccountId(1));
    let instance = live.interactive.unwrap().instance;
    ui.live(live.clone());
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    for name in ["model", "effort", "microphone", "translate"] {
        assert!(ui.cx.debug_bounds(name).is_some(), "{name}");
    }
    ui.keys("a b");
    ui.click("account");
    assert!(ui.update(|p, _, _| p.menu.as_ref().unwrap().disabled));
    assert!(ui.update(|p, _, _| p.menu.as_ref().unwrap().note.contains("Native")));
    ui.keys("escape");
    live.activity = Activity::Working;
    ui.live(live.clone());
    ui.click("model");
    assert!(ui.update(|p, _, _| p.menu.as_ref().unwrap().disabled));
    ui.keys("escape");
    live.activity = Activity::Resting;
    ui.live(live);
    let mut next = config(1);
    next.model = Some("haiku".into());
    ui.update(|p, w, cx| p.configure(next.clone(), false, w, cx));
    next.effort = None;
    let (id, call) = hybrid_call(&ui);
    assert_eq!(
        call,
        Call::AgentTerminal {
            instance,
            call: Pty::Restart(Box::new(next))
        }
    );
    ui.keys("enter");
    assert!(!ui.update(|p, _, _| p.current().unwrap().submitting));
    ui.reply(id, Ok(Reply::Done));
    ui.live(terminal_live());
    assert_eq!(ui.text(), "ab");
    assert!(ui.update(|p, _, cx| p.hybrid(cx)));
}

#[gpui::test]
fn hybrid_suggestions_dictation_and_translation_send_to_the_attached_terminal(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::open(cx, Default::default());
    let live = terminal_live();
    let instance = live.interactive.unwrap().instance;
    ui.live(live);
    ui.update(|p, w, cx| p.choose_view(AgentView::Hybrid, w, cx));
    let mut row = thread(ONE);
    row.suggestion = Some(bc_proto::Suggestion {
        turn: TurnId(7),
        text: "Run the tests".into(),
    });
    ui.push(ServerMsg::Thread(row));
    assert!(ui.cx.debug_bounds("next prompt").is_some());
    ui.keys("tab");
    assert_eq!(ui.text(), "Run the tests");
    ui.keys("ctrl-a backspace ctrl-shift-h");
    let (listen, call) = hybrid_call(&ui);
    assert_eq!(call, Call::Listen);
    ui.reply(listen, Ok(Reply::Done));
    let (hear, call) = hybrid_call(&ui);
    assert_eq!(call, Call::Hear);
    ui.click("dictation-done");
    let (stop, call) = hybrid_call(&ui);
    assert_eq!(call, Call::StopListening { keep: true });
    ui.reply(stop, Ok(Reply::Done));
    ui.reply(
        hear,
        Ok(Reply::Heard {
            text: "Test.".into(),
            translated: None,
        }),
    );
    assert_eq!(ui.text(), "Test. ");
    ui.push(ServerMsg::TranslationFlags(bc_proto::TranslationFlags {
        on_send: true,
        on_dictation: false,
    }));
    ui.keys("enter");
    let (id, call) = hybrid_call(&ui);
    assert!(matches!(call, Call::Translate { .. }));
    ui.reply(id, Ok(Reply::Translated("Run it.".into())));
    let (id, call) = hybrid_call(&ui);
    assert_eq!(
        call,
        Call::AgentTerminal {
            instance,
            call: Pty::Submit("Run it.".into())
        }
    );
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");
}

#[cfg(unix)]
#[gpui::test]
fn teleport_keeps_the_local_account_and_sends_in_native_even_with_hybrid_selected(
    cx: &mut TestAppContext,
) {
    let mut data = shell();
    data.accounts[0].engine = "codex".into();
    data.projects[0].config = Some(config(1));
    data.in_worktrees = true;
    let mut ui = Ui::new(cx, data);
    ui.update(|p, _, _| p.default_view = AgentView::Hybrid);
    ui.show(NEW);
    ui.draft("build");
    let mut chosen = config(1);
    chosen.teleport = Some(Box::new(bc_proto::machines::Teleport {
        machine: "worker".into(),
        ssh: "remote".into(),
        project: "/there".into(),
        workspace: bc_proto::RequestId::new_v4(),
    }));
    ui.update(|p, w, cx| p.place_account(PROJECT, chosen.clone(), false, w, cx));
    assert!(
        ui.cx
            .debug_bounds("thread machine Tools on worker")
            .is_some()
    );
    assert!(
        ui.cx
            .debug_bounds("machine detail Codex on this PC")
            .is_some()
    );
    assert!(ui.cx.debug_bounds("agent view").is_none());
    ui.keys("enter");
    let (_, call) = ui.next();
    assert!(
        matches!(call, Call::Start { config, worktree: false, prompt, .. } if config == chosen && prompt.text == "build")
    );
}
