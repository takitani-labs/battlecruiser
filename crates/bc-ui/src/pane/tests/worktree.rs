use super::sending::{disconnect, reconnect};
use super::*;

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
        let choice = self.update(|pane, _, _| pane.current().unwrap().start.in_worktree());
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

/// The second thread is the one that was used last.
fn last(in_worktree: bool) -> Shell {
    let mut s = shell();
    s.threads[1].returned = 5;
    s.threads[usize::from(in_worktree)].worktree = worktree();
    s
}

#[gpui::test]
fn a_thread_starts_where_the_last_one_of_its_project_did(cx: &mut TestAppContext) {
    for is in [true, false] {
        let mut s = last(is);
        // The last one of all is in another project.
        s.threads.push(Thread {
            project: ProjectId(11),
            returned: 9,
            worktree: if is { None } else { worktree() },
            ..thread(ThreadId(3))
        });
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
fn its_key_and_a_click_change_the_place(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, last(false));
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
    // The next one is like the last again.
    ui.show(NEW);
    ui.repository(true);
    assert_eq!(ui.choice(), Some(false));
}

#[gpui::test]
fn without_a_repository_there_is_nothing_to_choose(cx: &mut TestAppContext) {
    for had in [true, false] {
        let mut ui = Ui::new(cx, last(had));
        ui.show(NEW);
        // A thread that had a worktree says enough until the daemon knows better.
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
    let mut ui = Ui::new(cx, last(false));
    ui.show(NEW);
    ui.repository(true);
    ui.draft("");
    ui.keys("a");
    let mut newer = thread(ONE);
    newer.returned = 7;
    newer.worktree = worktree();
    ui.push(ServerMsg::Thread(newer));
    assert_eq!(ui.choice(), Some(false));
    let id = {
        ui.show(Showing::Thread(TWO));
        ui.saves(Place::NewIn(PROJECT), "a")
    };
    ui.show(NEW);
    assert_eq!(ui.text(), "a");
    assert_eq!(ui.choice(), Some(false));
    // The daemon has it, so the window lets go of the text until somebody comes back.
    ui.reply(id, Ok(Reply::Done));
    ui.show(Showing::Thread(TWO));
    ui.show(NEW);
    assert_eq!(ui.text(), "");
    assert_eq!(ui.choice(), Some(false));
    loop {
        let (id, call) = ui.next();
        if call
            == (Call::Draft {
                place: Place::NewIn(PROJECT),
            })
        {
            ui.reply(id, Ok(Reply::Draft("a".into())));
            break;
        }
    }
    assert_eq!(ui.text(), "a");
    assert_eq!(ui.choice(), Some(false));
    // With nothing written it is like the last thread again.
    ui.keys("backspace");
    ui.show(Showing::Thread(TWO));
    ui.show(NEW);
    assert_eq!(ui.choice(), Some(true));
}

#[gpui::test]
fn the_composer_says_that_git_works_and_keeps_the_message_when_it_fails(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx, last(true));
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

/// The words of the others say what the thread will run with.
#[gpui::test]
fn the_choice_of_a_place_loses_its_word_before_another_one_is_cut(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads.clear();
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
