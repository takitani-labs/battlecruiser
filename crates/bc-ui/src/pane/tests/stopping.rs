use super::*;
use bc_proto::{End, Outcome, Pending, PendingState, RequestId, Transcript};

fn pending(n: u128, state: PendingState) -> Pending {
    Pending {
        request: RequestId::from_u128(n),
        prompt: format!("word{n}").into(),
        state,
    }
}

#[gpui::test]
fn escape_and_control_period_only_interrupt_turns(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            activity: Activity::Working,
            ..Default::default()
        }),
    );
    ui.keys("a escape");
    assert_eq!(ui.text(), "a");
    assert!(ui.calls.is_empty());
    ui.keys("ctrl-.");
    assert_eq!(
        ui.next().1,
        Call::Stop {
            thread: ONE,
            force: false
        }
    );
    assert!(ui.focused());
    ui.keys("backspace ctrl-shift-a escape");
    assert!(ui.calls.is_empty());
    assert!(ui.focused());
    ui.keys("escape");
    assert_eq!(
        ui.next().1,
        Call::Stop {
            thread: ONE,
            force: false
        }
    );
    ui.live(Live {
        activity: Activity::Stopping { since: now() },
        ..Default::default()
    });
    ui.keys("ctrl-.");
    assert!(ui.calls.is_empty());
    assert!(ui.cx.debug_bounds("stop").is_none());
    ui.live(Live {
        activity: Activity::Stopping {
            since: now() - 10001,
        },
        ..Default::default()
    });
    ui.click("stop");
    assert_eq!(
        ui.next().1,
        Call::Stop {
            thread: ONE,
            force: true
        }
    );
    assert!(ui.focused());
}

#[gpui::test]
fn a_background_process_requires_a_click(cx: &mut TestAppContext) {
    let mut t = bc_proto::Transcript::default();
    t.live.background.push("npm run dev".into());
    let mut ui = Ui::open(cx, t);
    ui.keys("ctrl-. ctrl-. escape");
    assert!(ui.calls.is_empty());
    ui.click("stop");
    assert_eq!(
        ui.next().1,
        Call::Stop {
            thread: ONE,
            force: true
        }
    );
}

#[gpui::test]
fn stop_returns_only_newly_unread_messages_in_order(cx: &mut TestAppContext) {
    let mut t = running(Live {
        activity: Activity::Working,
        pending: vec![
            pending(1, PendingState::NotSent),
            pending(2, PendingState::Waiting),
            pending(3, PendingState::Waiting),
        ],
        ..Default::default()
    });
    let mut ui = Ui::open(cx, t.clone());
    ui.keys("a enter");
    let (id, _) = ui.sent("a");
    ui.reply(id, Ok(Reply::Done));
    ui.keys("b");
    ui.click("stop");
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::Stop {
            thread: ONE,
            force: false
        }
    );
    ui.reply(id, Ok(Reply::Done));
    // Claude names the cancelled ones one by one.
    t.live.pending[1].state = PendingState::NotSent;
    ui.live(t.live.clone());
    assert!(ui.calls.is_empty());
    t.page.turns[0].end = Some(End {
        at: now(),
        outcome: Outcome::Stopped,
    });
    t.live.activity = Activity::Resting;
    for p in &mut t.live.pending {
        p.state = PendingState::NotSent;
    }
    ui.push(ServerMsg::Change(Change {
        thread: ONE,
        turns: t.page.turns,
        items: vec![],
        removed: vec![],
        live: Some(t.live),
    }));
    for n in 2..=3 {
        let (id, call) = ui.next();
        assert_eq!(
            call,
            Call::TakeBack {
                thread: ONE,
                request: RequestId::from_u128(n)
            }
        );
        ui.reply(id, Ok(Reply::Done));
    }
    assert!(ui.focused());
    assert_eq!(ui.text(), "word2\n\nword3\n\nb");
    ui.keys("enter");
    ui.sent("word2\n\nword3\n\nb");
}

#[gpui::test]
fn a_stop_in_another_window_does_not_take_anything(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            pending: vec![pending(4, PendingState::Waiting)],
            ..Default::default()
        }),
    );
    ui.live(Live {
        pending: vec![pending(4, PendingState::NotSent)],
        ..Default::default()
    });
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn escape_never_stops_a_question(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            asks: vec![OpenAsk {
                id: AskId(9),
                ask: Ask::Questions(vec![]),
            }],
            ..Default::default()
        }),
    );
    ui.keys("escape ctrl-j escape");
    assert!(ui.focused());
    assert!(ui.calls.is_empty());
    ui.keys("ctrl-.");
    assert_eq!(
        ui.next().1,
        Call::Stop {
            thread: ONE,
            force: false
        }
    );
}

#[gpui::test]
fn switching_during_stop_recovers_text_only_in_its_thread(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            pending: vec![pending(4, PendingState::Waiting)],
            ..Default::default()
        }),
    );
    ui.keys("escape");
    let (id, _) = ui.next();
    ui.reply(id, Ok(Reply::Done));
    ui.show(NEW);
    ui.draft("other");
    ui.live(Live {
        pending: vec![pending(4, PendingState::NotSent)],
        ..Default::default()
    });
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request: RequestId::from_u128(4)
        }
    );
    ui.reply(id, Ok(Reply::Done));
    ui.draft("saved");
    ui.saves(Place::Thread(ONE), "saved\n\nword4");
    assert_eq!(ui.text(), "other");
    assert!(ui.focused());
}

#[gpui::test]
fn stop_also_recovers_a_send_whose_ack_is_in_flight(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            activity: Activity::Working,
            ..Default::default()
        }),
    );
    ui.keys("a enter ctrl-.");
    let (sent, request) = ui.sent("a");
    let (id, _) = ui.next();
    ui.reply(id, Ok(Reply::Done));
    ui.live(Live {
        activity: Activity::Stopping { since: now() },
        ..Default::default()
    });
    ui.live(Live {
        pending: vec![Pending {
            request,
            prompt: "a".into(),
            state: PendingState::NotSent,
        }],
        ..Default::default()
    });
    let (id, call) = ui.next();
    assert_eq!(
        call,
        Call::TakeBack {
            thread: ONE,
            request
        }
    );
    ui.reply(id, Ok(Reply::Done));
    ui.reply(sent, Ok(Reply::Done));
    assert_eq!(ui.text(), "a");
    ui.keys("enter");
    assert_ne!(ui.sent("a").1, request);
}

#[gpui::test]
fn a_turn_stop_press_cannot_force_stop(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Live::default()));
    let point = ui.cx.debug_bounds("stop").unwrap().center();
    ui.cx
        .simulate_mouse_down(point, gpui::MouseButton::Left, Modifiers::default());
    ui.live(Live {
        activity: Activity::Stopping {
            since: now() - 11000,
        },
        ..Default::default()
    });
    assert!(ui.cx.debug_bounds("stop").unwrap().contains(&point));
    ui.cx
        .simulate_mouse_up(point, gpui::MouseButton::Left, Modifiers::default());
    assert!(ui.calls.is_empty());
}

#[gpui::test]
fn escape_waits_for_a_loaded_conversation_without_asks(cx: &mut TestAppContext) {
    let mut s = shell();
    s.threads[0].state = State::Working;
    let mut ui = Ui::new(cx, s);
    ui.show(Showing::Thread(ONE));
    ui.keys("escape");
    ui.opened(running(Live::default()));
    ui.draft("");
    assert!(ui.calls.is_empty());
    ui.keys("escape");
    assert!(matches!(ui.next().1, Call::Stop { force: false, .. }));
}

#[gpui::test]
fn a_message_taken_back_goes_in_front_and_focuses_the_field(cx: &mut TestAppContext) {
    let live = Live {
        pending: vec![pending(1, PendingState::NotSent)],
        ..Default::default()
    };
    let mut ui = Ui::open(
        cx,
        Transcript {
            live,
            ..Default::default()
        },
    );
    ui.keys("b");
    for (gone, text) in [(true, "b"), (false, "word1\n\nb")] {
        ui.click("transcript");
        ui.keys("end enter");
        let (id, call) = ui.next();
        assert_eq!(
            call,
            Call::TakeBack {
                thread: ONE,
                request: RequestId::from_u128(1)
            }
        );
        if gone {
            ui.error(id, ErrorCode::Gone);
        } else {
            ui.reply(id, Ok(Reply::Done));
        }
        assert_eq!(ui.text(), text);
        assert_eq!(ui.focused(), !gone);
    }
}

#[gpui::test]
fn a_message_that_comes_back_leaves_an_open_picker_alone(cx: &mut TestAppContext) {
    let live = Live {
        pending: vec![pending(1, PendingState::Waiting)],
        ..Default::default()
    };
    let mut ui = Ui::open(cx, running(live));
    ui.click("transcript");
    ui.keys("end enter");
    let (id, _) = ui.next();
    ui.keys("ctrl-shift-a");
    ui.reply(id, Ok(Reply::Done));
    ui.keys("b");
    assert_eq!(ui.text(), "word1");
    assert!(ui.update(|p, _, _| p.menu.is_some()));
}

#[gpui::test]
fn a_lost_take_back_reply_returns_the_text(cx: &mut TestAppContext) {
    let mut ui = Ui::open(
        cx,
        running(Live {
            pending: vec![pending(1, PendingState::Waiting)],
            ..Default::default()
        }),
    );
    ui.keys("escape");
    let (id, _) = ui.next();
    ui.reply(id, Ok(Reply::Done));
    ui.live(Live {
        pending: vec![pending(1, PendingState::NotSent)],
        ..Default::default()
    });
    assert!(matches!(ui.next().1, Call::TakeBack { .. }));
    let again = vec![(RequestId::from_u128(1), "word1".into())];
    ui.update(|p, window, cx| p.take_back(ONE, again, window, cx));
    assert!(ui.calls.is_empty());
    ui.live(Live::default());
    sending::disconnect(&mut ui);
    assert_eq!(ui.text(), "word1");
}

#[gpui::test]
fn a_forced_stop_also_brings_back_what_waited_for_the_first_one(cx: &mut TestAppContext) {
    let live = |activity, first, second| Live {
        activity,
        pending: vec![pending(1, first), pending(2, second)],
        ..Default::default()
    };
    let (waiting, not_sent) = (PendingState::Waiting, PendingState::NotSent);
    let mut ui = Ui::open(cx, running(live(Activity::Working, waiting, waiting)));
    ui.keys("ctrl-.");
    let (id, _) = ui.next();
    ui.reply(id, Ok(Reply::Done));
    let since = now() - 10_001;
    ui.live(live(Activity::Stopping { since }, not_sent, waiting));
    ui.click("stop");
    let (id, _) = ui.next();
    ui.reply(id, Ok(Reply::Done));
    ui.live(live(Activity::Resting, not_sent, not_sent));
    for _ in 0..2 {
        let (id, call) = ui.next();
        assert!(matches!(call, Call::TakeBack { .. }));
        ui.reply(id, Ok(Reply::Done));
    }
    assert_eq!(ui.text(), "word1\n\nword2");
}

#[gpui::test]
fn a_stop_that_fails_does_not_speak_of_a_message(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Live::default()));
    ui.keys("ctrl-.");
    assert!(matches!(ui.next().1, Call::Stop { .. }));
    super::sending::disconnect(&mut ui);
    assert_eq!(
        ui.fault().unwrap(),
        "The connection was lost before the daemon answered."
    );
}

#[gpui::test]
fn a_long_press_of_escape_drops_an_accent_and_does_not_stop_the_turn(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Live::default()));
    ui.update(|p, w, cx| {
        p.field.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "~", None, w, cx);
        })
    });
    ui.hold("escape", 5);
    assert_eq!(ui.text(), "");
    assert!(ui.calls.is_empty());
    ui.keys("a backspace escape");
    assert!(matches!(ui.next().1, Call::Stop { .. }));
}

#[gpui::test]
fn the_reason_of_a_retry_can_take_a_second_line(cx: &mut TestAppContext) {
    let mut ui = Ui::open(cx, running(Live::default()));
    for (words, height) in [(2, 20.), (25, 40.), (400, 40.)] {
        let why = vec!["reason"; words].join(" ");
        let line = format!("Retrying now: {why}.").leak();
        let activity = Activity::Retrying {
            attempt: 0,
            of: 0,
            at: 0,
            why,
        };
        ui.live(Live {
            activity,
            ..Default::default()
        });
        let text = ui.cx.debug_bounds(line).unwrap();
        assert_eq!(text.size.height, gpui::px(height), "{words}");
    }
}
