use super::*;
use crate::link::{Down, Event};
use crate::shell::dialog::Dialog;
use crate::shell::tests::{Fixture, focused, hold, key, setup, snapshot};
use crate::store::{next_call, next_watch};
use bc_proto::{CallError, ErrorCode, ServerMsg, Shell as Snapshot};
use gpui::{Keystroke, Modifiers, TestAppContext, VisualTestContext, size};

fn accounts(n: i64) -> Snapshot {
    let mut data = snapshot(0);
    data.search = None;
    let base = data.accounts.remove(0);
    data.accounts = (1..=n)
        .map(|id| Account {
            id: AccountId(id),
            used: None,
            agent: if id % 2 == 1 { "Claude" } else { "Codex" }.into(),
            name: format!("Café {id}"),
            home: format!("/me/team/work-{id}"),
            ..base.clone()
        })
        .collect();
    data
}

fn dialog(app: &Fixture, cx: &mut VisualTestContext) -> Entity<Accounts> {
    focused(cx, context::ACCOUNTS);
    let (id, call) = app.call();
    assert_eq!(call, Call::LookForAccounts);
    app.reply(id, Reply::Done, cx);
    app.shell.read_with(cx, |s, cx| {
        let Dialog::Settings(view, _) = &s.layer.as_ref().unwrap().content else {
            panic!()
        };
        view.read(cx).accounts.clone()
    })
}

fn click(cx: &mut VisualTestContext, name: &'static str) {
    let at = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_first_window_asks_once_and_escape_does_not_choose(cx: &mut TestAppContext) {
    let mut data = accounts(2);
    data.projects.clear();
    let (app, cx) = setup(cx, data.clone());
    let view = dialog(&app, cx);
    focused(cx, "Input");
    view.read_with(cx, |v, cx| {
        assert_eq!(v.counts(0..v.rows.len(), cx), (0, 2));
        assert!(!v.searches(cx));
        assert_eq!(v.cursor, 0);
    });
    key(cx, "ctrl-enter down enter escape");
    assert!(app.sent.is_empty());
    app.push(ServerMsg::Account(data.accounts.remove(0)), cx);
    assert!(cx.debug_bounds("accounts").is_none());
    click(cx, "choose here");
    let view = dialog(&app, cx);
    key(cx, "enter tab tab");
    focused(cx, context::BUTTON);
    key(cx, "space");
    assert!(view.read_with(cx, |v, cx| v.searches(cx)));
    key(cx, "enter");
    assert!(!view.read_with(cx, |v, cx| v.searches(cx)));
    key(cx, "ctrl-enter ctrl-enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Choose {
            accounts: vec![(AccountId(1), true), (AccountId(2), false)],
            search: false,
        }
    );
    assert!(app.sent.is_empty());
    app.push(ServerMsg::Search(false), cx);
    app.reply(id, Reply::Done, cx);
    focused(cx, context::CHOOSE_LAYOUT);
    key(cx, "ctrl-enter");
    focused(cx, context::ADD_PROJECT);
    assert!(matches!(next_call(&app.sent).1, Call::ListFolder { .. }));
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn a_window_showing_a_thread_does_not_ask_for_accounts(cx: &mut TestAppContext) {
    let mut data = accounts(1);
    data.threads = snapshot(1).threads;
    let (app, cx) = setup(cx, data);
    assert_eq!(app.showing(cx), Some(Showing::Thread(ThreadId(1))));
    assert!(app.shell.read_with(cx, |s, _| s.layer.is_none()));
}

#[gpui::test]
fn the_first_account_can_arrive_after_the_window_opens(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, Snapshot::default());
    assert!(cx.debug_bounds("accounts").is_none());
    app.push(ServerMsg::Account(accounts(1).accounts.remove(0)), cx);
    dialog(&app, cx);
    assert!(cx.debug_bounds("new accounts").is_none());
    key(cx, "escape");
    assert!(
        cx.debug_bounds("Battlecruiser found 1 account and does not use it.")
            .is_some()
    );
    key(cx, "ctrl-,");
    dialog(&app, cx);
}

#[gpui::test]
fn the_default_account_shows_the_agent_but_still_matches_its_name(cx: &mut TestAppContext) {
    let mut data = accounts(1);
    data.accounts[0].name = "default".into();
    let (app, cx) = setup(cx, data);
    dialog(&app, cx);
    key(cx, "d e f");
    assert!(cx.debug_bounds("account name Claude").is_some());
}

#[gpui::test]
fn an_empty_list_says_which_filter_matched_nothing(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, accounts(2));
    dialog(&app, cx);
    key(cx, "z");
    assert!(cx.debug_bounds("No account matches \"z\".").is_some());
}

#[gpui::test]
fn thousands_of_accounts_filter_and_save_in_full(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, accounts(5000));
    let view = dialog(&app, cx);
    cx.simulate_resize(size(px(640.), px(480.)));
    cx.run_until_parked();
    let bounds = cx.debug_bounds("accounts").unwrap();
    assert!(
        bounds.bottom() <= px(480.) && bounds.right() <= px(640.),
        "{bounds:?}"
    );
    assert!(cx.debug_bounds("account row 0").is_some());
    assert!(cx.debug_bounds("account row 200").is_none());
    view.read_with(cx, |v, _| {
        assert_eq!(v.rows.len(), 5002);
        assert!(matches!(v.rows[0], Row::Group(0, 2500)));
        assert!(matches!(v.rows[2], Row::Account(AccountId(3))));
        assert!(matches!(v.rows[2501], Row::Group(1, 2500)));
    });
    key(cx, "pagedown");
    assert!(view.read_with(cx, |v, _| v.cursor > 0));
    key(cx, "pageup");
    let enter = Keystroke::parse("enter").unwrap();
    hold(cx, enter.clone());
    hold(cx, enter);
    assert_eq!(
        view.read_with(cx, |v, cx| v.counts(0..v.rows.len(), cx)),
        (2500, 5000)
    );
    key(cx, "c o d e x space c a f e space w o r k - 5 0 0 0");
    assert_eq!(view.read_with(cx, |v, _| v.rows.len()), 2);
    click(cx, "select");
    click(cx, "select");
    click(cx, "account row 1");
    focused(cx, "Input");
    key(cx, "z");
    assert!(view.read_with(cx, |v, _| v.rows.is_empty()));
    key(cx, "backspace");
    click(cx, "search sessions");
    click(cx, "use accounts");
    let (id, Call::Choose { accounts, search }) = app.call() else {
        panic!()
    };
    assert!(search);
    assert_eq!(accounts.len(), 5000);
    for (id, used) in accounts {
        assert_eq!(used, id.0 % 2 == 1 || id.0 == 5000);
    }
    app.reply(id, Reply::Done, cx);
    assert!(cx.debug_bounds("accounts").is_none());
}

#[gpui::test]
fn new_accounts_and_untouched_choices_follow_the_daemon(cx: &mut TestAppContext) {
    let mut data = accounts(3);
    data.search = Some(false);
    data.accounts[0].used = Some(true);
    data.accounts[1].used = Some(false);
    let (app, cx) = setup(cx, data.clone());
    click(cx, "new accounts");
    let view = dialog(&app, cx);
    assert!(view.read_with(cx, |v, _| matches!(
        v.rows[v.cursor],
        Row::Account(AccountId(3))
    )));
    key(cx, "enter");
    app.push(ServerMsg::Account(accounts(4).accounts.remove(3)), cx);
    for (a, used) in data.accounts.iter_mut().zip([false, true, false]) {
        a.used = Some(used);
        app.push(ServerMsg::Account(a.clone()), cx);
    }
    app.push(ServerMsg::Search(true), cx);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.counts(0..v.rows.len(), cx), (2, 4));
        assert!(v.searches(cx));
    });
    click(cx, "search sessions");
    app.push(ServerMsg::Search(false), cx);
    app.push(ServerMsg::Search(true), cx);
    key(cx, "ctrl-enter");
    let (id, call) = app.call();
    assert_eq!(
        call,
        Call::Choose {
            accounts: vec![
                (AccountId(1), false),
                (AccountId(2), true),
                (AccountId(3), true),
                (AccountId(4), false)
            ],
            search: false,
        }
    );
    app.reply(id, Reply::Done, cx);
    assert!(cx.debug_bounds("new accounts").is_some());
    let mut last = accounts(4).accounts.remove(3);
    last.present = false;
    app.push(ServerMsg::Account(last), cx);
    assert!(cx.debug_bounds("new accounts").is_none());
}

#[gpui::test]
fn refusal_and_disconnection_keep_the_ticks_for_another_try(cx: &mut TestAppContext) {
    let data = accounts(2);
    let (app, cx) = setup(cx, data.clone());
    let view = dialog(&app, cx);
    key(cx, "down enter ctrl-enter");
    let (id, first) = app.call();
    let error = CallError {
        code: ErrorCode::NotFound,
        message: "No such account.".into(),
    };
    app.store.update(cx, |s, cx| s.reply(id, Err(error), cx));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |v, _| v.error.clone()),
        Some("No such account.".into())
    );
    let lost = Event::Down(Down::Lost("closed".into()));
    app.store.update(cx, |s, cx| s.receive(vec![lost], cx));
    key(cx, "ctrl-enter");
    assert_eq!(
        view.read_with(cx, |v, _| v.error.clone()),
        Some("There was no connection to the daemon.".into())
    );
    let (send, sent) = smol::channel::unbounded();
    app.store
        .update(cx, |s, cx| s.receive(vec![Event::Up { send }], cx));
    let (id, Call::Watch) = next_call(&sent) else {
        panic!()
    };
    app.reply(id, Reply::Shell(data), cx);
    key(cx, "ctrl-enter");
    let (id, retry) = next_call(&sent);
    assert_eq!(retry, first);
    app.reply(id, Reply::Done, cx);
    assert!(cx.debug_bounds("accounts").is_none());
}

#[gpui::test]
fn saving_waits_for_the_new_snapshot_after_a_reconnect(cx: &mut TestAppContext) {
    let mut data = accounts(2);
    data.search = Some(true);
    for a in &mut data.accounts {
        a.used = Some(true);
    }
    let (app, cx) = setup(cx, data.clone());
    key(cx, "ctrl-,");
    dialog(&app, cx);
    let lost = Event::Down(Down::Lost("closed".into()));
    let (send, sent) = smol::channel::unbounded();
    app.store
        .update(cx, |s, cx| s.receive(vec![lost, Event::Up { send }], cx));
    key(cx, "ctrl-enter");
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Watch);
    next_watch(&sent);
    assert!(sent.is_empty());
    data.accounts[0].used = Some(false);
    data.search = Some(false);
    app.reply(id, Reply::Shell(data), cx);
    key(cx, "ctrl-enter");
    assert_eq!(
        next_call(&sent).1,
        Call::Choose {
            accounts: vec![(AccountId(1), false), (AccountId(2), true)],
            search: false,
        }
    );
}

#[gpui::test]
fn losing_the_answer_to_a_save_keeps_the_dialog_and_the_tick(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, accounts(2));
    let view = dialog(&app, cx);
    key(cx, "down enter ctrl-enter");
    assert!(matches!(app.call().1, Call::Choose { .. }));
    let lost = Event::Down(Down::Lost("closed".into()));
    app.store.update(cx, |s, cx| s.receive(vec![lost], cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("accounts").is_some());
    view.read_with(cx, |v, cx| {
        assert_eq!(
            v.error.as_deref(),
            Some("The connection was lost before the daemon answered.")
        );
        assert!(v.saving.is_none());
        assert_eq!(v.counts(1..2, cx), (1, 1));
    });
}

#[gpui::test]
fn a_thread_opens_accounts_from_each_picker_and_returns_to_the_composer(cx: &mut TestAppContext) {
    let mut data = snapshot(1);
    data.accounts[0].models.push(bc_proto::Model {
        id: "one".into(),
        name: "One".into(),
        efforts: vec!["high".into()],
        efforts_later: false,
        effort: None,
        ultracode: false,
    });
    let mut other = accounts(2).accounts.remove(1);
    other.used = Some(false);
    data.accounts.push(other);
    let (app, cx) = setup(cx, data.clone());
    for (open, mouse) in [
        ("ctrl-shift-a", true),
        ("ctrl-shift-m", false),
        ("ctrl-shift-e", false),
        ("ctrl-shift-a", false),
    ] {
        key(cx, open);
        focused(cx, context::PICKER);
        if mouse {
            click(cx, "choose accounts");
        } else {
            assert_eq!(
                cx.debug_bounds("choose accounts").is_some(),
                open == "ctrl-shift-a"
            );
            key(cx, "ctrl-,");
        }
        dialog(&app, cx);
        key(cx, "escape");
        focused(cx, context::COMPOSER);
        assert!(cx.debug_bounds("picker").is_none());
    }
    data.accounts[0].used = Some(false);
    app.push(ServerMsg::Account(data.accounts.remove(0)), cx);
    for open in ["ctrl-shift-a", "click", "x enter"] {
        if open == "click" {
            click(cx, "account");
        } else {
            key(cx, open);
        }
        dialog(&app, cx);
        key(cx, "escape");
        focused(cx, context::COMPOSER);
    }
}

#[gpui::test]
fn an_existing_user_starts_with_suggestions_and_can_reopen_accounts(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, snapshot(0));
    assert!(app.sent.is_empty());
    assert!(cx.debug_bounds("accounts").is_none());
    app.worked_in(&["/work/first"], cx);
    assert_eq!(app.store.read_with(cx, |s, _| s.recent().unwrap().len()), 1);
    click(cx, "in use");
    let view = dialog(&app, cx);
    view.read_with(cx, |v, cx| {
        assert_eq!(v.counts(0..v.rows.len(), cx), (1, 1));
        assert!(v.searches(cx));
    });
}

#[gpui::test]
fn an_empty_dialog_can_find_the_first_account(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, Snapshot::default());
    key(cx, "ctrl-,");
    let view = dialog(&app, cx);
    assert!(view.read_with(cx, |v, _| v.rows.is_empty()));
    assert!(cx.debug_bounds("use accounts").is_none());
    app.push(ServerMsg::Account(accounts(1).accounts.remove(0)), cx);
    focused(cx, "Input");
    key(cx, "enter ctrl-enter");
    assert_eq!(
        app.call().1,
        Call::Choose {
            accounts: vec![(AccountId(1), true)],
            search: false
        }
    );
}

#[gpui::test]
fn features_leaves_the_cursor_and_scroll_in_the_accounts(cx: &mut TestAppContext) {
    let mut data = accounts(500);
    data.search = Some(false);
    let (app, cx) = setup(cx, data);
    key(cx, "ctrl-,");
    let view = dialog(&app, cx);
    key(cx, "c o d e x pagedown pagedown pagedown enter");
    let place = |cx: &VisualTestContext| {
        view.read_with(cx, |s, cx| {
            (
                s.cursor,
                s.scroll.0.borrow().base_handle.offset(),
                s.filter.read(cx).value(),
                s.counts(0..s.rows.len(), cx),
            )
        })
    };
    let before = place(cx);
    assert!(before.0 > 1 && before.1.y < px(0.));
    assert_eq!(before.3, (1, 250));
    key(
        cx,
        "ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-, ctrl-,",
    );
    focused(cx, "Input");
    assert_eq!(place(cx), before);
}

#[gpui::test]
fn a_press_on_an_account_that_goes_away_ticks_nothing(cx: &mut TestAppContext) {
    let mut data = accounts(5);
    let (app, cx) = setup(cx, data.clone());
    let view = dialog(&app, cx);
    let at = cx.debug_bounds("account row 1").unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    data.accounts[0].present = false;
    app.push(ServerMsg::Account(data.accounts.remove(0)), cx);
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |v, cx| v.counts(0..v.rows.len(), cx)),
        (0, 4)
    );
}

#[gpui::test]
fn the_cursor_stays_on_the_same_agent_when_a_group_goes_away(cx: &mut TestAppContext) {
    let mut data = accounts(3);
    data.accounts[2].agent = "Kimi".into();
    let (app, cx) = setup(cx, data.clone());
    let view = dialog(&app, cx);
    key(cx, "down down");
    data.accounts[0].present = false;
    app.push(ServerMsg::Account(data.accounts.remove(0)), cx);
    view.read_with(cx, |v, _| {
        let Row::Group(i, _) = v.rows[v.cursor] else {
            panic!()
        };
        assert_eq!(v.groups[i].agent, "Codex");
    });
}

#[gpui::test]
fn accounts_that_return_above_the_cursor_keep_it_in_sight(cx: &mut TestAppContext) {
    let mut data = accounts(100);
    for a in data.accounts.iter_mut().step_by(2) {
        a.present = false;
    }
    let (app, cx) = setup(cx, data.clone());
    let view = dialog(&app, cx);
    key(cx, "down");
    for mut a in data.accounts.into_iter().step_by(2) {
        a.present = true;
        app.push(ServerMsg::Account(a), cx);
    }
    view.read_with(cx, |v, _| {
        assert_eq!(v.cursor, 52);
        assert!(matches!(v.rows[v.cursor], Row::Account(AccountId(2))));
    });
    assert!(cx.debug_bounds("account row 52").is_some());
}

#[gpui::test]
fn a_missing_account_leaves_the_cursor_at_its_place_or_the_last_row(cx: &mut TestAppContext) {
    let mut data = accounts(6);
    let (app, cx) = setup(cx, data.clone());
    let view = dialog(&app, cx);
    key(cx, "down down");
    data.accounts[2].present = false;
    app.push(ServerMsg::Account(data.accounts[2].clone()), cx);
    assert_eq!(view.read_with(cx, |v, _| v.cursor), 2);
    key(cx, "pagedown");
    data.accounts[5].present = false;
    app.push(ServerMsg::Account(data.accounts.remove(5)), cx);
    view.read_with(cx, |v, _| assert_eq!(v.cursor, v.rows.len() - 1));
}

#[gpui::test]
fn a_group_only_changes_the_rows_left_by_the_filter(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx, accounts(4));
    let view = dialog(&app, cx);
    click(cx, "account row 1");
    assert_eq!(view.read_with(cx, |v, cx| v.counts(1..3, cx)), (1, 2));
    key(cx, "3");
    click(cx, "account row 0");
    key(cx, "backspace");
    assert_eq!(view.read_with(cx, |v, cx| v.counts(1..3, cx)), (2, 2));
    click(cx, "account row 0");
    assert_eq!(view.read_with(cx, |v, cx| v.counts(1..3, cx)), (0, 2));
    key(cx, "escape");
    assert!(app.sent.is_empty());
}

#[gpui::test]
fn the_first_choice_also_asks_where_threads_start(cx: &mut TestAppContext) {
    let mut data = accounts(2);
    data.in_worktrees = true;
    let (app, cx) = setup(cx, data);
    dialog(&app, cx);
    click(cx, "start in worktrees");
    key(cx, "ctrl-enter");
    assert!(app.sent.is_empty());
    click(cx, "account row 1");
    key(cx, "ctrl-enter");
    let (first, call) = app.call();
    let starts = Call::StartInWorktree {
        project: None,
        worktree: Some(false),
    };
    assert_eq!(call, starts);
    let (second, call) = app.call();
    assert!(matches!(call, Call::Choose { .. }));
    app.reply(first, Reply::Done, cx);
    app.push(ServerMsg::Search(false), cx);
    app.reply(second, Reply::Done, cx);
    // Afterwards it is in the settings.
    key(cx, "escape ctrl-,");
    dialog(&app, cx);
    assert!(cx.debug_bounds("start in worktrees").is_none());
}
