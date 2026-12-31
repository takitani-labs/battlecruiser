use super::*;
use crate::transcript::SignIn;
use bc_proto::{AccountId, DefaultChoice, End, Failure, Outcome};

fn save(ui: &mut Ui<'_>, choice: DefaultChoice) {
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::SetDefault {
            account: AccountId(1),
            choice: choice.clone()
        }
    );
    assert!(!ui.focused());
    assert!(ui.cx.debug_bounds("picker").is_some());
    let picker = ui.update(|p, _, _| p.menu.as_ref().unwrap().picker.clone());
    let mut a = ui.update(|p, _, cx| p.store.read(cx).account(AccountId(1)).unwrap().clone());
    assert_eq!(choice.apply(&mut a), Ok(true));
    ui.push(ServerMsg::Account(a));
    assert_eq!(
        picker,
        ui.update(|p, _, _| p.menu.as_ref().unwrap().picker.clone())
    );
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.cx.debug_bounds("picker").is_some());
    assert!(!ui.focused());
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn clicking_set_default_and_reset_keeps_the_model_picker_open(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-m down");
    assert!(ui.cx.debug_bounds("reset default").is_none());
    ui.click("set default 2");
    save(&mut ui, DefaultChoice::Model(Some("haiku".into())));
    assert!(ui.cx.debug_bounds("set default 2").is_none());
    assert!(ui.cx.debug_bounds("set default 1").is_some());
    ui.click("reset default");
    save(&mut ui, DefaultChoice::Model(None));
    assert!(ui.cx.debug_bounds("reset default").is_none());
    ui.keys("escape");
    assert!(ui.focused());
    assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(1)));
}

#[gpui::test]
fn keyboard_defaults_work_while_busy_and_leave_other_models_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Default::default()));
    let mut a = shell().accounts.remove(0);
    a.models[0].ultracode = true;
    a.models[1].efforts = vec!["low".into(), "high".into()];
    a.defaults.efforts.insert("haiku".into(), "high".into());
    ui.push(ServerMsg::Account(a));
    ui.keys("ctrl-shift-e down ctrl-enter");
    assert!(ui.calls.is_empty());
    assert!(ui.cx.debug_bounds("set default 3").is_none());
    ui.keys("up ctrl-enter");
    let effort = |effort| DefaultChoice::Effort {
        model: "opus".into(),
        effort,
    };
    save(&mut ui, effort(Some("high".into())));
    assert!(ui.cx.debug_bounds("reset default").is_some());
    ui.keys("up up ctrl-enter");
    save(&mut ui, effort(None));
    ui.keys("escape ctrl-shift-m h a i ctrl-enter");
    save(&mut ui, DefaultChoice::Model(Some("haiku".into())));
    ui.keys("ctrl-enter");
    assert!(ui.calls.is_empty());
    ui.click("reset default");
    save(&mut ui, DefaultChoice::Model(None));
    assert!(ui.cx.debug_bounds("set default 0").is_some());
    ui.update(|p, _, cx| {
        assert!(p.running(cx));
        assert_eq!(p.config(cx), Some(config(1)));
        let a = p.store.read(cx).account(AccountId(1)).unwrap();
        assert_eq!(a.effective_default_effort(Some("haiku")), Some("high"));
        assert_eq!(a.effective_default_effort(Some("opus")), Some("low"));
    });
}

#[gpui::test]
fn a_saved_effort_can_be_reset_after_the_model_stops_offering_it(cx: &mut TestAppContext) {
    let mut data = shell();
    data.threads[0].config.model = Some("haiku".into());
    data.threads[0].config.effort = None;
    data.accounts[0]
        .defaults
        .efforts
        .insert("haiku".into(), "high".into());
    let mut ui = Ui::new(cx, data);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.click("effort");
    ui.click("reset default");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::SetDefault {
            account: AccountId(1),
            choice: DefaultChoice::Effort {
                model: "haiku".into(),
                effort: None
            },
        }
    );
    ui.push(ServerMsg::Account(shell().accounts.remove(0)));
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.cx.debug_bounds("effort").is_none());
    assert!(ui.focused());
}

#[gpui::test]
fn reset_targets_the_stored_effort_even_without_a_listed_model(cx: &mut TestAppContext) {
    for listed in [false, true] {
        let mut data = shell();
        data.threads[0].config.model = None;
        data.threads[0].config.effort = None;
        let a = &mut data.accounts[0];
        if !listed {
            a.models.clear();
        }
        a.model = Some("alias".into());
        a.defaults.efforts.insert("alias".into(), "high".into());
        a.defaults.efforts.insert("opus".into(), "high".into());
        let mut ui = Ui::new(cx, data);
        ui.show(Showing::Thread(ONE));
        ui.opened(Default::default());
        ui.draft("");
        ui.click("effort");
        assert!(ui.cx.debug_bounds("reset default").is_some());
        ui.keys("ctrl-enter");
        save(
            &mut ui,
            DefaultChoice::Effort {
                model: "alias".into(),
                effort: None,
            },
        );
        assert!(ui.cx.debug_bounds("reset default").is_none());
        ui.keys("down down ctrl-enter");
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn effort_defaults_target_the_inherited_model_and_report_save_errors(cx: &mut TestAppContext) {
    let mut data = shell();
    data.accounts[0].models[1].efforts = vec!["low".into(), "high".into()];
    data.accounts[0].defaults.model = Some("haiku".into());
    data.threads[0].config.model = None;
    data.threads[0].config.effort = None;
    let mut ui = Ui::new(cx, data);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("ctrl-shift-e down down");
    ui.click("set default 2");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::SetDefault {
            account: AccountId(1),
            choice: DefaultChoice::Effort {
                model: "haiku".into(),
                effort: Some("high".into())
            }
        }
    );
    ui.error(id, ErrorCode::NotFound);
    assert!(ui.focused());
    assert!(ui.cx.debug_bounds("picker").is_none());
    assert_eq!(
        ui.fault().as_deref(),
        Some("Could not save default. Try later.")
    );
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn a_late_default_error_leaves_another_picker_open_and_clears_on_retry(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-m down ctrl-enter");
    let (id, call) = ui.next();
    assert!(matches!(call, Call::SetDefault { .. }));
    ui.keys("escape ctrl-shift-e");
    ui.error(id, ErrorCode::NotFound);
    assert_eq!(
        ui.update(|p, _, _| p.menu.as_ref().unwrap().what),
        Setting::Effort
    );
    assert!(!ui.focused());
    assert_eq!(
        ui.fault().as_deref(),
        Some("Could not save default. Try later.")
    );
    ui.keys("escape ctrl-shift-m down ctrl-enter");
    save(&mut ui, DefaultChoice::Model(Some("haiku".into())));
    assert_eq!(ui.fault(), None);
}

#[gpui::test]
fn a_successful_default_save_leaves_other_errors_alone(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-m down enter");
    let (id, _) = ui.next();
    ui.error(id, ErrorCode::Busy);
    ui.keys("ctrl-shift-m down ctrl-enter");
    save(&mut ui, DefaultChoice::Model(Some("haiku".into())));
    assert_eq!(ui.fault().as_deref(), Some("Try later."));
}

#[gpui::test]
fn a_filtered_picker_tracks_the_highlight_when_work_ends_and_models_arrive(
    cx: &mut TestAppContext,
) {
    let mut t = running(Default::default());
    let mut ui = Ui::open(cx, t.clone());
    ui.keys("ctrl-shift-m a down enter");
    assert!(ui.calls.is_empty());
    let picker = ui.update(|p, _, _| p.menu.as_ref().unwrap().picker.clone());
    assert!(ui.cx.debug_bounds("note").is_some());
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Completed,
    });
    ui.push(ServerMsg::Change(Change {
        thread: ONE,
        turns: t.page.turns,
        items: vec![],
        removed: vec![],
        live: None,
    }));
    assert!(ui.cx.debug_bounds("note").is_none());
    assert!(ui.cx.debug_bounds("set default 1").is_some());
    let mut a = shell().accounts.remove(0);
    a.models.insert(
        1,
        Model {
            id: "amber".into(),
            name: "Amber".into(),
            ..a.models[0].clone()
        },
    );
    ui.push(ServerMsg::Account(a));
    assert_eq!(
        picker,
        ui.update(|p, _, _| p.menu.as_ref().unwrap().picker.clone())
    );
    assert!(ui.cx.debug_bounds("set default 3").is_none());
    ui.keys("enter");
    let Call::Configure { config, .. } = ui.next().1 else {
        panic!()
    };
    assert_eq!(config.model.as_deref(), Some("haiku"));
}

#[gpui::test]
fn disabling_a_running_account_removes_default_controls_and_updates_the_note(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::open(cx, running(Default::default()));
    let mut a = shell().accounts.remove(0);
    a.defaults.model = Some("opus".into());
    a.defaults.efforts.insert("opus".into(), "high".into());
    ui.push(ServerMsg::Account(a.clone()));
    ui.keys("ctrl-shift-m down");
    assert!(ui.cx.debug_bounds("reset default").is_some());
    a.used = Some(false);
    ui.push(ServerMsg::Account(a));
    assert_eq!(ui.next().1, Call::Recent);
    for keys in ["ctrl-enter", "escape ctrl-shift-e up ctrl-enter"] {
        ui.keys(keys);
        assert_eq!(
            ui.update(|p, _, _| p.menu.as_ref().unwrap().note.clone()),
            "Claude is working. Stop the turn or wait for it to end."
        );
        assert!(ui.cx.debug_bounds("reset default").is_none());
        assert!(ui.cx.debug_bounds("set default 1").is_none());
        assert!(ui.cx.debug_bounds("set default 2").is_none());
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn chip_click_and_escape_close_the_menu(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    for (id, setting, key) in [
        ("account", Setting::Account, "ctrl-shift-a"),
        ("model", Setting::Model, "ctrl-shift-m"),
        ("effort", Setting::Effort, "ctrl-shift-e"),
    ] {
        ui.click(id);
        assert_eq!(ui.update(|p, _, _| p.menu.as_ref().unwrap().what), setting);
        ui.click(id);
        assert!(ui.update(|p, _, _| p.menu.is_none()));
        assert!(ui.focused());
        ui.keys(key);
        ui.update(|p, w, cx| p.show(Some(Showing::Thread(ONE)), w, cx));
        assert_eq!(ui.update(|p, _, _| p.menu.as_ref().unwrap().what), setting);
        ui.keys("escape");
        assert!(ui.focused());
    }
    ui.keys("ctrl-shift-m");
    ui.show(NEW);
    assert!(ui.update(|p, _, _| p.menu.is_none()));
}

#[gpui::test]
fn busy_pickers_cannot_change_the_config(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            activity: Activity::Compacting,
            ..Default::default()
        }),
    );
    for keys in [
        "ctrl-shift-a down enter",
        "ctrl-shift-m up enter",
        "ctrl-shift-e up enter",
    ] {
        ui.keys(keys);
        assert!(ui.update(|p, _, _| p.menu.is_some()));
        ui.keys("escape");
        assert!(ui.calls.is_empty());
    }
}

#[gpui::test]
fn switching_after_a_limit_offers_continue_and_reports_fallback(cx: &mut TestAppContext) {
    let mut t = running(Live {
        sessions: vec![AccountId(1)],
        ..Default::default()
    });
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Failed(Failure::Limit {
            name: "weekly".into(),
            until: None,
        }),
    });
    let mut ui = Ui::open(cx, t);
    let mut other = shell().accounts.remove(1);
    other.models.remove(0);
    other.model = Some("haiku".into());
    ui.push(ServerMsg::Account(other));
    ui.keys("ctrl-shift-a down enter");
    assert!(ui.focused());
    let (id, call) = ui.next();
    let config = Config {
        mode: None,
        account: AccountId(2),
        model: None,
        effort: None,
        teleport: None,
        ultracode: false,
    };
    assert_eq!(
        call,
        Call::Configure {
            thread: ONE,
            config: config.clone()
        }
    );
    ui.push(ServerMsg::Thread(Thread {
        config,
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "Continue.");
    assert_eq!(
        ui.update(|p, _, _| p.placeholder.clone()),
        "Message Claude as team-max"
    );
    assert_eq!(
        ui.update(|p, _, _| p.current().unwrap().fallback.clone().unwrap().2),
        "team-max has no Opus 5.6. The next message runs on its default model."
    );
    // It is offered, not sent.
    assert!(matches!(ui.next().1, Call::SaveDraft { .. }));
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn refusal_preserves_settings_and_typing(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("w ctrl-shift-m down enter");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Configure {
            thread: ONE,
            config: Config {
                model: Some("haiku".into()),
                effort: None,
                ..config(1)
            }
        }
    );
    ui.error(id, ErrorCode::Busy);
    assert_eq!(ui.text(), "w");
    assert_eq!(ui.fault().unwrap(), "Try later.");
    assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(1)));
    ui.keys("ctrl-shift-e up enter");
    assert_eq!(
        ui.next().1,
        Call::Configure {
            thread: ONE,
            config: Config {
                effort: Some("low".into()),
                ..config(1)
            }
        }
    );
}

#[gpui::test]
fn a_new_project_needs_an_explicit_choice(cx: &mut TestAppContext) {
    let mut ui = Ui::new(
        cx,
        Shell {
            threads: vec![],
            ..shell()
        },
    );
    ui.show(NEW);
    ui.draft("");
    ui.keys("a enter");
    assert!(ui.calls.is_empty());
    assert_eq!(
        ui.update(|p, _, _| p.menu.as_ref().unwrap().what),
        Setting::Account
    );
    ui.keys("down enter");
    assert!(ui.focused());
    assert_eq!(
        ui.update(|p, _, _| p.placeholder.clone()),
        "Start a thread in importer as team-max"
    );
    ui.keys("ctrl-shift-m down enter ctrl-shift-e down enter enter");
    let (id, call) = ui.next();
    let Call::Start {
        project,
        config,
        prompt,
        ..
    } = call
    else {
        panic!("{call:?}")
    };
    assert_eq!(
        config,
        Config {
            mode: None,
            account: AccountId(2),
            model: Some("opus".into()),
            effort: Some("low".into()),
            teleport: None,
            ultracode: false,
        }
    );
    assert_eq!(project, PROJECT);
    assert_eq!(prompt.text, "a");
    let (tx, rx) = smol::channel::unbounded();
    let listener = ui.cx.update(|_, cx| {
        cx.subscribe(&ui.pane, move |_, event, _| {
            let PaneEvent::Started(id) = event else {
                return;
            };
            tx.try_send(*id).unwrap();
        })
    });
    ui.reply(id, Ok(Reply::Thread(TWO)));
    assert_eq!(rx.try_recv().unwrap(), TWO);
    assert_eq!(ui.update(|p, _, _| p.showing()), Some(Showing::Thread(TWO)));
    assert!(ui.focused());
    assert_eq!(ui.text(), "");
    drop(listener);
}

#[gpui::test]
fn a_late_start_never_changes_the_open_pane(cx: &mut TestAppContext) {
    let mut s = shell();
    s.projects[0].config = Some(config(2));
    let mut ui = Ui::new(cx, s);
    ui.show(NEW);
    ui.draft("");
    ui.keys("a enter");
    let (id, call) = ui.next();
    assert!(matches!(call, Call::Start { config: c, .. } if c == config(2)));
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("second");
    ui.reply(id, Ok(Reply::Thread(TWO)));
    assert_eq!(ui.update(|p, _, _| p.showing()), Some(Showing::Thread(ONE)));
    assert_eq!(ui.text(), "second");
}

#[gpui::test]
fn single_account_and_project_removal(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads.clear();
    s.accounts[1].present = false;
    let mut ui = Ui::new(cx, s);
    ui.show(NEW);
    ui.draft("");
    assert_eq!(
        ui.update(|p, _, cx| p.config(cx).unwrap().account),
        AccountId(1)
    );
    ui.click("remove");
    let (id, call) = ui.next();
    assert_eq!(call, Call::RemoveProject { project: PROJECT });
    ui.error(id, ErrorCode::Busy);
    assert_eq!(
        ui.update(|p, _, _| p.current().unwrap().removal_error.clone().unwrap()),
        "Try later."
    );
    ui.push(ServerMsg::Thread(thread(ONE)));
    assert!(ui.cx.debug_bounds("remove").is_none());
}

#[gpui::test]
fn missing_account_cannot_silently_switch_to_a_different_one(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads[0].config = config(3);
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("x enter");
    assert!(ui.calls.is_empty());
    ui.keys("down enter");
    let Call::Configure { config, .. } = ui.next().1 else {
        panic!()
    };
    assert_eq!(config, super::config(2));
}

#[gpui::test]
fn a_message_joins_the_running_turn_even_when_its_account_is_no_longer_in_use(
    cx: &mut TestAppContext,
) {
    for others in 0..=2 {
        let mut data = shell();
        data.accounts[0].used = Some(false);
        data.accounts[1].used = Some(others > 0);
        data.accounts[2].present = true;
        data.accounts[2].used = Some(others > 1);
        data.threads[0].state = State::Working;
        let mut ui = Ui::new(cx, data);
        ui.show(Showing::Thread(ONE));
        assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(1)));
        let mut t = running(Default::default());
        ui.opened(t.clone());
        ui.draft("");
        assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(1)));
        let _listener = ui.cx.update(|_, cx| {
            cx.subscribe(&ui.pane, |_, event, _| {
                assert!(!matches!(event, PaneEvent::ChooseAccounts));
            })
        });
        ui.keys("h i enter");
        assert!(ui.update(|p, _, _| p.menu.is_none()));
        let (
            id,
            Call::Send {
                thread: ONE,
                account: AccountId(1),
                prompt,
                ..
            },
        ) = ui.next()
        else {
            panic!()
        };
        assert_eq!(prompt.text, "hi");
        ui.reply(id, Ok(Reply::Done));
        t.page.turns[0].end = Some(End {
            at: now(),
            outcome: Outcome::Completed,
        });
        ui.push(ServerMsg::Change(Change {
            thread: ONE,
            turns: t.page.turns,
            items: vec![],
            removed: vec![],
            live: None,
        }));
        ui.push(ServerMsg::Thread(thread(ONE)));
        assert_eq!(
            ui.update(|p, _, cx| p.config(cx)),
            (others == 1).then(|| config(2))
        );
    }
}

#[gpui::test]
fn the_only_remaining_account_is_configured_before_sending(cx: &mut TestAppContext) {
    let mut s = shell();
    s.accounts[0].present = false;
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("a enter");
    let (id, call) = ui.next();
    let Call::Configure {
        thread: ONE,
        config,
    } = call
    else {
        panic!("{call:?}")
    };
    assert_eq!(config, super::config(2));
    ui.push(ServerMsg::Thread(Thread {
        config,
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert!(matches!(
        ui.next().1,
        Call::Send {
            account: AccountId(2),
            ..
        }
    ));
}

#[gpui::test]
fn project_choices_stay_with_the_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.draft("");
    ui.keys("ctrl-shift-a down enter ctrl-shift-m down enter");
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.show(NEW);
    ui.draft("draft");
    assert_eq!(
        ui.update(|p, _, cx| p.config(cx)),
        Some(Config {
            mode: None,
            account: AccountId(2),
            model: Some("haiku".into()),
            effort: None,
            teleport: None,
            ultracode: false,
        })
    );
}

#[gpui::test]
fn a_project_without_threads_starts_like_the_last_thread_of_any(cx: &mut TestAppContext) {
    let mut shell = shell();
    let other = ProjectId(9);
    shell.projects.push(Project {
        id: other,
        path: "/repo/other".into(),
        name: "other".into(),
        config: None,
        in_worktree: None,
    });
    shell.threads[0].returned = 7;
    shell.threads[0].config = config(2);
    let mut ui = Ui::new(cx, shell);
    ui.show(Showing::New(other));
    ui.draft("");
    assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(2)));
    assert_eq!(
        ui.update(|p, _, _| p.placeholder.clone()),
        "Start a thread in other as team-max"
    );
    ui.push(ServerMsg::Thread(Thread {
        returned: 8,
        config: config(1),
        ..thread(TWO)
    }));
    assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(2)));
    ui.keys("ctrl-shift-a up enter a enter");
    let Call::Start {
        project, config: c, ..
    } = ui.next().1
    else {
        panic!()
    };
    assert_eq!((project, c), (other, config(1)));
}

#[gpui::test]
fn what_somebody_writes_in_a_project_stays_on_its_account(cx: &mut TestAppContext) {
    for begun in ["typed", "pasted", "stored"] {
        let mut shell = shell();
        shell.threads.truncate(1);
        shell.threads[0].project = ProjectId(9);
        shell.threads[0].returned = 7;
        shell.threads[0].config = config(2);
        let mut project = shell.projects[0].clone();
        let mut ui = Ui::new(cx, shell);
        ui.show(NEW);
        ui.draft(if begun == "stored" { "hi" } else { "" });
        match begun {
            "typed" => ui.keys("h i"),
            "pasted" => ui.paste_picture(1, "ctrl-v"),
            _ => {}
        }
        // An agent elsewhere finishes, and its answer is read.
        ui.push(ServerMsg::Thread(Thread {
            project: ProjectId(9),
            returned: 8,
            ..thread(TWO)
        }));
        ui.show(Showing::Thread(TWO));
        ui.show(NEW);
        assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(2)));
        // Another window starts a thread here.
        project.config = Some(config(1));
        ui.push(ServerMsg::Project(project));
        assert_eq!(ui.update(|p, _, cx| p.config(cx)), Some(config(2)));
        assert_eq!(
            ui.update(|p, _, _| p.placeholder.clone()),
            "Start a thread in importer as team-max"
        );
    }
}

#[gpui::test]
fn an_empty_draft_does_not_hold_on_to_an_account(cx: &mut TestAppContext) {
    let mut shell = shell();
    shell.projects[0].config = Some(config(2));
    let mut project = shell.projects[0].clone();
    let mut ui = Ui::new(cx, shell);
    ui.show(NEW);
    ui.draft("");
    ui.keys("a");
    project.config = Some(config(1));
    ui.push(ServerMsg::Project(project));
    let runs = |ui: &mut Ui| ui.update(|p, _, cx| (p.config(cx), p.placeholder.clone()));
    let (chosen, asks) = runs(&mut ui);
    assert_eq!(chosen, Some(config(2)));
    assert!(asks.ends_with("as team-max"), "{asks}");
    ui.keys("backspace");
    let (chosen, asks) = runs(&mut ui);
    assert_eq!(chosen, Some(config(1)));
    assert!(asks.ends_with("as client-max"), "{asks}");
}

#[gpui::test]
fn a_project_without_threads_does_not_start_on_an_account_that_is_gone(cx: &mut TestAppContext) {
    let mut several = shell();
    several.threads[1].returned = 7;
    several.threads[1].config = config(3);
    let mut one = several.clone();
    one.accounts.remove(1);
    let only = Config {
        mode: None,
        account: AccountId(1),
        model: None,
        effort: None,
        teleport: None,
        ultracode: false,
    };
    for (shell, expected) in [(one, Some(only)), (several, None)] {
        let mut ui = Ui::new(cx, shell);
        ui.show(NEW);
        ui.draft("");
        assert_eq!(ui.update(|p, _, cx| p.config(cx)), expected);
    }
}

#[gpui::test]
fn signed_out_switch_keeps_an_existing_draft(cx: &mut TestAppContext) {
    let mut t = running(Default::default());
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Failed(Failure::SignedOut {
            command: String::new(),
        }),
    });
    let mut ui = Ui::open(cx, t);
    ui.keys("x ctrl-shift-a down enter");
    let (id, _) = ui.next();
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "x");
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn a_picker_tracks_the_cost_of_changing_a_setting(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-a");
    let menu = ui.update(|p, _, _| p.menu.as_ref().unwrap().picker.clone());
    ui.live(Live {
        background: vec!["server".into()],
        ..Default::default()
    });
    assert_ne!(
        menu,
        ui.update(|p, _, _| p.menu.as_ref().unwrap().picker.clone())
    );
    ui.live(Live {
        activity: Activity::Working,
        ..Default::default()
    });
    ui.keys("down enter");
    assert!(ui.calls.is_empty());
    assert!(ui.update(|p, _, _| p.menu.is_some()));
    ui.live(Live::default());
    ui.keys("down enter");
    assert_eq!(
        ui.next().1,
        Call::Configure {
            thread: ONE,
            config: config(2)
        }
    );
    assert!(ui.focused());
}

#[gpui::test]
fn a_changed_account_does_not_get_overwritten_by_a_stale_model_picker(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    ui.keys("ctrl-shift-m");
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    ui.keys("up enter");
    let Call::Configure { config, .. } = ui.next().1 else {
        panic!()
    };
    assert_eq!(config.account, AccountId(2));
    assert_eq!(config.model, None);
}

#[gpui::test]
fn a_malformed_account_id_cannot_overflow_the_flag_index(cx: &mut TestAppContext) {
    let mut s = shell();
    s.accounts[0].id = AccountId(i64::MIN);
    s.threads[0].config = config(i64::MIN);
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.click("account");
    ui.keys("escape");
    assert!(ui.focused());
}

#[gpui::test]
fn background_changes_wait_for_the_warning(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads[0].state = State::Failed;
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.keys("ctrl-shift-a down enter");
    assert!(ui.update(|p, _, _| p.menu.is_some()));
    let mut t = bc_proto::Transcript::default();
    t.live.background.push("server".into());
    ui.opened(t);
    ui.draft("");
    assert!(ui.calls.is_empty());
    ui.keys("down enter");
    assert!(matches!(ui.next().1, Call::Configure { .. }));
}

#[gpui::test]
fn continue_is_not_inserted_before_the_draft_arrives(cx: &mut TestAppContext) {
    let mut t = running(Default::default());
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Failed(Failure::SignedOut {
            command: String::new(),
        }),
    });
    let mut ui = Ui::new(cx, shell());
    ui.show(Showing::Thread(ONE));
    ui.opened(t);
    let (draft, _) = ui.next();
    ui.keys("ctrl-shift-a down enter");
    let (id, _) = ui.next();
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "");
    ui.reply(draft, Ok(Reply::Draft("mine".into())));
    assert_eq!(ui.text(), "mine");
}

#[gpui::test]
fn default_has_the_efforts_of_the_first_model_when_the_account_names_none(cx: &mut TestAppContext) {
    efforts_of_the_first_model(None, cx);
}

#[gpui::test]
fn default_has_the_efforts_of_the_first_model_when_the_list_lacks_the_account_s(
    cx: &mut TestAppContext,
) {
    efforts_of_the_first_model(Some("claude-opus-5-6".into()), cx);
}

fn efforts_of_the_first_model(named: Option<String>, cx: &mut TestAppContext) {
    let mut s = shell();
    s.accounts[1].model = named;
    s.threads[0].config.model = None;
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("ctrl-shift-a down enter");
    let (id, call) = ui.next();
    let Call::Configure { config, .. } = call else {
        panic!("{call:?}")
    };
    assert_eq!(config.effort.as_deref(), Some("high"));
    ui.push(ServerMsg::Thread(Thread {
        config,
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    ui.keys("ctrl-shift-e up enter");
    assert!(matches!(
        ui.next().1,
        Call::Configure { config, .. } if config.effort.as_deref() == Some("low")
    ));
}

#[gpui::test]
fn the_pane_names_the_agent_that_answers(cx: &mut TestAppContext) {
    let mut shell = shell();
    shell.accounts[1].agent = "Codex".into();
    shell.accounts[1].name = "personal".into();
    let mut ui = Ui::new(cx, shell);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    let placeholder = |ui: &mut Ui| ui.update(|p, _, _| p.placeholder.clone());
    assert_eq!(placeholder(&mut ui), "Message Claude client-max");
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    assert_eq!(placeholder(&mut ui), "Message Codex personal");
    let mut codex = ui.update(|p, _, cx| p.store.read(cx).account(AccountId(2)).cloned().unwrap());
    codex.name = "default".into();
    ui.push(ServerMsg::Account(codex));
    assert_eq!(placeholder(&mut ui), "Message Codex");
    let gone = |mut a: Account| {
        a.present = false;
        ServerMsg::Account(a)
    };
    let codex = ui.update(|p, _, cx| p.store.read(cx).account(AccountId(2)).cloned().unwrap());
    ui.push(gone(codex));
    assert_eq!(placeholder(&mut ui), "Message Claude client-max");
    assert_eq!(ui.update(|p, _, cx| p.agent(cx)), "Codex");
}

#[gpui::test]
fn a_model_without_efforts_has_nothing_to_choose(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let mut run_on = |model: &str, effort: Option<&str>| {
        let mut config = config(1);
        config.model = Some(model.into());
        config.effort = effort.map(str::to_owned);
        ui.push(ServerMsg::Thread(Thread {
            config,
            ..thread(ONE)
        }));
        let shown = ui.cx.debug_bounds("effort").is_some();
        ui.keys("ctrl-shift-e");
        let opens = ui.update(|p, _, _| p.menu.is_some());
        (shown, opens, ui.focused())
    };
    assert_eq!(run_on("opus", None), (true, true, false));
    // The list that is open goes away with them, and the keyboard back to the field.
    assert_eq!(run_on("haiku", None), (false, false, true));
    // What the thread runs with is never out of sight, and the list has the way out of it.
    assert_eq!(run_on("haiku", Some("high")), (true, true, false));
    // A model that nobody knows yet can have some, and so can one that nobody has chosen.
    assert_eq!(run_on("new", None), (true, true, false));
    let mut shell = shell();
    shell.threads.clear();
    let mut ui = Ui::new(cx, shell);
    ui.show(NEW);
    ui.draft("");
    assert_eq!(ui.update(|p, _, cx| p.config(cx)), None);
    assert!(ui.cx.debug_bounds("effort").is_some());
}

#[gpui::test]
fn a_new_thread_skips_unused_defaults_and_an_unused_last_account(cx: &mut TestAppContext) {
    let mut data = shell();
    data.projects[0].config = Some(config(1));
    data.accounts[0].used = Some(false);
    data.accounts[1].used = None;
    let mut second = data.accounts[1].clone();
    let mut ui = Ui::new(cx, data);
    ui.show(NEW);
    ui.draft("");
    assert_eq!(ui.update(|p, _, cx| p.config(cx)), None);
    second.used = Some(true);
    ui.push(ServerMsg::Account(second));
    assert_eq!(
        ui.update(|p, _, cx| p.config(cx).map(|c| c.account)),
        Some(AccountId(2))
    );
    ui.keys("ctrl-shift-a");
    assert!(ui.cx.debug_bounds("choose accounts").is_some());
}

fn signed_out(at: bc_proto::Millis) -> bc_proto::Transcript {
    let mut t = running(Default::default());
    t.page.items.push(bc_proto::Item {
        id: bc_proto::ItemId(5),
        turn: Some(t.page.turns[0].id),
        at,
        ended: None,
        status: bc_proto::Status::Done,
        content: bc_proto::Content::User("go".into()),
        parts: vec![],
    });
    t.page.turns[0].end = Some(End {
        at,
        outcome: Outcome::Failed(Failure::SignedOut {
            command: "claude auth login".into(),
        }),
    });
    t
}

/// A frame that keeps the transcript of the one before does not say where its buttons are.
fn has(ui: &mut Ui, button: &'static str) -> bool {
    ui.cx.update(|window, _| window.refresh());
    ui.cx.run_until_parked();
    ui.cx.debug_bounds(button).is_some()
}

fn press(ui: &mut Ui, button: &'static str) {
    assert!(has(ui, button));
    ui.click(button);
}

#[gpui::test]
fn signing_in_from_the_card_leaves_the_thread_ready_to_go_on(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, signed_out(now()));
    let account = AccountId(1);
    press(&mut ui, "sign-in");
    let (first, call) = ui.next();
    assert_eq!(call, Call::SignIn { account });
    // The page was closed: the same button opens it again, and the first call says that it was replaced.
    press(&mut ui, "sign-in");
    let (second, call) = ui.next();
    assert_eq!(call, Call::SignIn { account });
    ui.error(first, ErrorCode::Gone);
    let state = |ui: &mut Ui| {
        ui.update(|p, _, cx| {
            let store = p.store.read(cx);
            store.sign_in(store.account(account).unwrap())
        })
    };
    assert_eq!(state(&mut ui), SignIn::Waiting);
    ui.error(second, ErrorCode::Internal);
    assert_eq!(state(&mut ui), SignIn::Failed("Try later.".into()));
    assert_eq!(ui.text(), "");

    press(&mut ui, "sign-in");
    let (third, _) = ui.next();
    ui.reply(third, Ok(Reply::Done));
    assert!(matches!(state(&mut ui), SignIn::Done(_)));
    assert_eq!(ui.text(), "Continue.");
    assert!(!has(&mut ui, "sign-in"));
    ui.keys("enter");
    let mut calls = vec![ui.next().1];
    while matches!(calls.last(), Some(Call::SaveDraft { .. })) {
        calls.push(ui.next().1);
    }
    let sent = calls.pop();
    assert!(matches!(sent, Some(Call::Send { prompt, .. }) if prompt.text == "Continue."));
}

fn signed_out_unsent(
    at: bc_proto::Millis,
    request: bc_proto::RequestId,
    text: &str,
) -> bc_proto::Transcript {
    let mut t = running(Live {
        pending: vec![bc_proto::Pending {
            request,
            prompt: text.into(),
            state: bc_proto::PendingState::NotSent,
        }],
        ..Default::default()
    });
    t.page.items.push(bc_proto::Item {
        id: bc_proto::ItemId(5),
        turn: Some(t.page.turns[0].id),
        at,
        ended: None,
        status: bc_proto::Status::Done,
        content: bc_proto::Content::Notice(bc_proto::Notice::Said {
            warning: true,
            text: "Kimi has no custom effort, so it runs on its own.".into(),
        }),
        parts: vec![],
    });
    t.page.turns[0].end = Some(End {
        at,
        outcome: Outcome::Failed(Failure::SignedOut {
            command: "kimi login".into(),
        }),
    });
    t
}

#[gpui::test]
fn signing_in_after_an_unsent_message_brings_it_back_to_the_composer(cx: &mut TestAppContext) {
    let request = bc_proto::RequestId::from_u128(11);
    let mut ui = Ui::open(cx, signed_out_unsent(now(), request, "check this link"));
    press(&mut ui, "sign-in");
    let (sign_in, call) = ui.next();
    assert_eq!(
        call,
        Call::SignIn {
            account: AccountId(1)
        }
    );
    ui.reply(sign_in, Ok(Reply::Done));
    let (back, call) = ui.next();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request
        }
    );
    ui.live(Live::default());
    ui.reply(back, Ok(Reply::Done));
    assert_eq!(ui.text(), "check this link");
    assert!(ui.focused());
    ui.keys("enter");
    let mut calls = vec![ui.next().1];
    while matches!(calls.last(), Some(Call::SaveDraft { .. })) {
        calls.push(ui.next().1);
    }
    let sent = calls.pop();
    assert!(matches!(sent, Some(Call::Send { prompt, .. }) if prompt.text == "check this link"));
}

#[gpui::test]
fn signing_in_keeps_a_draft_written_while_waiting(cx: &mut TestAppContext) {
    let request = bc_proto::RequestId::from_u128(12);
    let mut ui = Ui::open(cx, signed_out_unsent(now(), request, "first attempt"));
    press(&mut ui, "sign-in");
    let (sign_in, _) = ui.next();
    ui.keys("other");
    ui.reply(sign_in, Ok(Reply::Done));
    assert_eq!(ui.text(), "other");
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn signing_in_recovers_the_unsent_message_after_returning_to_the_thread(cx: &mut TestAppContext) {
    for draft_first in [false, true] {
        let request = bc_proto::RequestId::from_u128(13);
        let t = signed_out_unsent(now(), request, "wait for login");
        let mut ui = Ui::open(cx, t.clone());
        press(&mut ui, "sign-in");
        let (sign_in, _) = ui.next();

        ui.show(NEW);
        ui.draft("");
        ui.reply(sign_in, Ok(Reply::Done));
        assert_eq!(ui.text(), "");

        ui.show(Showing::Thread(ONE));
        if draft_first {
            let (open, call) = ui.next();
            assert!(matches!(call, Call::Open { .. }), "{call:?}");
            ui.draft("");
            ui.reply(open, Ok(Reply::Opened(t)));
        } else {
            ui.opened(t);
            ui.draft("");
        }
        let (back, call) = ui.next();
        assert_eq!(
            call,
            Call::TakeBack {
                thread: ONE,
                request
            }
        );
        ui.live(Live::default());
        ui.reply(back, Ok(Reply::Done));
        assert_eq!(ui.text(), "wait for login");
    }
}

#[gpui::test]
fn switching_account_after_an_unsent_signed_out_message_brings_it_back(cx: &mut TestAppContext) {
    let request = bc_proto::RequestId::from_u128(14);
    let mut ui = Ui::open(cx, signed_out_unsent(now(), request, "try another"));
    ui.keys("ctrl-shift-a down enter");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Configure {
            thread: ONE,
            config: config(2)
        }
    );
    ui.push(ServerMsg::Thread(Thread {
        config: config(2),
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    let (back, call) = ui.next();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request
        }
    );
    ui.live(Live::default());
    ui.reply(back, Ok(Reply::Done));
    assert_eq!(ui.text(), "try another");
}

#[gpui::test]
fn a_new_thread_centers_a_larger_composer_and_opens_pickers_below_it(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.cx
        .simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    ui.show(NEW);
    ui.draft("");

    let project = ui.cx.debug_bounds("new project").unwrap();
    let new_card = ui.cx.debug_bounds("composer").unwrap();
    let new_field = ui.cx.debug_bounds("field").unwrap();
    assert!(project.bottom() < new_card.top());
    assert!(new_card.bottom() < gpui::px(750.));
    assert!(new_card.top() > gpui::px(150.));
    assert_eq!(new_card.size.width, gpui::px(crate::theme::NEW_COLUMN));
    assert!(new_field.size.height >= gpui::px(108.));

    // Clicking the lower half of the taller input area focuses the field.
    ui.keys("escape");
    ui.cx.update(|window, _| window.blur());
    ui.cx.run_until_parked();
    assert!(!ui.focused());
    let low = gpui::point(new_field.center().x, new_field.bottom() - gpui::px(12.));
    ui.cx
        .simulate_mouse_down(low, gpui::MouseButton::Left, Modifiers::none());
    ui.cx
        .simulate_mouse_up(low, gpui::MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    assert!(ui.focused());

    // The picker opens below the card's border on a new thread.
    ui.keys("ctrl-shift-m");
    let picker = ui.cx.debug_bounds("picker").unwrap();
    assert!(picker.top() >= new_card.bottom());
    ui.keys("escape");

    // In a short window with a long draft the project header stays inside the viewport.
    ui.cx
        .simulate_resize(gpui::size(gpui::px(900.), gpui::px(400.)));
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("line\n".repeat(12)));
    ui.keys("ctrl-v");
    assert!(ui.cx.debug_bounds("new project").unwrap().top() >= gpui::px(0.));

    // Switching to an existing thread returns the composer to its compact size at the bottom.
    ui.cx
        .simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    ui.show(Showing::Thread(ONE));
    let thread_card = ui.cx.debug_bounds("composer").unwrap();
    let thread_field = ui.cx.debug_bounds("field").unwrap();
    assert_eq!(
        thread_card.size.width,
        gpui::px(crate::theme::Width::Standard.most())
    );
    assert!(thread_field.size.height < new_field.size.height);
    assert!(thread_card.bottom() > gpui::px(850.));

    ui.keys("ctrl-shift-m");
    let picker = ui.cx.debug_bounds("picker").unwrap();
    assert!(picker.bottom() <= ui.cx.debug_bounds("model").unwrap().top());
}

#[gpui::test]
fn signing_in_keeps_what_the_person_wrote(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, signed_out(now()));
    press(&mut ui, "sign-in");
    let (id, _) = ui.next();
    ui.keys("x");
    ui.reply(id, Ok(Reply::Done));
    assert_eq!(ui.text(), "x");
}

#[gpui::test]
fn an_agent_that_needs_a_terminal_has_only_its_command(cx: &mut TestAppContext) {
    let mut s = shell();
    s.accounts[0].signs_in = false;
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.opened(signed_out(now()));
    ui.draft("");
    assert!(!has(&mut ui, "sign-in"));
    press(&mut ui, "command");
    let copied = ui.cx.read_from_clipboard().unwrap().text();
    assert_eq!(copied.unwrap(), "claude auth login");
}

#[gpui::test]
fn the_mode_beside_send_opens_its_choices(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, Default::default());
    let mut account = shell().accounts[0].clone();
    account.mode = Some(bc_proto::Mode {
        name: "bypass permissions".into(),
        full: true,
    });
    ui.push(ServerMsg::Account(account.clone()));
    // Without a choice it only tells.
    ui.click("mode");
    assert!(ui.update(|p, _, _| p.menu.is_none()));
    account.modes = vec![bc_proto::ModeChoice {
        id: "auto".into(),
        name: "auto".into(),
        does: "asks at times".into(),
    }];
    ui.push(ServerMsg::Account(account));
    ui.click("mode");
    assert_eq!(
        ui.update(|p, _, _| p.menu.as_ref().unwrap().what),
        Setting::Mode
    );
    ui.click("mode");
    assert!(ui.update(|p, _, _| p.menu.is_none()));
    ui.click("mode");
    ui.keys("down enter");
    let Call::Configure { config, .. } = ui.next().1 else {
        panic!()
    };
    assert_eq!(config.mode.as_deref(), Some("auto"));
}

#[gpui::test]
fn the_only_remaining_account_waits_for_another_send_if_it_drops_the_mode(cx: &mut TestAppContext) {
    let mut s = shell();
    s.accounts[0].present = false;
    s.accounts[0].modes = vec![bc_proto::ModeChoice {
        id: "default".into(),
        name: "manual".into(),
        does: "asks".into(),
    }];
    s.threads[0].config.mode = Some("default".into());
    s.accounts[1].engine = "codex".into();
    s.accounts[1].agent = "Codex".into();
    s.accounts[1].mode = Some(bc_proto::Mode {
        name: "danger full access".into(),
        full: true,
    });
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.opened(Default::default());
    ui.draft("");
    ui.keys("a enter");
    let (id, Call::Configure { config, .. }) = ui.next() else {
        panic!()
    };
    assert_eq!(config.mode, None);
    ui.push(ServerMsg::Thread(Thread {
        config,
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    assert!(ui.calls.is_empty());
    let warning = ui.update(|p, _, cx| p.next_message(cx)).unwrap();
    assert!(warning.contains("no manual mode"));
    assert!(warning.contains("danger full access"));
    ui.keys("enter");
    assert!(matches!(
        ui.next().1,
        Call::Send {
            account: AccountId(2),
            ..
        }
    ));
}
