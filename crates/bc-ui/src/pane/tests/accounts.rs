//! What a change of account says, and what it offers.

use super::*;
use bc_proto::{Content, End, Failure, Item, ItemId, Outcome, Status};

/// Two of Claude, two of Kimi, one of Grok and two of Codex. Those of Claude and of Codex share what they know.
fn world() -> Shell {
    let mut shell = shell();
    let accounts = [
        ("Claude", "personal"),
        ("Claude", "client"),
        ("Kimi", "personal"),
        ("Kimi", "client"),
        ("Grok", "default"),
        ("Codex", "personal"),
        ("Codex", "client"),
    ];
    let any = shell.accounts.remove(0);
    shell.accounts = (1..)
        .zip(accounts)
        .map(|(id, (agent, name))| Account {
            id: AccountId(id),
            engine: agent.to_lowercase(),
            agent: agent.into(),
            shares: ["Claude", "Codex"].contains(&agent),
            signs_in: true,
            name: name.into(),
            ..any.clone()
        })
        .collect();
    shell
}

/// The accounts of its turns, 0 for one from before the thread, and those that have the conversations.
fn thread_of(turns: &[i64], sessions: &[i64], outcome: Outcome) -> bc_proto::Transcript {
    let mut t = running(Live {
        sessions: sessions.iter().map(|id| AccountId(*id)).collect(),
        ..Default::default()
    });
    let turn = t.page.turns.remove(0);
    t.page.turns = (1..)
        .zip(turns)
        .map(|(id, account)| Turn {
            id: TurnId(10 * id),
            account: Some(AccountId(*account)).filter(|id| id.0 > 0),
            end: Some(End {
                at: now(),
                outcome: outcome.clone(),
            }),
            ..turn.clone()
        })
        .collect();
    t
}

fn message(turn: i64) -> Item {
    Item {
        id: ItemId(turn + 1),
        turn: Some(TurnId(turn)),
        at: now(),
        ended: Some(now()),
        status: Status::Done,
        content: Content::User("Do it.".into()),
        parts: vec![],
    }
}

/// The thread was on the account `from`, and the person chooses something else.
fn choose(
    cx: &mut TestAppContext,
    mut world: Shell,
    t: bc_proto::Transcript,
    from: i64,
    to: Config,
) -> Ui<'_> {
    world.threads[0].config = config(from);
    let mut ui = Ui::new(cx, world);
    ui.show(Showing::Thread(ONE));
    ui.opened(t);
    ui.draft("");
    ui.update(|p, w, cx| p.configure(to, false, w, cx));
    let (id, call) = ui.next();
    let Call::Configure { config, .. } = call else {
        panic!("{call:?}")
    };
    ui.push(ServerMsg::Thread(Thread {
        config,
        ..thread(ONE)
    }));
    ui.reply(id, Ok(Reply::Done));
    ui
}

#[gpui::test]
fn a_change_of_account_says_what_the_next_agent_knows(cx: &mut TestAppContext) {
    let goes = "The next message runs on Claude client. The conversation goes with it.";
    let kimi = "Kimi client will receive recent messages from this thread when you send.";
    let claude = "Claude personal will receive recent messages from this thread when you send.";
    let codex = "Codex personal will receive recent messages from this thread when you send.";
    let only = "Kimi personal had this conversation last. Choose that one to go on, or start a new thread.";
    for (turns, sessions, to, text) in [
        (&[1][..], &[1][..], 2, goes),
        // It was asked nothing yet, or it lost what it had.
        (&[1], &[], 2, "The next message runs on Claude client."),
        (&[1], &[1], 4, kimi),
        (&[1], &[], 6, codex),
        // Kimi did not get as far as a conversation.
        (&[1, 3], &[1], 4, kimi),
        (&[1, 3], &[1, 3], 1, claude),
        (&[3], &[3], 4, only),
        // It has been long since.
        (&[3, 1], &[1, 3], 4, only),
        // Codex between two others, and back.
        (&[1, 3], &[1, 3], 6, codex),
        (&[1, 3, 6], &[3, 1, 6], 1, claude),
        (&[6, 1], &[1, 6], 6, codex),
        // Nobody has seen yet that the conversation goes with it.
        (&[6], &[6], 7, "The next message runs on Codex client."),
        // It was refused there, and this one has it.
        (
            &[6, 7],
            &[6],
            6,
            "The next message runs on Codex personal. The conversation goes with it.",
        ),
        // The account that has it is chosen again after another tried.
        (
            &[3, 4],
            &[3],
            3,
            "The next message runs on Kimi personal. The conversation goes with it.",
        ),
        // A session that was continued is for one account, and nobody has written yet.
        (&[0], &[1], 2, goes),
        (&[0, 0], &[1], 4, kimi),
        (&[0], &[3], 4, only),
        (
            &[0, 2],
            &[2],
            1,
            "The next message runs on Claude personal. The conversation goes with it.",
        ),
    ] {
        let from = *sessions.iter().chain(turns).rfind(|id| **id > 0).unwrap();
        let t = thread_of(turns, sessions, Outcome::Completed);
        let mut ui = choose(cx, world(), t, from, config(to));
        let next = ui.update(|p, _, cx| p.next_message(cx));
        assert_eq!(next.as_deref(), Some(text), "{turns:?} {sessions:?} {to}");
    }
}

#[gpui::test]
fn an_account_without_the_conversation_is_named_until_another_is_chosen(cx: &mut TestAppContext) {
    let mut world = world();
    world.threads[0].config = config(4);
    let mut ui = Ui::new(cx, world);
    ui.show(Showing::Thread(ONE));
    // The person chose it before and sent nothing, or the message came back.
    for turns in [&[3][..], &[3, 4]] {
        let t = thread_of(turns, &[3], Outcome::Completed);
        ui.push(ServerMsg::Change(Change {
            thread: ONE,
            live: Some(t.live.clone()),
            items: vec![],
            turns: t.page.turns.clone(),
            removed: vec![],
        }));
        if turns.len() == 1 {
            ui.opened(t);
        }
        let next = ui.update(|p, _, cx| p.next_message(cx)).unwrap();
        assert!(
            next.starts_with("Kimi personal had this conversation last."),
            "{next}"
        );
    }
    // The daemon says so when the conversation begins there after all.
    ui.live(Live {
        sessions: vec![AccountId(4)],
        ..Default::default()
    });
    assert_eq!(ui.update(|p, _, cx| p.next_message(cx)), None);
}

#[gpui::test]
fn the_account_that_a_session_is_for_goes_on_without_a_word(cx: &mut TestAppContext) {
    for (chosen, says) in [(1, false), (2, true)] {
        let mut world = world();
        world.threads[0].config = config(chosen);
        let mut ui = Ui::new(cx, world);
        ui.show(Showing::Thread(ONE));
        // How an old turn ended says nothing about an account.
        let why = Failure::Agent {
            message: "You've hit your limit".into(),
        };
        ui.opened(thread_of(&[0], &[1], Outcome::Failed(why)));
        let next = ui.update(|p, _, cx| p.next_message(cx));
        assert_eq!(next.is_some(), says, "{chosen}");
        assert_eq!(ui.text(), "");
    }
}

#[gpui::test]
fn continue_is_offered_only_to_who_knows_what(cx: &mut TestAppContext) {
    let limit = Outcome::Failed(Failure::Limit {
        name: "weekly".into(),
        until: None,
    });
    let out = Outcome::Failed(Failure::SignedOut {
        command: "login".into(),
    });
    let haiku = Config {
        model: Some("haiku".into()),
        effort: None,
        ..config(1)
    };
    for (outcome, from, to, told, text) in [
        (&limit, 1, 2, true, "Continue."),
        (&limit, 1, 3, true, "Continue."),
        (&limit, 3, 1, true, "Continue."),
        (&limit, 1, 6, true, "Continue."),
        (&limit, 1, 6, false, ""),
        (&limit, 3, 4, true, ""),
        (&limit, 6, 7, true, "Continue."),
        (&out, 1, 2, true, "Continue."),
        // It never got the message.
        (&out, 1, 2, false, ""),
        (&out, 1, 5, true, "Continue."),
        (&Outcome::Completed, 1, 2, true, ""),
        (&limit, 1, 1, true, ""),
    ] {
        let mut t = thread_of(&[from], &[1, 3, 6], outcome.clone());
        if told {
            t.page.items.push(message(10));
        }
        let chosen = if from == to {
            haiku.clone()
        } else {
            config(to)
        };
        let mut ui = choose(cx, world(), t, from, chosen);
        assert_eq!(ui.text(), text, "{from} {to} {told} {outcome:?}");
    }
}

#[gpui::test]
fn what_an_account_does_not_have_is_said_until_the_next_message(cx: &mut TestAppContext) {
    let world = || {
        let mut world = world();
        for n in [1, 4] {
            world.accounts[n].models.remove(0);
        }
        world
    };
    let claude = "Claude client has no Opus 5.6. The next message runs on its default model.";
    let grok = "Grok has no Opus 5.6. The next message runs on its default model.";
    let part = format!("{grok} It will also receive recent messages from this thread.");
    let mut ui = Ui::new(cx, world());
    let next = |ui: &mut Ui<'_>| ui.update(|p, _, cx| p.next_message(cx));
    ui.show(NEW);
    ui.draft("");
    ui.update(|p, w, cx| p.configure(config(5), false, w, cx));
    assert_eq!(next(&mut ui).as_deref(), Some(grok));

    for (to, text) in [(2, claude), (5, &part)] {
        let t = thread_of(&[1], &[1], Outcome::Completed);
        let mut ui = choose(cx, world(), t, 1, config(to));
        assert_eq!(next(&mut ui).as_deref(), Some(text));
        // Another window chooses a model that it has.
        let default = ui.update(|p, _, cx| p.config(cx)).unwrap();
        let row = |config| {
            ServerMsg::Thread(Thread {
                config,
                ..thread(ONE)
            })
        };
        ui.push(row(Config {
            model: Some("haiku".into()),
            ..default.clone()
        }));
        assert!(!next(&mut ui).unwrap().contains("Opus"));
        ui.push(row(default));
        assert_eq!(next(&mut ui).as_deref(), Some(text));
        let turns = thread_of(&[1, to], &[], Outcome::Completed).page.turns;
        ui.push(ServerMsg::Change(Change {
            thread: ONE,
            live: None,
            items: vec![],
            turns,
            removed: vec![],
        }));
        assert_eq!(next(&mut ui), None);
    }
}

#[gpui::test]
fn the_names_of_accounts_can_take_a_second_line(cx: &mut TestAppContext) {
    for (name, height) in [("client".into(), 20.), ("client ".repeat(40), 40.)] {
        let mut world = world();
        world.accounts[2].name = name;
        let t = thread_of(&[3], &[3], Outcome::Completed);
        let mut ui = choose(cx, world, t, 3, config(4));
        let line = ui.update(|p, _, cx| p.next_message(cx)).unwrap();
        let text = ui.cx.debug_bounds(line.leak()).unwrap();
        assert_eq!(text.size.height, gpui::px(height));
    }
}
