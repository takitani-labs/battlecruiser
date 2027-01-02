use super::subagents::agent;
use super::*;
use crate::core::phones::{AtDoor, Paired, hash, hash_code};
use crate::core::push::Delivery;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::net::IpAddr;

const MINUTE: Millis = 60_000;
const PHONE_1: Client = 100;
const PHONE_2: Client = 101;
const WINDOW_1: Client = 1;
const WINDOW_2: Client = 2;

fn url() -> Access {
    Access::On {
        url: "https://desk.tail1234.ts.net:7447".into(),
    }
}

fn valid_address(n: u8) -> Address {
    let mut pub_key = [n; 65];
    pub_key[0] = 4;
    Address {
        endpoint: format!("https://push.example/send/{n}"),
        p256dh: URL_SAFE_NO_PAD.encode(pub_key),
        auth: URL_SAFE_NO_PAD.encode([n; 16]),
    }
}

fn pushes(out: Vec<Out>) -> Vec<Delivery> {
    out.into_iter()
        .filter_map(|o| match o {
            Out::Push(delivery) => Some(delivery),
            _ => None,
        })
        .collect()
}

fn pair_and_connect(c: &mut Core, client: Client) -> PhoneId {
    let out = c.call_as(
        1,
        Call::Phone {
            call: PhoneCall::Pair,
        },
    );
    let Ok(Reply::PairingCode(code)) = reply(out, 1) else {
        panic!()
    };
    let (answer, _) = oneshot::channel();
    let pair = AtDoor::Pair {
        code: hash_code(&code.code),
        name: "Android",
        from: IpAddr::from([100, 64, 0, (client % 250) as u8]),
        answer,
    };
    let out = c.apply(Input::Phone(pair));
    let token = out
        .into_iter()
        .find_map(|o| match o {
            Out::Paired(_, Paired::In { token, .. }) => Some(token),
            _ => None,
        })
        .unwrap();
    let (answer, _) = oneshot::channel();
    let out = c.apply(Input::Phone(AtDoor::Who(hash(&token), answer)));
    let phone = out
        .into_iter()
        .find_map(|o| match o {
            Out::Known(_, Some(known)) => Some(known.phone),
            _ => None,
        })
        .unwrap();
    let out = c.apply(Input::Phone(AtDoor::Hello(client, phone)));
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Drop(id) if *id == client))
    );
    phone
}

fn set_push(
    c: &mut Core,
    client: Client,
    wants: Wants,
    to: Option<Address>,
) -> (Result<Reply, CallError>, Vec<Delivery>) {
    let out = c.apply(Input::Call(
        Token(client, 7),
        Call::Push {
            call: PushCall::Set { wants, to },
        },
    ));
    let mut res = None;
    let mut sent = vec![];
    for o in out {
        match o {
            Out::Send(_, msg) => {
                if let ServerMsg::Reply { id: 7, result } = *msg {
                    res = Some(result);
                }
            }
            Out::Push(d) => sent.push(d),
            _ => {}
        }
    }
    (res.unwrap(), sent)
}

fn enable_push(c: &mut Core, client: Client, wants: Wants, to: Address) {
    let (res, _) = set_push(c, client, wants, Some(to));
    assert_eq!(res, Ok(Reply::Done));
}

fn read_push(c: &mut Core, client: Client) -> Push {
    let out = c.apply(Input::Call(
        Token(client, 8),
        Call::Push {
            call: PushCall::Read,
        },
    ));
    let Ok(Reply::Push(push)) = reply(out, 8) else {
        panic!()
    };
    push
}

fn away(c: &mut Core, client: Client, since: Option<Millis>) -> Vec<Delivery> {
    pushes(c.apply(Input::Call(Token(client, 9), Call::Away { since })))
}

fn setup_on() -> Core {
    let mut c = done();
    c.call_as(
        1,
        Call::Phone {
            call: PhoneCall::Allow { on: true },
        },
    );
    c.apply(Input::Phone(AtDoor::Access(url())));
    c
}

fn begin_turn(c: &mut Core, thread: ThreadId, n: u128) {
    c.apply(Input::Agent(thread, begin()));
    c.apply(Input::Agent(thread, Event::Read(req(n))));
}

fn start_thread(c: &mut Core, n: u128, prompt: &str) -> ThreadId {
    let call = Call::Start {
        request: req(n),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: prompt.into(),
        worktree: false,
        approach: None,
    };
    let Ok(Reply::Thread(id)) = reply(c.call_as(1, call), 1) else {
        panic!()
    };
    id
}

fn question_ask(text: &str) -> Ask {
    Ask::Questions(vec![Question {
        header: "Header".into(),
        text: text.into(),
        multi: false,
        choices_only: false,
        choices: vec![],
    }])
}

#[test]
fn nobody_here_sends_immediately_by_phone_preferences() {
    let mut c = setup_on();
    let p1 = pair_and_connect(&mut c, PHONE_1);
    let p2 = pair_and_connect(&mut c, PHONE_2);
    read_push(&mut c, PHONE_1);
    let (res, welcome1) = set_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: false,
        },
        Some(valid_address(1)),
    );
    assert_eq!(res, Ok(Reply::Done));
    assert_eq!(welcome1.len(), 1);
    assert_eq!(welcome1[0].thread, None);
    assert_eq!(welcome1[0].title, "Battlecruiser");

    let (res, welcome2) = set_push(
        &mut c,
        PHONE_2,
        Wants {
            asks: false,
            ends: true,
        },
        Some(valid_address(2)),
    );
    assert_eq!(res, Ok(Reply::Done));
    assert_eq!(welcome2.len(), 1);

    // Question -> only p1 (wants asks).
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    let sent = pushes(c.ev(Event::Asked {
        ask: "q1".into(),
        what: question_ask("Which DB?"),
    }));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].phone, sent[0].thread, sent[0].text.as_str()),
        (p1, Some(T), "Question: Which DB?")
    );
    c.ev(Event::AskWithdrawn("q1".into()));

    // Approval -> only p1.
    let sent = pushes(c.ev(Event::Asked {
        ask: "a1".into(),
        what: Ask::Approval {
            title: "Run a command".into(),
            subject: "cargo test".into(),
            reason: "check".into(),
        },
    }));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].phone, sent[0].text.as_str()),
        (p1, "Approval: Run a command: cargo test")
    );
    c.ev(Event::AskWithdrawn("a1".into()));

    // Done turn -> only p2 (wants ends).
    c.ev(text(1, "All tests passed.", Status::Done));
    let sent = pushes(c.ev(end()));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].phone, sent[0].text.as_str()),
        (p2, "Done: All tests passed.")
    );

    // Failed turn -> only p2.
    c.ok(send(3, A));
    begin_turn(&mut c, T, 3);
    let sent = pushes(c.ev(Event::TurnEnded(Outcome::Failed(Failure::Agent {
        message: "Boom".into(),
    }))));
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].phone, sent[0].text.as_str()), (p2, "Failed: Boom"));

    // Limited turn -> only p2.
    c.ok(send(4, A));
    begin_turn(&mut c, T, 4);
    let sent = pushes(c.ev(Event::TurnEnded(Outcome::Failed(Failure::Limit {
        name: "5-hour limit".into(),
        until: None,
    }))));
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].phone, sent[0].text.as_str()),
        (p2, "Limit: 5-hour limit")
    );

    // Stopped turn -> nobody.
    c.ok(send(5, A));
    begin_turn(&mut c, T, 5);
    let sent = pushes(c.apply(Input::Call(Token(1, 1), stop(false))));
    assert!(sent.is_empty());
    let sent = pushes(c.ev(Event::TurnEnded(Outcome::Stopped)));
    assert!(sent.is_empty());

    // Turn ending when another message is already waiting (next turn opens immediately) -> nobody.
    c.ok(send(6, A));
    begin_turn(&mut c, T, 6);
    c.ok(send(7, A));
    let sent = pushes(c.ev(end()));
    assert!(sent.is_empty(), "a new turn opened right away");
}

#[test]
fn somebody_here_defers_and_flushes_relevant_alerts_once_when_leaving() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    // Window 1 says somebody is here.
    assert!(away(&mut c, WINDOW_1, None).is_empty());

    // Thread 1: old question still open (10 minutes before leaving) -> sent.
    let t1 = start_thread(&mut c, 10, "Old question");
    begin_turn(&mut c, t1, 10);
    assert!(
        pushes(c.apply(Input::Agent(
            t1,
            Event::Asked {
                ask: "q".into(),
                what: question_ask("Still there?")
            }
        )))
        .is_empty()
    );

    // Thread 2: question that was answered before leaving -> not sent.
    let t2 = start_thread(&mut c, 11, "Answered question");
    begin_turn(&mut c, t2, 11);
    assert!(
        pushes(c.apply(Input::Agent(
            t2,
            Event::Asked {
                ask: "q".into(),
                what: question_ask("Answered?")
            }
        )))
        .is_empty()
    );
    let ask_id = c.active[&t2].live.asks[0].id;
    c.ok(Call::Answer {
        thread: t2,
        ask: ask_id,
        answer: Answer::Deny,
    });

    // Thread 3: ended 6 minutes before `since`, unseen -> not sent.
    let t3 = start_thread(&mut c, 12, "Too old unseen");
    begin_turn(&mut c, t3, 12);
    assert!(pushes(c.apply(Input::Agent(t3, end()))).is_empty());

    // Advance 2 minutes (now 4 minutes before `since`).
    c.batch(c.now + 2 * MINUTE, vec![]).unwrap();

    // Thread 4: ended 4 minutes before `since`, unseen -> sent.
    let t4 = start_thread(&mut c, 13, "Recent unseen");
    begin_turn(&mut c, t4, 13);
    assert!(pushes(c.apply(Input::Agent(t4, end()))).is_empty());

    // Thread 5: ended 4 minutes before `since`, seen by window -> not sent.
    let t5 = start_thread(&mut c, 14, "Recent seen");
    begin_turn(&mut c, t5, 14);
    assert!(pushes(c.apply(Input::Agent(t5, end()))).is_empty());
    let turn5 = c.active[&t5].last.unwrap().0;
    c.ok(Call::Seen {
        thread: t5,
        turn: turn5,
    });

    // Thread 6: ended 4 minutes before `since`, then started working again -> not sent.
    let t6 = start_thread(&mut c, 15, "Works again");
    begin_turn(&mut c, t6, 15);
    assert!(pushes(c.apply(Input::Agent(t6, end()))).is_empty());
    c.ok(Call::Send {
        by: None,
        request: req(16),
        thread: t6,
        account: A,
        was: Prompt::default(),
        prompt: "more".into(),
    });

    // Thread 7: ended 4 minutes before `since`, then closed -> not sent.
    let t7 = start_thread(&mut c, 17, "Closed thread");
    begin_turn(&mut c, t7, 17);
    assert!(pushes(c.apply(Input::Agent(t7, end()))).is_empty());
    c.ok(Call::CloseThread {
        thread: t7,
        stop: false,
    });

    // Advance 4 minutes to `since`, then 1 minute past `since`.
    let since = c.now + 4 * MINUTE;
    c.batch(since + MINUTE, vec![]).unwrap();

    // Thread 8: ended AFTER `since`, and window marked it as seen -> still sent!
    let t8 = start_thread(&mut c, 18, "After since seen");
    begin_turn(&mut c, t8, 18);
    assert!(pushes(c.apply(Input::Agent(t8, end()))).is_empty());
    let turn8 = c.active[&t8].last.unwrap().0;
    c.ok(Call::Seen {
        thread: t8,
        turn: turn8,
    });
    assert!(!c.active[&t8].row.unseen);

    // Now the person is away since `since`.
    let sent = away(&mut c, WINDOW_1, Some(since));
    let threads: Vec<_> = sent.iter().map(|d| d.thread.unwrap()).collect();
    assert_eq!(threads, vec![t1, t4, t8]);

    // Returning and leaving again sends nothing a second time.
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    let now = c.now;
    assert!(away(&mut c, WINDOW_1, Some(now)).is_empty());
}

#[test]
fn snoozed_threads_silence_push_until_a_new_ask_wakes_them() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );
    let since = c.now;
    assert!(away(&mut c, WINDOW_1, Some(since)).is_empty());

    // A turn finishing while snoozed sends no push notification.
    let t1 = start_thread(&mut c, 1, "Snoozed quiet");
    begin_turn(&mut c, t1, 1);
    c.ok(Call::SnoozeThread { thread: t1 });
    assert!(pushes(c.apply(Input::Agent(t1, end()))).is_empty());
    assert!(c.active[&t1].row.snoozed.is_some());

    // A queued alert from before snoozing is dropped when snoozed.
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    let t2 = start_thread(&mut c, 2, "Snoozed after end");
    begin_turn(&mut c, t2, 2);
    assert!(pushes(c.apply(Input::Agent(t2, end()))).is_empty());
    c.ok(Call::SnoozeThread { thread: t2 });
    let later = c.now;
    assert!(away(&mut c, WINDOW_1, Some(later)).is_empty());

    // A new ask while snoozed wakes the thread and delivers the push notification.
    let t3 = start_thread(&mut c, 3, "Snoozed then asks");
    begin_turn(&mut c, t3, 3);
    c.ok(Call::SnoozeThread { thread: t3 });
    let sent = pushes(c.apply(Input::Agent(t3, asked("question"))));
    assert_eq!(c.active[&t3].row.snoozed, None);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].thread, Some(t3));
}

#[test]
fn two_windows_and_disconnect() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    assert!(away(&mut c, WINDOW_1, None).is_empty());
    assert!(away(&mut c, WINDOW_2, None).is_empty());

    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    assert!(pushes(c.ev(end())).is_empty());

    // Window 1 leaves, Window 2 is still here -> nothing sent.
    let since = c.now;
    assert!(away(&mut c, WINDOW_1, Some(since)).is_empty());

    // Window 2 leaves -> now nobody is here -> sent.
    let sent = away(&mut c, WINDOW_2, Some(since));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].thread, Some(T));

    // A window that disconnects sends nothing.
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(3, A));
    begin_turn(&mut c, T, 3);
    assert!(pushes(c.ev(end())).is_empty());
    let sent = pushes(c.apply(Input::Gone(WINDOW_1)));
    assert!(sent.is_empty());
}

#[test]
fn what_the_phone_has_seen_is_not_sent() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    assert!(away(&mut c, WINDOW_1, None).is_empty());
    let since = c.now;
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    assert!(pushes(c.ev(end())).is_empty());
    let turn = c.active[&T].last.unwrap().0;
    // Phone marks it as seen -> removes the alert even though at >= since.
    let out = c.apply(Input::Call(
        Token(PHONE_1, 1),
        Call::Seen { thread: T, turn },
    ));
    assert_eq!(reply(out, 1), Ok(Reply::Done));

    assert!(away(&mut c, WINDOW_1, Some(since)).is_empty());
}

#[test]
fn texts_cover_every_state_cleaning_truncation_subagents_and_streaming() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    // 1,000 char title with control/bidi chars and emoji.
    let long_title = format!("Hi\x07\u{202E}  {}🚀", "a".repeat(1000));
    c.ok(Call::Rename {
        thread: T,
        title: long_title,
    });

    // Question with empty text -> word alone.
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    let sent = pushes(c.ev(Event::Asked {
        ask: "q0".into(),
        what: Ask::Questions(vec![]),
    }));
    assert_eq!(sent[0].text, "Question");
    assert!(sent[0].title.chars().count() <= 100);
    assert!(sent[0].title.ends_with('…'));
    assert!(!sent[0].title.contains('\x07') && !sent[0].title.contains('\u{202E}'));
    c.ev(Event::AskWithdrawn("q0".into()));

    // Approval with title and subject.
    let sent = pushes(c.ev(Event::Asked {
        ask: "a0".into(),
        what: Ask::Approval {
            title: "Run\t\n  a\x07 command".into(),
            subject: "cargo\u{2066} test".into(),
            reason: "why".into(),
        },
    }));
    assert_eq!(sent[0].text, "Approval: Run a command: cargo test");
    c.ev(Event::AskWithdrawn("a0".into()));

    // 10,000 char text with Markdown, emoji, control and bidi chars.
    let markdown_text = format!(
        "### **Summary**\n> `cargo test` 🚀\x07\u{202E}  {}\n",
        "word ".repeat(2000)
    );
    c.ev(text(10, &markdown_text, Status::Done));
    let sent = pushes(c.ev(end()));
    assert!(
        sent[0]
            .text
            .starts_with("Done: Summary cargo test 🚀 word ")
    );
    assert!(sent[0].text.chars().count() <= 300);
    assert!(sent[0].text.ends_with('…'));
    assert!(!sent[0].text.contains("**") && !sent[0].text.contains('`'));
    assert!(!sent[0].text.contains('\x07') && !sent[0].text.contains('\u{202E}'));

    // Turn without text -> word alone.
    c.ok(send(3, A));
    begin_turn(&mut c, T, 3);
    let sent = pushes(c.ev(end()));
    assert_eq!(sent[0].text, "Done");

    // Turn where ONLY a subagent wrote text -> ignored, word alone.
    c.ok(send(4, A));
    begin_turn(&mut c, T, 4);
    c.ev(agent(20, None, "sub"));
    c.ev(Event::Item {
        key: Key(21),
        parent: Some(Key(20)),
        status: Status::Done,
        content: Content::Text("Subagent only".into()),
        parts: None,
    });
    let sent = pushes(c.ev(end()));
    assert_eq!(sent[0].text, "Done");

    // Text that is still streaming when the turn ends -> included!
    c.ok(send(5, A));
    begin_turn(&mut c, T, 5);
    c.ev(text(30, "Stream", Status::Running));
    c.ev(Event::Append {
        key: Key(30),
        text: "ing **done**".into(),
    });
    let sent = pushes(c.ev(end()));
    assert_eq!(sent[0].text, "Done: Streaming done");

    // Background state.
    c.ok(send(6, A));
    begin_turn(&mut c, T, 6);
    c.ev(Event::Background(vec!["server".into()]));
    c.ev(text(31, "Started server", Status::Done));
    let sent = pushes(c.ev(end()));
    assert_eq!(sent[0].text, "Background: Started server");
    c.ev(Event::Background(vec![]));

    // Every Failure variant.
    let failures = [
        (
            Failure::Agent {
                message: "\n  First line\nSecond line".into(),
            },
            "Failed: First line",
        ),
        (
            Failure::SignedOut {
                command: "login".into(),
            },
            "Failed: It is signed out.",
        ),
        (
            Failure::NoProgram { path: "/no".into() },
            "Failed: Its program is not there.",
        ),
        (
            Failure::NoFolder { path: "/no".into() },
            "Failed: The folder is gone.",
        ),
        (Failure::NoSession, "Failed: Its conversation is gone."),
        (Failure::SessionLost, "Failed: Its conversation is gone."),
        (
            Failure::Exited {
                code: Some(1),
                signal: None,
                error: "err".into(),
            },
            "Failed: It stopped unexpectedly.",
        ),
        (Failure::DaemonStopped, "Failed: The daemon stopped."),
        (
            Failure::Limit {
                name: "Weekly limit".into(),
                until: None,
            },
            "Limit: Weekly limit",
        ),
    ];
    for (i, (failure, expected)) in failures.into_iter().enumerate() {
        if c.active
            .get(&T)
            .is_some_and(|r| r.process == Process::Leaving)
        {
            c.exit();
        }
        c.ok(send(100 + i as u128, A));
        begin_turn(&mut c, T, 100 + i as u128);
        let sent = pushes(c.ev(Event::TurnEnded(Outcome::Failed(failure))));
        assert_eq!(sent.len(), 1, "{expected}");
        assert_eq!(sent[0].text, expected);
    }
}

#[test]
fn quiet_only_when_agent_began_turn_and_background_still_runs() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    // User turn with background running -> NOT quiet.
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    c.ev(Event::Background(vec!["watcher".into()]));
    let sent = pushes(c.ev(end()));
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].quiet);

    // Agent-initiated turn with background running -> quiet!
    c.ev(Event::TurnStarted { by_agent: true });
    c.ev(text(1, "Progress update", Status::Done));
    let sent = pushes(c.ev(end()));
    assert_eq!(sent.len(), 1);
    assert!(sent[0].quiet);
    assert_eq!(sent[0].text, "Background: Progress update");

    // Agent-initiated turn with background running asks a question -> NOT quiet.
    c.ev(Event::TurnStarted { by_agent: true });
    let sent = pushes(c.ev(Event::Asked {
        ask: "q".into(),
        what: question_ask("Proceed?"),
    }));
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].quiet);
    c.ev(Event::AskWithdrawn("q".into()));

    // Agent-initiated turn where background finishes before turn ends -> NOT quiet.
    c.ev(Event::Background(vec![]));
    let sent = pushes(c.ev(end()));
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].quiet);
}

#[test]
fn stop_sends_nothing_and_reload_preserves_alerts_and_handles_old_kept() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    // 10 working threads; stopping the daemon for good sends nothing.
    for i in 0..10 {
        let tid = start_thread(&mut c, 50 + i, &format!("Work {i}"));
        c.apply(Input::Agent(tid, begin()));
    }
    let sent = pushes(c.apply(Input::Stop(None, false)));
    assert!(sent.is_empty());

    // Reload: alerts survive in the database, new daemon sends none on startup, and when returning window says Some(since), they are sent!
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    c.ev(text(1, "Finished before reload", Status::Done));
    assert!(pushes(c.ev(end())).is_empty());
    let alert_at = c.now;

    // Hand over to next program.
    c.apply(Input::HandOver(
        WINDOW_1,
        PathBuf::from("/new/battlecruiserd"),
    ));
    c.apply(left());
    let (_, kept) = c.kept().unwrap();
    let serialized = serde_json::to_string(&kept).unwrap();
    let kept: Kept = serde_json::from_str(&serialized).unwrap();
    let Core { db, now, .. } = c;

    let mut next = Core::take_over(db, "test2".into(), now + 1000, kept).unwrap();
    // Taking over sends no notifications by itself.
    assert!(!next.out.iter().any(|o| matches!(o, Out::Push(_))));
    next.apply(Input::Hello(WINDOW_1, PROTO));
    // First word of the window is `Some(since)` -> sends the handed-over alert!
    let sent = away(&mut next, WINDOW_1, Some(alert_at));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].thread, Some(T));
    assert_eq!(sent[0].text, "Done: Finished before reload");

    // An old `Kept` without the `alerts` field is read without error.
    let old_kept: Kept = serde_json::from_str(r#"{"threads":[],"limited":{}}"#).unwrap();
    let _ = old_kept;
}

#[test]
fn off_sends_and_remembers_nothing_blocked_sends() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );

    // Switch access Off: sends nothing when nobody is here, remembers nothing when somebody is here.
    c.call_as(
        1,
        Call::Phone {
            call: PhoneCall::Allow { on: false },
        },
    );
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    assert!(pushes(c.ev(end())).is_empty());

    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(3, A));
    begin_turn(&mut c, T, 3);
    assert!(pushes(c.ev(end())).is_empty());
    c.call_as(
        1,
        Call::Phone {
            call: PhoneCall::Allow { on: true },
        },
    );
    c.apply(Input::Phone(AtDoor::Access(Access::Blocked {
        why: "Tailscale off".into(),
    })));
    // Nothing was remembered while Off.
    let before_off = c.now - 1000;
    assert!(away(&mut c, WINDOW_1, Some(before_off)).is_empty());

    // While Blocked, notifications still go out.
    c.ok(send(4, A));
    begin_turn(&mut c, T, 4);
    c.ev(text(5, "Sent while blocked", Status::Done));
    let sent = pushes(c.ev(end()));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text, "Done: Sent while blocked");
}

#[test]
fn set_validation_idempotency_deletion_forget_and_dead_address() {
    let mut c = setup_on();
    let phone = pair_and_connect(&mut c, PHONE_1);
    let push = read_push(&mut c, PHONE_1);
    assert_eq!(push.wants, Wants::default());
    assert!(!push.lost);
    assert_eq!(URL_SAFE_NO_PAD.decode(&push.key).unwrap().len(), 65);
    assert_eq!(read_push(&mut c, PHONE_1).key, push.key);

    let wants = Wants {
        asks: true,
        ends: false,
    };
    let good = valid_address(1);
    let mut bad_prefix = [1u8; 65];
    bad_prefix[0] = 2;
    let bad_addresses = vec![
        None,
        Some(Address {
            endpoint: "http://push.example/send".into(),
            ..good.clone()
        }),
        Some(Address {
            endpoint: "https:///send".into(),
            ..good.clone()
        }),
        Some(Address {
            endpoint: "https://user@push.example/send".into(),
            ..good.clone()
        }),
        Some(Address {
            endpoint: format!("https://push.example/{}", "a".repeat(2040)),
            ..good.clone()
        }),
        Some(Address {
            p256dh: "not base64!".into(),
            ..good.clone()
        }),
        Some(Address {
            p256dh: URL_SAFE_NO_PAD.encode([4u8; 64]),
            ..good.clone()
        }),
        Some(Address {
            p256dh: URL_SAFE_NO_PAD.encode(bad_prefix),
            ..good.clone()
        }),
        Some(Address {
            auth: "bad!".into(),
            ..good.clone()
        }),
        Some(Address {
            auth: URL_SAFE_NO_PAD.encode([1u8; 15]),
            ..good.clone()
        }),
    ];
    for bad in bad_addresses {
        let (res, sent) = set_push(&mut c, PHONE_1, wants, bad);
        let err = res.unwrap_err();
        assert_eq!(err.message, "This browser gave no address that works.");
        assert!(sent.is_empty());
    }

    // First valid Set writes once and sends welcome notification once.
    let changes = |c: &Core| -> i64 {
        c.db.query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap()
    };
    let before = changes(&c);
    let (res, sent) = set_push(&mut c, PHONE_1, wants, Some(good.clone()));
    assert_eq!(res, Ok(Reply::Done));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].title, "Battlecruiser");
    assert_eq!(
        sent[0].text,
        "Notifications are on. You hear from your agents here when nobody is at the computer."
    );
    let after_first = changes(&c);
    assert!(after_first > before);

    // Same Set twice writes nothing and sends no welcome notification.
    let (res, sent) = set_push(&mut c, PHONE_1, wants, Some(good.clone()));
    assert_eq!(res, Ok(Reply::Done));
    assert!(sent.is_empty());
    assert_eq!(changes(&c), after_first);

    // Dead address forgotten ONLY if still the same.
    assert!(!read_push(&mut c, PHONE_1).lost);
    let other = valid_address(2);
    c.apply(Input::PushDead(phone, other.clone()));
    let stored: Option<String> =
        c.db.query_row(
            "SELECT address FROM phone_push WHERE phone=?",
            [phone.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(stored.is_some());
    assert!(!read_push(&mut c, PHONE_1).lost);

    c.apply(Input::PushDead(phone, good.clone()));
    let stored: Option<String> =
        c.db.query_row(
            "SELECT address FROM phone_push WHERE phone=?",
            [phone.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(stored.is_none());
    // Wishes stay intact and Read reports the address as lost.
    let after_dead = read_push(&mut c, PHONE_1);
    assert_eq!(after_dead.wants, wants);
    assert!(after_dead.lost);

    // Healing with new address clears lost and does not send welcome again.
    let (res, sent) = set_push(&mut c, PHONE_1, wants, Some(other));
    assert_eq!(res, Ok(Reply::Done));
    assert!(sent.is_empty());
    assert!(!read_push(&mut c, PHONE_1).lost);

    // No wish deletes the row.
    let (res, sent) = set_push(&mut c, PHONE_1, Wants::default(), None);
    assert_eq!(res, Ok(Reply::Done));
    assert!(sent.is_empty());
    let count: i64 =
        c.db.query_row(
            "SELECT count(*) FROM phone_push WHERE phone=?",
            [phone.0],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);

    // Re-enable and forget phone -> row is cascade-deleted.
    enable_push(&mut c, PHONE_1, wants, good);
    c.call_as(
        1,
        Call::Phone {
            call: PhoneCall::Forget { phone },
        },
    );
    let count: i64 =
        c.db.query_row("SELECT count(*) FROM phone_push", [], |r| r.get(0))
            .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn window_cannot_push_and_phone_cannot_away() {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);

    // Window calling Push -> Denied.
    assert_eq!(
        c.err(Call::Push {
            call: PushCall::Read
        }),
        ErrorCode::Denied
    );
    assert_eq!(
        c.err(Call::Push {
            call: PushCall::Set {
                wants: Wants::default(),
                to: None,
            }
        }),
        ErrorCode::Denied
    );

    // Phone calling Away -> Denied.
    let out = c.apply(Input::Call(Token(PHONE_1, 1), Call::Away { since: None }));
    assert_eq!(reply(out, 1).unwrap_err().code, ErrorCode::Denied);
    let out = c.apply(Input::Call(
        Token(PHONE_1, 2),
        Call::Away { since: Some(1) },
    ));
    assert_eq!(reply(out, 2).unwrap_err().code, ErrorCode::Denied);
}

fn texts(sent: Vec<Delivery>) -> Vec<String> {
    sent.into_iter().map(|d| d.text).collect()
}

fn ready_for_both() -> Core {
    let mut c = setup_on();
    pair_and_connect(&mut c, PHONE_1);
    enable_push(
        &mut c,
        PHONE_1,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(1),
    );
    c
}

#[test]
fn a_receipt_for_the_turn_before_keeps_a_new_question() {
    let mut c = ready_for_both();
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    c.ev(end());
    let turn = c.active[&T].last.unwrap().0;
    c.ok(send(3, A));
    begin_turn(&mut c, T, 3);
    assert!(
        pushes(c.ev(Event::Asked {
            ask: "q".into(),
            what: question_ask("Which one?"),
        }))
        .is_empty()
    );
    c.apply(Input::Call(
        Token(PHONE_1, 1),
        Call::Seen { thread: T, turn },
    ));
    let since = c.now;
    assert_eq!(
        texts(away(&mut c, WINDOW_1, Some(since))),
        ["Question: Which one?"]
    );
}

#[test]
fn an_address_that_cannot_be_read_stops_nobody() {
    let mut c = ready_for_both();
    pair_and_connect(&mut c, PHONE_2);
    enable_push(
        &mut c,
        PHONE_2,
        Wants {
            asks: true,
            ends: true,
        },
        valid_address(2),
    );
    c.db.execute(
        "UPDATE phone_push SET address='{\"x\":1}' WHERE phone=1",
        [],
    )
    .unwrap();
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    assert_eq!(texts(pushes(c.ev(end()))), ["Done"]);
}

#[test]
fn what_was_sent_at_once_is_not_sent_again() {
    let mut c = ready_for_both();
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    assert!(
        pushes(c.ev(Event::Asked {
            ask: "q".into(),
            what: question_ask("Which one?"),
        }))
        .is_empty()
    );
    c.apply(Input::Gone(WINDOW_1));
    c.ev(Event::AskWithdrawn("q".into()));
    assert_eq!(texts(pushes(c.ev(end()))), ["Done"]);
    c.apply(Input::Hello(WINDOW_1, PROTO));
    let since = c.now;
    assert!(away(&mut c, WINDOW_1, Some(since)).is_empty());
}

#[test]
fn the_end_of_a_turn_that_left_a_question_says_nothing_new() {
    let mut c = ready_for_both();
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    let sent = pushes(c.ev(Event::Asked {
        ask: "q".into(),
        what: question_ask("Which one?"),
    }));
    assert_eq!(texts(sent), ["Question: Which one?"]);
    assert!(pushes(c.ev(end())).is_empty());
    assert_eq!(c.active[&T].row.state, State::Question);
}

#[test]
fn turning_off_the_phone_ends_the_notifications_and_keeps_who_wants_them() {
    let mut c = ready_for_both();
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    let since = c.now;
    assert!(pushes(c.ev(end())).is_empty());
    let switch = |on| Call::Switch {
        feature: Feature::Phone,
        on,
        stop: false,
    };
    let out = c.call_as(1, switch(false));
    // With this the hub also ends what is on its way.
    assert!(out.iter().any(|o| matches!(o, Out::Phones(false))));
    c.ok(send(3, A));
    begin_turn(&mut c, T, 3);
    assert!(pushes(c.ev(end())).is_empty());

    let on = PhoneCall::Allow { on: true };
    let mut sent = pushes(c.call_as(1, switch(true)));
    sent.extend(pushes(c.call_as(2, Call::Phone { call: on })));
    sent.extend(pushes(c.apply(Input::Phone(AtDoor::Access(url())))));
    assert!(sent.is_empty());
    // What the window said before does not count any more.
    c.ok(send(4, A));
    begin_turn(&mut c, T, 4);
    assert_eq!(texts(pushes(c.ev(end()))), ["Done"]);
    assert!(away(&mut c, WINDOW_1, Some(since)).is_empty());
}

#[test]
fn an_alert_outlives_a_daemon_that_ends() {
    let mut c = ready_for_both();
    assert!(away(&mut c, WINDOW_1, None).is_empty());
    c.ok(send(2, A));
    begin_turn(&mut c, T, 2);
    c.ev(text(1, "All done", Status::Done));
    c.ev(end());
    let at = c.now;
    c.apply(Input::Stop(Some(WINDOW_1), true));
    c.exit();
    assert!(c.finished() && c.kept().is_none());
    let Core { db, now, .. } = c;
    let mut next = Core::take_over(db, "test2".into(), now + 1000, Kept::default()).unwrap();
    next.apply(Input::Hello(WINDOW_1, PROTO));
    assert!(away(&mut next, WINDOW_1, None).is_empty());
    assert_eq!(
        texts(away(&mut next, WINDOW_1, Some(at))),
        ["Done: All done"]
    );
}
