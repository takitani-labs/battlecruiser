use super::sending::{disconnect, reconnect};
use super::*;
use bc_proto::{Draft, Feature, Mode};

impl Ui<'_> {
    /// Whether the project is in a repository.
    fn repository(&mut self, is: bool) {
        let id = loop {
            let (id, call) = next_call(&self.calls);
            if call == (Call::InRepository { project: PROJECT }) {
                break id;
            }
        };
        self.reply(id, Ok(Reply::InRepository(is)));
    }

    /// What the choice says. `None` when there is none.
    fn choice(&mut self) -> Option<bool> {
        let choice = self.update(|pane, _, cx| pane.in_worktree(cx));
        assert_eq!(
            choice.is_some(),
            self.cx.debug_bounds("start").is_some(),
            "{choice:?}"
        );
        choice
    }

    fn started(&self) -> (u64, bool, RequestId) {
        loop {
            if let (
                id,
                Call::Start {
                    worktree, request, ..
                },
            ) = self.next()
            {
                return (id, worktree, request);
            }
        }
    }

    fn says(&mut self) -> String {
        self.update(|pane, _, cx| pane.status.read(cx).says())
    }
}

fn worktree() -> Option<bc_proto::Worktree> {
    Some(bc_proto::Worktree {
        branch: Some("x".into()),
        base: None,
        folder: "/repo/importer--worktrees/x".into(),
        removed: false,
    })
}

/// Where new threads start by the settings.
fn usual(in_worktrees: bool) -> Shell {
    Shell {
        in_worktrees,
        ..shell()
    }
}

#[gpui::test]
fn a_thread_starts_where_its_project_says_or_else_the_settings(cx: &mut TestAppContext) {
    for (all, own, is) in [
        (false, None, false),
        (true, None, true),
        (true, Some(false), false),
        (false, Some(true), true),
    ] {
        let mut s = usual(all);
        s.projects[0].in_worktree = own;
        // Where the others of the project work says nothing.
        s.threads[0].worktree = if is { None } else { worktree() };
        let mut ui = Ui::new(cx, s);
        ui.show(NEW);
        ui.repository(true);
        ui.draft("");
        assert_eq!(ui.choice(), Some(is));
        ui.keys("a enter");
        assert_eq!(ui.started().1, is);
    }
}

#[gpui::test]
fn a_choice_for_the_project_is_for_the_thread_that_is_written_too(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, usual(false));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    ui.keys("a");
    let set = |ui: &mut Ui, worktree| {
        ui.update(|pane, _, cx| pane.start_here(PROJECT, worktree, cx));
        loop {
            let (id, call) = next_call(&ui.calls);
            if let Call::StartInWorktree {
                project,
                worktree: to,
            } = call
            {
                assert_eq!((project, to), (Some(PROJECT), worktree));
                break id;
            }
        }
    };
    let id = set(&mut ui, Some(true));
    assert_eq!(ui.choice(), Some(true));
    let mut project = shell().projects.remove(0);
    project.in_worktree = Some(true);
    ui.push(ServerMsg::Project(project));
    ui.reply(id, Ok(Reply::Done));
    set(&mut ui, None);
    assert_eq!(ui.choice(), Some(false));
}

#[gpui::test]
fn the_worktree_of_a_thread_stands_beside_its_settings(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads[1].worktree = worktree();
    let mut ui = Ui::new(cx, s);
    let name = |ui: &mut Ui, id| {
        ui.show(Showing::Thread(id));
        let there = ui.cx.debug_bounds("works in").is_some();
        let apart = ui.update(|pane, _, cx| {
            let store = pane.store.read(cx);
            let apart = crate::place::Apart::of(store.thread(id).unwrap());
            apart.map(|apart| apart.name().to_owned())
        });
        assert_eq!(there, apart.is_some());
        assert_eq!(ui.cx.debug_bounds("start"), None);
        apart
    };
    assert_eq!(name(&mut ui, ONE), None);
    assert_eq!(name(&mut ui, TWO).as_deref(), Some("x"));
    // The agent made another one by itself.
    ui.push(ServerMsg::Thread(Thread {
        elsewhere: Some(bc_proto::Tree {
            folder: "/repo/importer--worktrees/by-agent".into(),
            branch: Some("other".into()),
            gone: false,
        }),
        ..thread(ONE)
    }));
    assert_eq!(name(&mut ui, ONE).as_deref(), Some("by-agent"));
    ui.push(ServerMsg::Off([Feature::Worktree].into()));
    assert_eq!(ui.cx.debug_bounds("works in"), None);
}

#[gpui::test]
fn its_key_and_a_click_change_the_place(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, usual(false));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    ui.keys("a ctrl-shift-w");
    assert_eq!(ui.choice(), Some(true));
    ui.click("start");
    assert_eq!(ui.choice(), Some(false));
    assert!(ui.focused());
    ui.keys("ctrl-shift-w b enter");
    assert_eq!(ui.text(), "ab");
    let (id, worktree, _) = ui.started();
    assert!(worktree);
    // It is on its way there.
    ui.keys("ctrl-shift-w");
    assert_eq!(ui.choice(), Some(true));
    ui.reply(id, Ok(Reply::Thread(ONE)));
    assert_eq!(ui.cx.debug_bounds("start"), None);
    ui.keys("ctrl-shift-w");
    // The next one starts as the settings say again.
    ui.show(NEW);
    ui.repository(true);
    assert_eq!(ui.choice(), Some(false));
}

#[gpui::test]
fn without_a_repository_there_is_nothing_to_choose(cx: &mut TestAppContext) {
    for had in [true, false] {
        let mut ui = Ui::new(cx, usual(had));
        ui.show(NEW);
        // The settings say enough until the daemon knows better.
        assert_eq!(ui.choice(), had.then_some(true));
        ui.repository(false);
        ui.draft("");
        assert_eq!(ui.choice(), None);
        ui.keys("ctrl-shift-w a enter");
        assert!(!ui.started().1);
        assert_eq!(ui.says(), "");
    }
}

#[gpui::test]
fn the_choice_stays_while_somebody_writes(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, usual(false));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    ui.keys("a");
    let id = {
        ui.show(Showing::Thread(TWO));
        ui.saves(Place::NewIn(PROJECT), "a")
    };
    ui.push(ServerMsg::InWorktrees(true));
    ui.show(NEW);
    assert_eq!(ui.text(), "a");
    assert_eq!(ui.choice(), Some(false));
    // The daemon has it, so the window lets go of the text until somebody comes back.
    ui.reply(id, Ok(Reply::Done));
    ui.show(Showing::Thread(TWO));
    ui.show(NEW);
    assert_eq!(ui.text(), "");
    loop {
        let (id, call) = ui.next();
        if call
            == (Call::Draft {
                place: Place::NewIn(PROJECT),
            })
        {
            ui.reply(id, Ok(Reply::Draft(kept("a", false))));
            break;
        }
    }
    assert_eq!(ui.text(), "a");
    assert_eq!(ui.choice(), Some(false));
    // With nothing written it is as the settings say.
    ui.keys("backspace");
    ui.show(Showing::Thread(TWO));
    ui.show(NEW);
    assert_eq!(ui.choice(), Some(true));
}

fn kept(text: &str, worktree: bool) -> Draft {
    Draft {
        prompt: text.into(),
        worktree: Some(worktree),
    }
}

impl Ui<'_> {
    /// Answers with what the daemon keeps until the window has nothing more to save, and returns that.
    fn keeps(&mut self, mut draft: Draft) -> Draft {
        self.tick(500);
        while !self.calls.is_empty() {
            let (id, call) = next_call(&self.calls);
            let reply = match call {
                Call::SaveDraft { was, prompt, .. } => {
                    assert_eq!(was, draft.prompt);
                    draft = prompt;
                    Reply::Done
                }
                Call::Draft { .. } => Reply::Draft(draft.clone()),
                Call::InRepository { .. } => Reply::InRepository(true),
                Call::Open { .. } => Reply::Opened(Default::default()),
                Call::Close { .. } => Reply::Done,
                call => panic!("{call:?}"),
            };
            self.reply(id, Ok(reply));
        }
        draft
    }
}

#[gpui::test]
fn the_choice_is_still_there_when_the_window_was_closed_before_the_message(
    cx: &mut TestAppContext,
) {
    for chosen in [true, false] {
        // Closing right after the choice waits until the daemon has it.
        let mut ui = Ui::new(cx, usual(!chosen));
        ui.show(NEW);
        ui.repository(true);
        ui.draft("");
        ui.keys("a");
        let draft = ui.keeps(Draft::default());
        assert_eq!(draft, kept("a", !chosen));
        ui.keys("ctrl-shift-w");
        let windows = ui.cx.windows().len();
        assert!(!ui.cx.simulate_close());
        let draft = ui.keeps(draft);
        assert_eq!(draft, kept("a", chosen));
        assert_eq!(ui.cx.windows().len(), windows - 1);

        let mut ui = Ui::new(cx, usual(!chosen));
        ui.show(NEW);
        // Whoever is faster than git gets what they chose too.
        let id = loop {
            let (id, call) = ui.next();
            if matches!(call, Call::Draft { .. }) {
                break id;
            }
        };
        ui.reply(id, Ok(Reply::Draft(draft)));
        assert_eq!(ui.choice(), Some(chosen));
        ui.keys("enter");
        assert_eq!(ui.started().1, chosen);
    }
}

/// Another thread can finish meanwhile, and then it is the last one.
#[gpui::test]
fn what_somebody_saw_while_they_wrote_is_there_after_the_window_was_closed(
    cx: &mut TestAppContext,
) {
    for seen in [true, false] {
        let mut ui = Ui::new(cx, usual(seen));
        ui.show(NEW);
        ui.repository(true);
        ui.draft("");
        ui.keys("a");
        let draft = ui.keeps(Draft::default());
        let mut ui = Ui::new(cx, usual(!seen));
        ui.show(NEW);
        assert_eq!(ui.keeps(draft.clone()), draft);
        assert_eq!((ui.text().as_str(), ui.choice()), ("a", Some(seen)));
        // Without a word there is no choice to keep.
        ui.keys("backspace");
        assert_eq!(ui.keeps(draft), Draft::default());
        ui.show(Showing::Thread(TWO));
        ui.show(NEW);
        assert_eq!(ui.choice(), Some(!seen));
    }
}

#[gpui::test]
fn a_choice_in_another_window_changes_this_one_unless_it_chose_as_well(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, usual(false));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    ui.keys("a");
    ui.keeps(Draft::default());
    let place = Place::NewIn(PROJECT);
    let news = |prompt| ServerMsg::Draft { place, prompt };
    ui.push(news(kept("a", true)));
    assert_eq!((ui.text().as_str(), ui.choice()), ("a", Some(true)));
    assert!(ui.calls.is_empty());
    // This window chooses, and hears of the other one before its own choice is there.
    disconnect(&mut ui);
    ui.keys("ctrl-shift-w");
    assert_eq!(ui.choice(), Some(false));
    reconnect(&mut ui);
    let other = kept("b", true);
    assert_eq!(ui.keeps(other), kept("b", false));
    assert_eq!((ui.text().as_str(), ui.choice()), ("b", Some(false)));
    // The message went out from the other one.
    ui.push(news(Draft::default()));
    assert_eq!((ui.text().as_str(), ui.choice()), ("", Some(false)));

    // Both chose before this one knew that there is a draft.
    let mut ui = Ui::new(cx, usual(true));
    ui.show(NEW);
    ui.repository(true);
    ui.keys("a ctrl-shift-w");
    assert_eq!(ui.keeps(kept("b", true)), kept("b\n\na", false));
    assert_eq!(ui.choice(), Some(false));
}

#[gpui::test]
fn with_room_for_an_icon_only_the_status_line_says_where_it_will_run(cx: &mut TestAppContext) {
    const WHERE: &str = "The next message will run in a new worktree.";
    let mut ui = Ui::new(cx, usual(false));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    let resize = |ui: &mut Ui, width: f32| {
        ui.cx
            .simulate_resize(gpui::size(gpui::px(width), gpui::px(700.)));
        ui.cx.run_until_parked();
        ui.cx.debug_bounds("start label").is_some()
    };
    assert!(!resize(&mut ui, 400.));
    assert_eq!(ui.says(), "");
    ui.keys("ctrl-shift-w");
    assert_eq!(ui.says(), WHERE);
    assert!(ui.cx.debug_bounds("status None").is_some());
    assert!(resize(&mut ui, 1200.));
    assert_eq!(ui.says(), "");
    assert!(!resize(&mut ui, 400.));
    assert_eq!(ui.says(), WHERE);
    ui.show(Showing::Thread(TWO));
    assert_eq!(ui.says(), "");
    ui.show(NEW);
    ui.keys("ctrl-shift-w");
    assert_eq!(ui.says(), WHERE);
    ui.keys("a enter");
    ui.started();
    assert_eq!(ui.says(), "Creating the worktree");
}

#[gpui::test]
fn the_composer_says_that_git_works_and_keeps_the_message_when_it_fails(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, usual(true));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    ui.keys("a");
    assert_eq!(ui.says(), "");
    ui.keys("enter");
    let (id, _, request) = ui.started();
    assert_eq!(ui.says(), "Creating the worktree");
    assert!(ui.cx.debug_bounds("status Some(Working)").is_some());
    // There is nothing to stop yet.
    assert!(ui.cx.debug_bounds("stop").is_none());
    assert!(!ui.pane.read_with(ui.cx, |pane, cx| pane.counts(cx)));
    ui.show(Showing::Thread(TWO));
    assert_eq!(ui.says(), "");
    ui.show(NEW);
    assert_eq!(ui.says(), "Creating the worktree");
    ui.error(id, ErrorCode::Internal);
    assert_eq!(ui.says(), "");
    assert_eq!(ui.fault().unwrap(), "Try later.");
    assert_eq!(ui.text(), "a");
    // Another try, this time in the project itself.
    ui.keys("ctrl-shift-w enter");
    let (id, worktree, again) = ui.started();
    assert_eq!((worktree, again), (false, request));
    assert_eq!(ui.says(), "");
    ui.reply(id, Ok(Reply::Thread(TWO)));
    assert_eq!(ui.update(|p, _, _| p.showing()), Some(Showing::Thread(TWO)));
}

#[gpui::test]
fn it_asks_again_when_the_connection_is_back(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    disconnect(&mut ui);
    ui.show(NEW);
    assert_eq!(ui.choice(), None);
    reconnect(&mut ui);
    ui.repository(true);
    assert_eq!(ui.choice(), Some(false));
}

#[gpui::test]
fn the_mode_of_the_agent_stands_beside_send_and_gives_way_first(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, shell());
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    assert!(ui.cx.debug_bounds("mode").is_none());
    let mut account = shell().accounts[0].clone();
    account.mode = Some(Mode {
        name: "bypass".into(),
        full: true,
    });
    ui.push(ServerMsg::Account(account));
    let mut seen = vec![];
    for window in (300..1200).rev().step_by(4) {
        ui.cx
            .simulate_resize(gpui::size(gpui::px(window as f32), gpui::px(700.)));
        ui.cx.run_until_parked();
        let mut at = |name| ui.cx.debug_bounds(name);
        let (mode, translate, microphone, send, start) = (
            at("mode").unwrap(),
            at("translate").unwrap(),
            at("microphone").unwrap(),
            at("send").unwrap(),
            at("start").unwrap(),
        );
        assert_eq!(translate.left() - mode.right(), gpui::px(8.), "{window}");
        assert_eq!(
            microphone.left() - translate.right(),
            gpui::px(8.),
            "{window}"
        );
        assert_eq!(send.left() - microphone.right(), gpui::px(8.), "{window}");
        assert!(start.right() < mode.left(), "{window}");
        let words = ["mode words", "start label"].map(|name| at(name).is_some());
        if seen.last() != Some(&words) {
            seen.push(words);
        }
    }
    assert_eq!(seen, [[true, true], [false, true], [false, false]]);
    // It is there in a thread that runs too.
    ui.show(Showing::Thread(TWO));
    assert!(ui.cx.debug_bounds("mode").is_some());
}

/// The words of the others say what the thread will run with.
#[gpui::test]
fn the_choice_of_a_place_loses_its_word_before_another_one_is_cut(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads.clear();
    s.projects[0].config = Some(config(1));
    let mut ui = Ui::new(cx, s);
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    let widths = |ui: &mut Ui, window: usize| {
        ui.cx
            .simulate_resize(gpui::size(gpui::px(window as f32), gpui::px(700.)));
        ui.cx.run_until_parked();
        let mut width = |name| Some(ui.cx.debug_bounds(name)?.size.width);
        let others = ["account", "model", "effort"].map(|name| width(name).unwrap());
        let send = ui.cx.debug_bounds("send").unwrap();
        let start = ui.cx.debug_bounds("start").unwrap();
        assert!(start.right() <= send.left(), "{window}");
        let word = ui.cx.debug_bounds("start label").is_some();
        (others, word, start.size.width)
    };
    let (whole, word, wide) = widths(&mut ui, 900);
    assert!(word);
    let mut narrow = None;
    for window in (300..900).rev().step_by(4) {
        let (others, word, own) = widths(&mut ui, window);
        if word {
            assert_eq!((others, own, narrow), (whole, wide, None), "{window}");
        } else if narrow.is_none() {
            assert_eq!(others, whole, "{window}");
            narrow = Some(own);
        } else {
            assert_eq!(narrow, Some(own), "{window}");
        }
    }
    assert!(narrow.unwrap() < wide / 2.);
    let (others, word, _) = widths(&mut ui, 300);
    assert!(!word && others[0] < whole[0]);
    // It works without its word.
    ui.click("start");
    assert_eq!(ui.choice(), Some(true));
    assert!(ui.focused());
}

#[gpui::test]
fn a_draft_keeps_its_choice_while_there_is_nothing_to_choose(cx: &mut TestAppContext) {
    for last_place in [true, false] {
        let mut data = usual(last_place);
        data.off.insert(Feature::Worktree);
        let mut ui = Ui::new(cx, data);
        ui.show(NEW);
        let (id, call) = next_call(&ui.calls);
        assert!(matches!(call, Call::Draft { .. }));
        ui.reply(id, Ok(Reply::Draft(kept("first", true))));
        assert!(ui.calls.is_empty());
        assert_eq!(ui.choice(), None);
        ui.keys("ctrl-shift-w end a");
        let draft = ui.keeps(kept("first", true));
        assert_eq!(draft, kept("firsta", true));
        ui.keys("enter");
        let (id, worktree, _) = ui.started();
        assert!(!worktree);
        assert_eq!(ui.says(), "");
        ui.error(id, ErrorCode::Busy);
        ui.push(ServerMsg::Off(Default::default()));
        assert_eq!(ui.choice(), Some(true));
        let (id, call) = next_call(&ui.calls);
        assert_eq!(call, Call::InRepository { project: PROJECT });
        ui.push(ServerMsg::Off([Feature::Phone].into()));
        assert!(ui.calls.is_empty());
        ui.reply(id, Ok(Reply::InRepository(true)));
        ui.push(ServerMsg::Off([Feature::Worktree].into()));
        assert_eq!(ui.choice(), None);
        assert!(ui.calls.is_empty());
        ui.push(ServerMsg::Off(Default::default()));
        assert!(ui.calls.is_empty());
        ui.keys("enter");
        assert!(ui.started().1);
    }
}
