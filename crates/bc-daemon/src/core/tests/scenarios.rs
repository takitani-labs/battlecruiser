use super::*;

#[test]
fn start_send_read_and_idempotence() {
    let mut c = empty();
    let out = c.call_as(1, start());
    assert_eq!(launches(&out)[0].cwd, "/p");
    assert_eq!(
        commands(&out),
        [&Control::Message {
            request: req(1),
            history: Some(DEFAULT_AGENT_HINT.into()),
            prompt: "  \n  /test is a command\nmore".into()
        }]
    );
    assert_eq!(reply(out, 1), Ok(Reply::Thread(T)));
    assert_eq!(c.row().title, "/test is a command");
    assert_eq!(c.row().returned, c.now);
    assert_eq!(c.current().live.activity, Activity::Starting);
    assert_eq!(c.ok(start()), Reply::Thread(T));
    assert_eq!(c.err(send(2, B)), ErrorCode::OtherAccount);
    let out = c.call_as(1, send(2, A));
    assert_eq!(
        commands(&out),
        [&Control::Message {
            request: req(2),
            history: None,
            prompt: "m2".into()
        }]
    );
    assert!(launches(&out).is_empty());
    assert_eq!(reply(out, 1), Ok(Reply::Done));
    assert_eq!(c.row().returned, c.now);
    c.ok(Call::Open { thread: T });
    assert_eq!(c.call_as(1, send(2, B)).len(), 1);
    assert_eq!(c.current().live.pending.len(), 2);
    c.ev(Event::Working);
    assert_eq!(c.current().live.activity, Activity::Working);
    c.ev(begin());
    let out = c.ev(Event::Read(req(1)));
    let delta = change(&out);
    assert!(matches!(delta.items[0].content, Content::User(_)));
    assert_eq!(delta.live.as_ref().unwrap().pending.len(), 1);
    assert_eq!(c.ok(start()), Reply::Thread(T));
    c.ev(Event::Read(req(2)));
    assert_eq!(c.ok(send(2, B)), Reply::Done);
    assert_eq!(c.current().page.items.len(), 2);
    assert_eq!(c.current().page.turns.len(), 1);
    assert_eq!(c.err(Call::RemoveProject { project: P }), ErrorCode::Busy);
}

#[test]
fn title_cuts_at_words_and_at_unicode_boundaries() {
    for (text, title) in [
        (
            format!("{} abcde", "x".repeat(76)),
            format!("{}…", "x".repeat(76)),
        ),
        ("界".repeat(81), format!("{}…", "界".repeat(79))),
        ("ù".repeat(80), "ù".repeat(80)),
    ] {
        let mut c = empty();
        c.ok(Call::Start {
            request: req(9),
            project: P,
            config: config(A),
            was: Prompt::default(),
            prompt: text.into(),
            worktree: false,
            approach: None,
        });
        assert_eq!(c.row().title, title);
    }
}

#[test]
fn spontaneous_turn_while_waiting_and_messages_folded_in() {
    let mut c = started();
    c.ev(Event::TurnStarted { by_agent: true });
    assert!(c.current().page.turns[0].by_agent);
    let out = c.ev(end());
    assert_eq!(change(&out).turns.len(), 2);
    assert!(commands(&out).is_empty());
    assert_eq!(c.current().live.activity, Activity::Starting);
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::TurnStarted { by_agent: true });
    assert!(!c.current().page.turns[1].by_agent);
    c.ev(end());
    assert!(c.ev(end()).is_empty());
    c.ev(Event::TurnStarted { by_agent: true });
    let t = c.current();
    assert_eq!(t.page.turns.len(), 3);
    assert!(t.page.turns[2].by_agent);
    assert_eq!(t.live.activity, Activity::Working);
}

#[test]
fn a_running_text_keeps_the_turn_from_becoming_by_agent() {
    let mut c = started();
    c.ev(begin());
    c.ev(text(1, "partial", Status::Running));
    c.ev(Event::TurnStarted { by_agent: true });
    assert!(!c.current().page.turns[0].by_agent);
}

#[test]
fn take_back_is_resolved_by_read_unread_or_exit() {
    for event in [Some(Event::Read(req(1))), Some(Event::Unread(req(1))), None] {
        let mut c = started();
        let read = matches!(event, Some(Event::Read(_)));
        if read {
            c.ev(begin());
        }
        let out = c.call_as(11, take(1));
        assert_eq!(
            commands(&out),
            [&Control::Command(Command::TakeBack(req(1)))]
        );
        assert_eq!(out.len(), 1);
        let out = match event {
            Some(e) => c.ev(e),
            None => c.exit(),
        };
        assert_eq!(
            reply(out, 11),
            if read {
                Err(error(ErrorCode::Gone))
            } else {
                Ok(Reply::Done)
            }
        );
        assert!(c.current().live.pending.is_empty());
        assert_eq!(c.err(take(1)), ErrorCode::Gone);
        assert_eq!(c.current().page.items.len(), usize::from(read));
        assert_eq!(c.current().page.turns[0].end.is_none(), read);
    }
}

#[test]
fn a_message_that_was_taken_back_does_not_go_out_again() {
    let mut c = done();
    c.ok(send(2, A));
    c.ok(send(3, A));
    c.call_as(11, take(2));
    c.ev(Event::Unread(req(2)));
    // This one is taken back without an agent to ask.
    c.ev(Event::Unread(req(3)));
    c.ok(take(3));
    for restarted in [false, true] {
        let (turns, items) = (c.current().page.turns, c.current().page.items);
        for call in [send(2, A), send(3, A)] {
            let out = c.call_as(9, call);
            assert!(commands(&out).is_empty() && launches(&out).is_empty());
            let gone = reply(out, 9).unwrap_err();
            assert_eq!(gone.code, ErrorCode::Gone, "{restarted}");
            assert_eq!(gone.message, "This message was taken back.");
        }
        let mut again = start();
        if let Call::Start { request, .. } = &mut again {
            *request = req(2);
        }
        assert_eq!(c.err(again), ErrorCode::Gone);
        assert_eq!(c.ok(send(1, A)), Reply::Done, "this one was read");
        assert!(c.current().live.pending.is_empty());
        assert_eq!(c.current().page.turns, turns);
        assert_eq!(c.current().page.items, items);
        if !restarted {
            let Core { db, now, .. } = c;
            c = Core::new(db, "test".into(), now).unwrap();
            let hello = vec![Input::Hello(1, PROTO)];
            c.batch(now, hello).unwrap();
        }
    }
    assert_eq!(c.ok(send(4, A)), Reply::Done);
    assert_eq!(c.current().live.pending.len(), 1);
}

#[test]
fn unread_ends_only_an_unbegun_turn_and_does_not_resend() {
    let mut c = started();
    c.ok(send(2, A));
    c.ev(Event::Unread(req(1)));
    assert!(c.current().page.turns[0].end.is_none());
    c.ev(Event::Unread(req(2)));
    assert_eq!(c.outcome(), Outcome::Stopped);
    assert!(!c.row().unseen);
    assert_eq!(c.ok(take(1)), Reply::Done);
    assert_eq!(c.current().live.pending[0].state, PendingState::NotSent);
    assert_eq!(commands(&c.call_as(1, send(3, A))).len(), 1);
    c.ev(begin());
    c.ev(Event::Unread(req(3)));
    c.ok(take(3));
    assert!(c.current().page.turns[1].end.is_none());
}

#[test]
fn stop_and_force_do_not_override_the_engine_result_or_restart_messages() {
    let mut c = started();
    c.ev(begin());
    c.ev(asked("question"));
    let out = c.call_as(5, stop(false));
    assert_eq!(commands(&out), [&Control::Command(Command::Interrupt)]);
    assert!(c.current().live.asks.is_empty());
    assert_eq!(
        c.current().live.activity,
        Activity::Stopping { since: c.now }
    );
    c.ev(Event::AskWithdrawn("question".into()));
    c.ev(asked("late"));
    assert!(c.current().live.asks.is_empty());
    c.ev(Event::Working);
    c.ev(Event::Unread(req(1)));
    c.ev(end());
    assert_eq!(c.outcome(), Outcome::Completed);
    assert!(commands(&c.call_as(5, stop(false))).is_empty());
    c.ev(Event::Background(vec!["task".into()]));
    assert_eq!(commands(&c.call_as(5, stop(true))), [&Control::Force]);
    assert!(c.current().live.background.is_empty());
    for n in [2, 3] {
        let out = c.call_as(1, send(n, A));
        assert!(commands(&out).is_empty() && launches(&out).is_empty());
        if n == 2 {
            c.ok(stop(false));
        } else {
            c.ok(take(n));
        }
        assert_eq!(c.outcome(), Outcome::Stopped);
    }
    assert!(launches(&c.exit()).is_empty());
    assert!(
        c.current()
            .live
            .pending
            .iter()
            .all(|p| p.state == PendingState::NotSent)
    );
    let out = c.call_as(1, send(4, A));
    assert_eq!(commands(&out).len(), 1);
    c.ok(stop(true));
    assert_eq!(c.outcome(), Outcome::Stopped);
    assert!(launches(&c.exit()).is_empty());
}

#[test]
fn a_stop_does_not_reach_the_message_that_was_sent_after_it() {
    let mut c = started();
    c.ok(stop(false));
    c.ok(send(2, A));
    c.ev(Event::Unread(req(1)));
    c.ev(Event::Read(req(2)));
    c.ev(begin());
    c.ev(asked("question"));
    let live = c.current().live;
    assert_eq!((live.activity, live.asks.len()), (Activity::Working, 1));
}

#[test]
fn exit_stops_everything_and_records_why() {
    for stop_requested in [false, true] {
        let mut c = started();
        c.ev(begin());
        c.ev(text(1, "hello", Status::Running));
        c.ev(asked("question"));
        c.ev(Event::Background(vec!["task".into()]));
        if stop_requested {
            c.ok(stop(false));
        }
        c.exit();
        let t = c.current();
        assert_eq!(t.page.items[0].status, Status::Stopped);
        assert_eq!(t.page.items[0].content, Content::Text("hello".into()));
        assert!(t.live.asks.is_empty() && t.live.background.is_empty());
        assert_eq!(t.live.pending[0].state, PendingState::NotSent);
        assert_eq!(
            c.outcome(),
            if stop_requested {
                Outcome::Stopped
            } else {
                Outcome::Failed(crashed())
            }
        );
        assert_eq!(c.row().unseen, !stop_requested);
    }
}

#[test]
fn an_answer_must_match_the_open_ask() {
    let mut c = started();
    let question = Question {
        header: "Choice".into(),
        text: "Which?".into(),
        multi: false,
        choices_only: false,
        choices: vec![],
    };
    for valid in [Answer::Choices(vec![vec![], vec![]]), Answer::Deny] {
        c.ev(Event::Asked {
            ask: "questions".into(),
            what: Ask::Questions(vec![question.clone(); 2]),
        });
        let asks = c.current().live.asks;
        let answer = |answer| Call::Answer {
            thread: T,
            ask: asks[0].id,
            answer,
        };
        for invalid in [
            Answer::Allow,
            Answer::Choices(vec![vec![]]),
            Answer::Choices(vec![vec![]; 3]),
        ] {
            let out = c.call_as(1, answer(invalid));
            assert!(commands(&out).is_empty());
            assert_eq!(reply(out, 1), Err(error(ErrorCode::Internal)));
            assert_eq!(c.current().live.asks, asks);
        }
        assert_eq!(c.ok(answer(valid)), Reply::Done);
        assert!(c.current().live.asks.is_empty());
    }
    c.ev(asked("approval"));
    let ask = c.current().live.asks[0].id;
    let answer = |answer| Call::Answer {
        thread: T,
        ask,
        answer,
    };
    assert_eq!(c.err(answer(Answer::Choices(vec![]))), ErrorCode::Internal);
    assert_eq!(c.ok(answer(Answer::Deny)), Reply::Done);
}

#[test]
fn ask_precedence_answers_seen_and_idle_timeout() {
    let mut c = started();
    c.ok(Call::Watch);
    c.apply(Input::Call(Token(2, 1), Call::Open { thread: T }));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Background(vec!["test".into()]));
    assert_eq!(c.row().state, State::Working);
    c.ev(asked("question"));
    assert_eq!(c.row().state, State::Question);
    let returned = c.now;
    c.ev(asked("approval"));
    assert_eq!(c.row().state, State::Approval);
    assert_eq!(c.row().returned, returned);
    let ask = c.current().live.asks[1].id;
    let answer = Call::Answer {
        thread: T,
        ask,
        answer: Answer::Allow,
    };
    let out = c.call_as(2, answer.clone());
    assert!(out.iter().any(|o|matches!(o,Out::Send(clients,msg) if clients.len()==2 && matches!(**msg,ServerMsg::Change(_)))));
    assert_eq!(
        commands(&out),
        [&Control::Command(Command::Answer {
            ask: "approval".into(),
            answer: Answer::Allow
        })]
    );
    assert_eq!(c.err(answer), ErrorCode::Gone);
    assert_eq!(c.row().state, State::Question);
    c.ev(end());
    assert!(c.row().unseen);
    assert_eq!(c.row().returned, c.now);
    c.now += 610_000;
    assert!(commands(&c.apply(Input::Tick)).is_empty());
    c.ev(Event::AskWithdrawn("question".into()));
    assert_eq!(c.row().state, State::Background);
    assert!(
        matches!(&c.apply(Input::Stop(Some(3),true))[0],Out::Send(_,m) if matches!(**m,ServerMsg::Refused{running:1,..}))
    );
    c.ev(Event::Background(vec![]));
    assert_eq!(c.row().state, State::Idle);
    c.ok(Call::Seen {
        thread: T,
        turn: TurnId(99),
    });
    assert!(c.row().unseen);
    c.ok(Call::Seen {
        thread: T,
        turn: TurnId(2),
    });
    assert!(!c.row().unseen);
    c.ev(begin());
    c.ev(Event::Background(vec!["build".into()]));
    c.ev(Event::TurnEnded(Outcome::Failed(Failure::Agent {
        message: "busy".into(),
    })));
    assert_eq!(c.row().state, State::Failed);
    c.now += 610_000;
    c.ev(Event::Background(vec![]));
    let last = c.now;
    assert!(commands(&c.batch(last + 599_999, vec![Input::Tick]).unwrap()).is_empty());
    assert_eq!(
        commands(&c.apply(Input::Tick)),
        [&Control::Retire { interrupt: false }]
    );
}

#[test]
fn activity_and_limits() {
    let mut c = started();
    c.ev(Event::Compacting);
    assert_eq!(c.current().live.activity, Activity::Compacting);
    c.ev(Event::Retrying {
        attempt: 2,
        of: 4,
        after: Duration::from_millis(200),
        why: "busy".into(),
    });
    assert_eq!(
        c.current().live.activity,
        Activity::Retrying {
            attempt: 2,
            of: 4,
            at: c.now + 200,
            why: "busy".into()
        }
    );
    c.ev(Event::Working);
    assert_eq!(c.current().live.activity, Activity::Working);
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::TurnEnded(Outcome::Failed(Failure::Limit {
        name: "limit".into(),
        until: Some(45),
    })));
    assert_eq!(c.row().state, State::Limited { until: Some(45) });
    assert_eq!(db::accounts(&c.db).unwrap()[0].limited_until, Some(45));
    c.ev(Event::TurnStarted { by_agent: true });
    c.ev(end());
    assert_eq!(db::accounts(&c.db).unwrap()[0].limited_until, None);
}

#[test]
fn a_new_build_comes_by_itself_only_when_no_window_is_open_and_nothing_runs() {
    let newer = || Input::Newer("/next".into());
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let out = c.ev(end());
    assert!(out.iter().any(|o| matches!(o, Out::CheckBuild)));
    for window in [1, 2] {
        c.apply(newer());
        assert!(!c.stopping);
        c.apply(Input::Gone(window));
    }
    c.apply(Input::Hello(3, PROTO));
    c.apply(Input::Call(Token(3, 1), send(2, A)));
    c.apply(Input::Gone(3));
    c.apply(newer());
    assert!(!c.stopping);
    c.ev(Event::Unread(req(2)));
    let out = c.apply(newer());
    assert!(out.iter().any(|o| matches!(o, Out::HandingOver)));
    // The agent at rest goes along.
    assert_eq!(commands(&out), [&Control::Leave]);
    c.apply(left());
    let (program, kept) = c.kept().unwrap();
    assert_eq!(program, PathBuf::from("/next"));
    assert_eq!(kept.agents().count(), 1);

    // Whoever wants an end comes first.
    let mut c = done();
    c.apply(Input::Stop(Some(3), false));
    c.batch(c.now, vec![Input::Gone(1), Input::Gone(2), newer()])
        .unwrap();
    c.exit();
    assert!(c.finished() && c.kept().is_none());
}

#[test]
fn preparation_failure_holds_all_messages() {
    for why in [
        Failure::NoFolder { path: "/p".into() },
        Failure::NoProgram {
            path: "/missing".into(),
        },
        Failure::Exited {
            code: None,
            signal: None,
            error: "spawn".into(),
        },
    ] {
        let mut c = started();
        c.ok(send(2, A));
        let out = c.apply(Input::Exit(T, why.clone()));
        assert!(launches(&out).is_empty());
        assert_eq!(c.outcome(), Outcome::Failed(why));
        assert!(
            c.current()
                .live
                .pending
                .iter()
                .all(|p| p.state == PendingState::NotSent)
        );
        assert_eq!(commands(&c.call_as(4, send(3, A))).len(), 1);
    }
}

#[test]
fn queued_messages_all_go_once_after_exit() {
    let mut c = done();
    c.ok(configure(B));
    for n in 2..5 {
        let out = c.call_as(2, send(n, B));
        assert!(launches(&out).is_empty() && commands(&out).is_empty());
    }
    c.ok(take(3));
    let out = c.exit();
    assert_eq!(launches(&out).len(), 1);
    assert_eq!(
        commands(&out),
        [
            &Control::Message {
                request: req(2),
                history: Some(DEFAULT_AGENT_HINT.into()),
                prompt: "m2".into()
            },
            &Control::Message {
                request: req(4),
                history: None,
                prompt: "m4".into()
            }
        ]
    );
}

#[test]
fn subscriptions_begin_at_the_snapshot_and_end_at_close() {
    let mut c = started();
    let out = c
        .batch(
            5,
            vec![
                Input::Agent(T, begin()),
                Input::Agent(T, text(1, "α", Status::Running)),
                Input::Call(Token(2, 1), Call::Open { thread: T }),
                Input::Agent(
                    T,
                    Event::Append {
                        key: Key(1),
                        text: "β".into(),
                    },
                ),
                Input::Call(Token(2, 2), Call::Close { thread: T }),
                Input::Agent(
                    T,
                    Event::Append {
                        key: Key(1),
                        text: "γ".into(),
                    },
                ),
            ],
        )
        .unwrap();
    let received = out
        .into_iter()
        .filter_map(|o| {
            if let Out::Send(clients, m) = o
                && clients.contains(&2)
            {
                Some(*m)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(received.len(), 3);
    let ServerMsg::Reply {
        result: Ok(Reply::Opened(t)),
        ..
    } = &received[0]
    else {
        panic!()
    };
    assert_eq!(t.page.items[0].content, Content::Text("α".into()));
    assert!(matches!(&received[1],ServerMsg::Append(a) if a.at==2 && a.text=="β"));
    assert!(matches!(
        received[2],
        ServerMsg::Reply {
            result: Ok(Reply::Done),
            ..
        }
    ));
}

#[test]
fn both_subscribers_get_the_change_before_the_callers_reply() {
    fn check(out: Vec<Out>, call: u64) {
        let mut messages = out.iter().filter_map(|o| match o {
            Out::Send(clients, msg) => Some((clients, msg.as_ref())),
            _ => None,
        });
        let (clients, push) = messages.next().unwrap();
        assert!(matches!(push, ServerMsg::Change(_)), "{push:?}");
        assert!(clients.contains(&1) && clients.contains(&2));
        let (clients, reply) = messages.next().unwrap();
        assert_eq!(clients, &[1]);
        assert_eq!(
            reply,
            &ServerMsg::Reply {
                id: call,
                result: Ok(Reply::Done)
            }
        );
    }
    let mut c = started();
    c.apply(Input::Call(Token(2, 1), Call::Open { thread: T }));
    check(c.call_as(2, send(2, A)), 2);
    assert_eq!(commands(&c.call_as(3, take(2))).len(), 1);
    check(c.ev(Event::Unread(req(2))), 3);
}

#[test]
fn a_draft_is_replaced_only_by_a_window_that_knew_it() {
    let mut c = started();
    for client in [1, 2] {
        c.apply(Input::Call(Token(client, 1), Call::Watch));
    }
    for (place, n) in [(Place::Thread(T), 10), (Place::NewIn(P), 20)] {
        let save = |was: &str, text: &str| Call::SaveDraft {
            place,
            was: was.into(),
            prompt: text.into(),
        };
        let message = |n: u128, was: &str| {
            let (request, was, prompt) = (req(n), was.into(), "m".into());
            match place {
                Place::Thread(thread) => Call::Send {
                    by: None,
                    request,
                    thread,
                    account: A,
                    was,
                    prompt,
                },
                Place::NewIn(project) => Call::Start {
                    request,
                    project,
                    config: config(A),
                    was,
                    prompt,
                    worktree: false,
                    approach: None,
                },
            }
        };
        // The call, the draft after it, and what the other window hears.
        for (call, draft, heard) in [
            (save("", "a"), "a", Some("a")),
            (save("", "b"), "a", None),
            (message(n, ""), "a", None),
            (save("a", "a"), "a", None),
            (save("a", "b"), "b", Some("b")),
            (message(n + 1, "b"), "", Some("")),
            // Its window did not hear the answer, kept the message as a draft and sends it again.
            (save("", "m"), "m", Some("m")),
            (message(n + 1, "m"), "", Some("")),
        ] {
            let saved = match &call {
                Call::SaveDraft { prompt, .. } if prompt.prompt.text == draft => Some(Reply::Done),
                Call::SaveDraft { .. } => Some(Reply::Draft(draft.into())),
                _ => None,
            };
            let out = c.call_as(2, call);
            let told = out.iter().find_map(|o| match o {
                Out::Send(to, m) if matches!(**m, ServerMsg::Draft { .. }) => Some((&**to, &**m)),
                _ => None,
            });
            let prompt = heard.unwrap_or_default().into();
            let news = ServerMsg::Draft { place, prompt };
            assert_eq!(told, heard.map(|_| (&[2][..], &news)));
            if let Some(saved) = saved {
                assert_eq!(reply(out, 2), Ok(saved));
            }
            assert_eq!(c.ok(Call::Draft { place }), Reply::Draft(draft.into()));
        }
    }
}

#[test]
fn a_text_goes_back_to_one_window_that_is_still_open() {
    let mut c = started();
    c.apply(Input::Call(Token(2, 7), take(1)));
    c.call_as(8, take(1));
    c.call_as(9, take(1));
    c.apply(Input::Gone(2));
    let out = c.ev(Event::Unread(req(1)));
    let replies: Vec<_> = out
        .iter()
        .filter_map(|o| match o {
            Out::Send(_, m) => Some(m.as_ref()),
            _ => None,
        })
        .filter_map(|m| match m {
            ServerMsg::Reply { id, result } => Some((*id, result.is_ok())),
            _ => None,
        })
        .collect();
    assert_eq!(replies, [(8, true), (9, false)]);

    let mut c = started();
    c.apply(Input::Call(Token(2, 7), take(1)));
    c.apply(Input::Gone(2));
    c.ev(Event::Unread(req(1)));
    assert_eq!(c.current().live.pending[0].state, PendingState::NotSent);
}

#[test]
fn a_limit_shows_until_a_later_turn_or_another_account() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Background(vec!["server".into()]));
    let limited = |c: &Core| db::account(&c.db, A).unwrap().unwrap().limited_until;
    let other = Call::Start {
        request: req(9),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: "other".into(),
        worktree: false,
        approach: None,
    };
    let limit = |until| {
        let name = "limit".into();
        Event::TurnEnded(Outcome::Failed(Failure::Limit { name, until }))
    };
    // All in one millisecond.
    let start = vec![
        Input::Call(Token(1, 6), other),
        Input::Agent(T, limit(Some(45))),
    ];
    let Ok(Reply::Thread(other)) = reply(c.batch(100, start).unwrap(), 6) else {
        panic!()
    };
    assert_eq!(c.row().state, State::Limited { until: Some(45) });
    let mut events = |events: Vec<Event>| {
        let inputs = events.into_iter().map(|e| Input::Agent(other, e));
        c.batch(100, inputs.collect()).unwrap();
        limited(&c)
    };
    let first = events(vec![begin(), Event::Read(req(9)), end()]);
    assert_eq!(first, Some(45));
    let unknown = events(vec![Event::TurnStarted { by_agent: true }, limit(None)]);
    assert_eq!(unknown, Some(45));
    let later = events(vec![Event::TurnStarted { by_agent: true }, end()]);
    assert_eq!(later, None);
    c.ok(configure(B));
    assert_eq!(c.row().state, State::Idle);
}

#[test]
fn pictures_supply_a_title_only_when_text_does_not() {
    for (text, count, title) in [
        ("", 1, "Picture"),
        (" \n", 3, "3 pictures"),
        ("\n  Compare these  \nplease", 3, "Compare these"),
        ("[Image #1]", 1, "Picture"),
        (
            "[Image #2] [Image #1]\nis [Image #2] right?",
            2,
            "is right?",
        ),
        ("[Image #2] is missing", 1, "[Image #2] is missing"),
    ] {
        let mut c = empty();
        let prompt = Prompt {
            text: text.into(),
            pictures: (1..=count).rev().map(picture).collect(),
        };
        c.ok(Call::Start {
            request: req(1),
            project: P,
            config: config(A),
            was: Prompt::default(),
            prompt: prompt.clone(),
            worktree: false,
            approach: None,
        });
        assert_eq!(c.row().title, title);
        assert_eq!(c.current().live.pending[0].prompt, prompt);
        c.ev(begin());
        c.ev(Event::Read(req(1)));
        assert_eq!(c.current().page.items[0].content, Content::User(prompt));
    }
}

#[test]
fn invalid_messages_do_not_start_a_turn_or_clear_the_draft() {
    let mut c = empty();
    let draft = Prompt::from("saved");
    let place = Place::NewIn(P);
    c.ok(Call::SaveDraft {
        place,
        was: Prompt::default(),
        prompt: draft.clone().into(),
    });
    let start = |prompt| Call::Start {
        project: P,
        config: config(A),
        request: req(1),
        was: draft.clone(),
        prompt,
        worktree: false,
        approach: None,
    };
    assert_eq!(c.err(start(" \n".into())), ErrorCode::Internal);
    let mut limit = (0..MAX_PICTURES)
        .map(|i| picture(i as u8))
        .collect::<Vec<_>>();
    let mut too_many = limit.clone();
    too_many.push(picture(99));
    for p in &mut limit {
        p.bytes = MAX_PICTURES_BYTES / MAX_PICTURES as u64;
    }
    let mut too_big = limit.clone();
    too_big[0].bytes += 1;
    let duplicate = Picture {
        width: 1,
        ..picture(7)
    };
    for pictures in [too_many, too_big, vec![picture(7), duplicate]] {
        assert_eq!(
            c.err(start(Prompt {
                text: "test".into(),
                pictures
            })),
            ErrorCode::NotAPicture
        );
    }
    assert_eq!(
        c.ok(Call::Draft { place }),
        Reply::Draft(draft.clone().into())
    );
    assert_eq!(
        c.ok(start(Prompt {
            text: String::new(),
            pictures: limit
        })),
        Reply::Thread(T)
    );
    let before = c.current();
    let mut call = send(2, A);
    if let Call::Send { prompt, .. } = &mut call {
        prompt.pictures = vec![
            picture(1),
            Picture {
                bytes: u64::MAX,
                ..picture(2)
            },
        ];
    }
    assert_eq!(c.err(call), ErrorCode::NotAPicture);
    assert_eq!(c.current(), before);
}
