use super::super::document::Checkpoint;
use super::*;

fn transcript(kinds: &str) -> Transcript {
    let mut page = Page::default();
    let id = TurnId(1);
    page.turns.push(Turn {
        id,
        account: Some(AccountId(2)),
        by_agent: false,
        at: 1,
        end: None,
    });
    for (n, c) in kinds.chars().enumerate() {
        let content = match c {
            'u' => Content::User("**user**".into()),
            't' => Content::Text("answer".into()),
            'e' => Content::Thinking(String::new()),
            'h' => Content::Thinking("one\ntwo".into()),
            'n' => Content::Notice(Notice::Said {
                warning: true,
                text: "Careful".into(),
            }),
            _ => Content::Tool(Tool {
                kind: match c {
                    'r' => ToolKind::Read,
                    'q' => ToolKind::Question,
                    'f' => ToolKind::Fetch,
                    's' => ToolKind::Search,
                    'a' => ToolKind::Agent,
                    'o' => ToolKind::Other,
                    'd' => ToolKind::Edit,
                    _ => ToolKind::Command,
                },
                label: "Run".into(),
                name: "Bash".into(),
                detail: "command".into(),
                note: String::new(),
                changed: None,
                outside: None,
            }),
        };
        let status = match c {
            'x' => Status::Failed,
            'b' => Status::Running,
            _ => Status::Done,
        };
        page.items.push(Item {
            id: ItemId(n as i64 + 2),
            turn: Some(id),
            at: 0,
            ended: None,
            status,
            content,
            parts: vec![],
        });
    }
    Transcript {
        page,
        ..Transcript::default()
    }
}

fn build(model: &mut Model, t: &Transcript) -> Vec<Row> {
    model.accounts(&t.page);
    for item in &t.page.items {
        if let Content::Text(s) | Content::Thinking(s) = &item.content {
            model
                .documents
                .insert(item.id, Document::parse(s, Checkpoint::default()));
        }
    }
    rows(model, t)
}

fn rows(model: &Model, t: &Transcript) -> Vec<Row> {
    let (turns, items) = (t.page.turns.len(), t.page.items.len());
    let mut rows = model.page(&t.page, 0..turns, 0..items, 2000);
    model.pending(t, false, &mut rows);
    rows
}

fn kinds(rows: &[Row]) -> String {
    rows.iter()
        .map(|r| match r.key {
            Key::Message(..) => 'u',
            Key::Pending(..) => 'p',
            Key::Call(..) => 'c',
            Key::Thinking(..) => 'h',
            Key::Group(..) => 'g',
            Key::Answer(..) => 't',
            Key::Work(..) => 'w',
            Key::Agent(..) => 'a',
            Key::Footer(..) => 'z',
            Key::Notice(..) => 'n',
            Key::Failure(..) => '!',
            _ => '?',
        })
        .collect()
}

#[test]
fn folds_and_exceptions_in_reading_order() {
    for (input, live, done, opened) in [
        ("ut", "ut", "utz", "utz"),
        ("ueht", "uht", "uhtz", "uhtz"),
        ("utct", "utct", "uwtz", "uwtctz"),
        ("uuct", "uuct", "uuwtz", "uuwctz"),
        ("unct", "unct", "unwtz", "unwctz"),
        ("utctunqbt", "utctuncct", "uwuncctz", "uwtctuncctz"),
        ("ucc", "ucc", "uwz", "uwccz"),
        ("ucxc", "uccc", "uwz", "uwgcz"),
        ("ucccbt", "ugt", "uwctz", "uwgctz"),
        ("uhccxct", "uhgct", "uwtz", "uwhgctz"),
        ("utt", "utt", "uwtz", "uwttz"),
        // What the agent said before it read the message.
        ("nnuct", "nnuct", "nnuwtz", "nnuwctz"),
        ("nct", "nct", "wntz", "wnctz"),
    ] {
        let mut t = transcript(input);
        let mut m = Model::default();
        assert_eq!(kinds(&build(&mut m, &t)), live, "{input}");
        t.page.turns[0].end = Some(End {
            at: 334001,
            outcome: Outcome::Completed,
        });
        assert_eq!(kinds(&build(&mut m, &t)), done, "{input}");
        m.open.insert(Key::Work(TurnId(1)));
        assert_eq!(kinds(&build(&mut m, &t)), opened, "{input}");
    }
}

#[test]
fn summaries_include_failures_and_all_kinds() {
    let mut t = transcript("ucxrdsfaot");
    let mut m = Model::default();
    let rows = build(&mut m, &t);
    assert!(
        matches!(&rows[1].kind,Kind::Fold{label,detail,failed:1} if label=="Ran 8 calls" && detail=="2 commands, 1 file read, 1 edit, 1 search, 1 page, 1 agent, 1 other call")
    );
    assert_eq!(rows[2].key, Key::Call(ItemId(4)));
    for (outcome, title) in [
        (Outcome::Completed, "Worked for"),
        (Outcome::Stopped, "Stopped after"),
        (Outcome::Failed(Failure::SessionLost), "Failed after"),
    ] {
        t.page.turns[0].end = Some(End {
            at: 334001,
            outcome,
        });
        let rows = build(&mut m, &t);
        assert!(
            matches!(&rows[1].kind,Kind::Fold{label,detail,failed:1} if label.as_str()==format!("{title} 5m 34s") && detail=="8 calls")
        );
    }
    let mut t = transcript("");
    t.page.turns[0].end = Some(End {
        at: 0,
        outcome: Outcome::Stopped,
    });
    assert!(build(&mut m, &t).is_empty());
}

fn outside_runs(n: usize) -> Transcript {
    let mut t = transcript(&"a".repeat(n));
    for item in &mut t.page.items {
        let Content::Tool(tool) = &mut item.content else {
            unreachable!()
        };
        tool.label = "Agent: Check the samples".into();
        tool.detail = "Claude".into();
        tool.outside = Some(Outside {
            engine: "claude".into(),
            account: Some(AccountId(2)),
            thread: None,
        });
    }
    t
}

#[test]
fn repeated_processes_fit_on_one_line_before_and_after_the_turn() {
    let mut t = outside_runs(2000);
    t.page.items[10].status = Status::Failed;
    t.page.items[20].status = Status::Stopped;
    t.page.items[1999].status = Status::Running;
    let mut m = Model::default();
    let live = build(&mut m, &t);
    assert_eq!(kinds(&live), "g");
    assert!(
        matches!(&live[0].kind, Kind::Fold { label, detail, failed: 1 }
        if label == "2,000 Claude runs, 1 running, 1 stopped" && detail == "Check the samples")
    );

    t.page.turns[0].end = Some(End {
        at: 1000,
        outcome: Outcome::Completed,
    });
    for i in &mut t.page.items[1000..] {
        i.turn = None;
    }
    let after = build(&mut m, &t);
    assert_eq!(kinds(&after), "wzg");
    assert_eq!(after[2].key, Key::Group(ItemId(1002)));
    m.unfold_around(&t.page, &t.page.items[1500]);
    let expanded = build(&mut m, &t);
    assert_eq!(expanded.len(), 1003);
    assert_eq!(expanded[503].key, Key::Call(ItemId(1502)));
    m.open.clear();
    m.unfold_around(&t.page, &t.page.items[900]);
    let earlier = build(&mut m, &t);
    assert_eq!(earlier.len(), 1004);
    assert_eq!(earlier[902].key, Key::Call(ItemId(902)));
}

#[test]
fn only_consecutive_processes_of_the_same_agent_account_and_task_fold_together() {
    let mut t = outside_runs(15);
    for (i, item) in t.page.items.iter_mut().enumerate() {
        let Content::Tool(tool) = &mut item.content else {
            unreachable!()
        };
        let source = tool.outside.as_mut().unwrap();
        match i {
            0..3 => source.account = Some(AccountId(1)),
            3..6 => source.engine = "other".into(),
            6..9 => tool.label = "Another job".into(),
            9..12 => source.thread = Some(ThreadId(5)),
            12 => tool.outside = None,
            _ => (),
        }
    }
    let mut m = Model::default();
    let rows = build(&mut m, &t);
    assert_eq!(kinds(&rows), "gggcccccc");
    assert_eq!(rows[2].key, Key::Group(ItemId(8)));
}

#[test]
fn what_was_open_stays_open_until_closed() {
    for (following, open, kept) in [
        (true, false, false),
        (true, true, true),
        (false, false, true),
        (false, true, true),
    ] {
        let mut m = Model::default();
        if open {
            m.open.insert(Key::Call(ItemId(4)));
        }
        let live = build(&mut m, &transcript("uccc"));
        let mut t = transcript("uccct");
        m.protect(&t.page, &live, following);
        let group = build(&mut m, &t);
        assert_eq!(kinds(&group), if kept { "ugccct" } else { "ugt" });
        t.page.turns[0].end = Some(End {
            at: 10,
            outcome: Outcome::Completed,
        });
        m.protect(&t.page, &group, following);
        let end = build(&mut m, &t);
        assert_eq!(kinds(&end), if kept { "uwgccctz" } else { "uwtz" });
        m.open.remove(&Key::Work(TurnId(1)));
        let closed = build(&mut m, &t);
        m.protect(&t.page, &closed, following);
        assert_eq!(kinds(&build(&mut m, &t)), "uwtz");
    }
}

#[test]
fn finishing_an_open_background_call_reveals_its_turn_and_group() {
    for group_shown in [false, true] {
        let mut t = transcript("uccbt");
        t.page.turns[0].end = Some(End {
            at: 1,
            outcome: Outcome::Completed,
        });
        let mut m = Model::default();
        let work = Key::Work(TurnId(1));
        if group_shown {
            m.open.insert(work);
        }
        m.open.insert(Key::Call(ItemId(5)));
        let before = build(&mut m, &t);
        assert_eq!(kinds(&before), if group_shown { "uwgctz" } else { "uwctz" });
        t.page.items[3].status = Status::Done;
        m.protect(&t.page, &before, true);
        assert_eq!(kinds(&build(&mut m, &t)), "uwgccctz");
    }
}

#[test]
fn stopped_and_failed_turns_without_work_have_no_toggle() {
    for (input, at) in [("u", 1), ("ut", 1), ("unqt", 2), ("ub", 1)] {
        let mut t = transcript(input);
        let mut m = Model::default();
        t.page.turns[0].end = Some(End {
            at: 1700,
            outcome: Outcome::Stopped,
        });
        let rows = build(&mut m, &t);
        assert_eq!(rows[at].text(), "Stopped after 1.7s");
        assert!(!rows[at].actionable());
        assert!(matches!(rows[at].kind, Kind::Said { .. }));
        t.page.turns[0].end = Some(End {
            at: 0,
            outcome: Outcome::Failed(Failure::SessionLost),
        });
        assert!(
            !build(&mut m, &t)
                .iter()
                .any(|row| matches!(row.key, Key::Work(_)))
        );
    }
}

#[test]
fn accounts_notices_agent_and_pending() {
    let mut m = Model::default();
    let mut t = transcript("tnn");
    t.page.turns[0].by_agent = true;
    t.page.turns[0].end = Some(End {
        at: 3,
        outcome: Outcome::Completed,
    });
    t.page.items[1].turn = None;
    t.page.items[1].content = Content::Notice(Notice::Compacted {
        before: Some(84000),
        after: Some(12000),
    });
    t.page.items[2].turn = None;
    t.page.items[2].content = Content::Notice(Notice::Switched {
        from: AccountId(2),
        to: AccountId(3),
    });
    m.names
        .insert(AccountId(2), ("first".into(), "Claude".into()));
    m.names
        .insert(AccountId(3), ("second".into(), "Claude".into()));
    for state in [
        PendingState::Waiting,
        PendingState::NotSent,
        PendingState::Unsure,
    ] {
        t.live.pending.push(Pending {
            request: RequestId::new_v4(),
            state,
            prompt: "later".into(),
        });
    }
    let rows = build(&mut m, &t);
    assert!(m.multiple);
    assert_eq!(kinds(&rows), "atznnppp");
    assert_eq!(rows[0].text(), "Claude went on by itself");
    assert!(matches!(
        rows[2].kind,
        Kind::Footer {
            account: Some(AccountId(2)),
            answer: Some(ItemId(2)),
            ..
        }
    ));
    assert_eq!(rows[3].text(), "Conversation compacted, 84k to 12k tokens");
    assert_eq!(rows[4].text(), "Switched from first to second");
    for (row, pending) in rows[5..].iter().zip(t.live.pending) {
        assert!(matches!(row.kind,Kind::Message{pending:Some(s),..} if s==pending.state));
    }
}

#[test]
fn a_turn_from_before_the_thread_names_no_account() {
    let mut m = Model::default();
    for (id, name) in [(1, "first"), (2, "second")] {
        let both = (name.into(), "Claude".into());
        m.names.insert(AccountId(id), both);
    }
    m.sessions = vec![AccountId(1)];
    let mut t = transcript("t");
    let turn = &mut t.page.turns[0];
    (turn.account, turn.by_agent) = (None, true);
    turn.end = Some(End {
        at: 12,
        outcome: Outcome::Failed(Failure::Agent {
            message: "Overloaded".into(),
        }),
    });
    let rows = build(&mut m, &t);
    assert_eq!(rows[0].text(), "The agent went on by itself");
    assert!(matches!(rows[2].kind, Kind::Footer { account: None, .. }));
    assert_eq!(rows[3].text(), "The agent reported an error\nOverloaded");
    // Two old turns or one account beside them are not several accounts.
    for (accounts, several) in [
        (&[None, None][..], false),
        (&[None, Some(1)], false),
        (&[None, Some(1), None, Some(1)], false),
        (&[None, Some(1), Some(2)], true),
    ] {
        let turn = |(i, account): (usize, &Option<i64>)| Turn {
            id: TurnId(100 + i as i64),
            account: account.map(AccountId),
            ..t.page.turns[0].clone()
        };
        let turns = accounts.iter().enumerate().map(turn).collect();
        let mut page = t.page.clone();
        page.turns = turns;
        m.accounts(&page);
        assert_eq!(m.multiple, several, "{accounts:?}");
    }
}

#[test]
fn one_piece_of_work_names_the_agent_once() {
    let own = |turns: i64, gap: Millis, outcome: Outcome| {
        let mut t = transcript("t");
        let (turn, item) = (t.page.turns.remove(0), t.page.items.remove(0));
        let mut at = 0;
        for n in 0..turns {
            let id = TurnId(n * 10);
            let ended = at + 1000;
            t.page.turns.push(Turn {
                id,
                by_agent: true,
                at,
                end: Some(End {
                    at: ended,
                    outcome: outcome.clone(),
                }),
                ..turn.clone()
            });
            t.page.items.push(Item {
                id: ItemId(id.0 + 1),
                turn: Some(id),
                ..item.clone()
            });
            at = ended + gap;
        }
        t
    };
    let named = |t: &Transcript| -> Vec<_> {
        let rows = build(&mut Model::default(), t);
        rows.iter()
            .filter_map(|row| match row.key {
                Key::Agent(id) => Some(id.0),
                _ => None,
            })
            .collect()
    };
    assert_eq!(named(&own(3000, 59_999, Outcome::Completed)), [0]);
    assert_eq!(named(&own(3, 60_000, Outcome::Completed)), [0, 10, 20]);
    assert_eq!(named(&own(3, 0, Outcome::Stopped)), [0, 10, 20]);
    let failed = Outcome::Failed(Failure::SessionLost);
    assert_eq!(named(&own(3, 0, failed)), [0, 10, 20]);

    // The person said something between the two, in a turn of its own or in the first.
    let mut t = own(5, 0, Outcome::Completed);
    t.page.turns[1].by_agent = false;
    t.page.items[3].content = Content::User("And now?".into());
    assert_eq!(named(&t), [0, 20, 40]);
}

#[test]
fn prompt_and_thinking_expand_independently() {
    let mut t = transcript("uhe");
    let mut m = Model::default();
    t.page.items[0].content = Content::User("**plain**\n".repeat(214).into());
    let initial = build(&mut m, &t);
    assert_eq!(kinds(&initial), "uh");
    assert_eq!(initial[0].text().lines().count(), 8);
    assert!(initial[0].text().starts_with("**plain**"));
    assert!(matches!(&initial[1].kind,Kind::Fold{detail,..} if detail=="one"));
    m.open.extend(initial.iter().map(|row| row.key));
    let rows = build(&mut m, &t);
    assert_eq!(
        rows.iter()
            .take_while(|r| matches!(r.kind, Kind::Message { .. }))
            .map(|r| r.text().lines().count())
            .sum::<usize>(),
        214
    );
    assert!(matches!(
        rows.last().unwrap().kind,
        Kind::Markdown { thinking: true, .. }
    ));
}

#[test]
fn failures_keep_their_details_and_only_the_latest_has_buttons() {
    use Failure::*;
    for (failure, title, part, choose) in [
        (
            NoProgram {
                path: "/app".into(),
            },
            "Claude was not found",
            "/app",
            false,
        ),
        (
            NoFolder {
                path: "/gone".into(),
            },
            "The folder /gone is gone",
            "Put the folder back",
            false,
        ),
        (
            SignedOut {
                command: "login".into(),
            },
            "first is not signed in",
            "login",
            true,
        ),
        (
            Limit {
                name: "5-hour limit".into(),
                until: None,
            },
            "first reached its 5-hour limit",
            "did not say",
            true,
        ),
        (
            Limit {
                name: "limit".into(),
                until: Some(0),
            },
            "first reached its limit",
            "did not say",
            true,
        ),
        (
            Limit {
                name: "limit".into(),
                until: Some(10),
            },
            "first reached its limit",
            "It reset at",
            true,
        ),
        (
            Limit {
                name: "limit".into(),
                until: Some(4322000),
            },
            "first reached its limit",
            "in 1h 12m.",
            true,
        ),
        (
            SessionLost,
            "Claude no longer has this conversation",
            "starts a new one",
            false,
        ),
        (
            NoSession,
            "first can't open this conversation",
            "Another account had this conversation last.",
            true,
        ),
        (
            Exited {
                code: Some(1),
                signal: None,
                error: "stderr".into(),
            },
            "Claude stopped unexpectedly",
            "code 1 after 4m 12s",
            false,
        ),
        (
            Exited {
                code: None,
                signal: Some(9),
                error: "stderr".into(),
            },
            "Claude was killed",
            "signal 9 after 4m 12s",
            false,
        ),
        (
            Exited {
                code: None,
                signal: None,
                error: "oops".into(),
            },
            "Claude could not be started",
            "oops",
            false,
        ),
        (
            DaemonStopped,
            "The daemon stopped while Claude was working",
            "continues",
            false,
        ),
        (
            Agent {
                message: "message".into(),
            },
            "Claude reported an error",
            "message",
            false,
        ),
    ] {
        let mut t = transcript("u");
        let mut m = Model::default();
        m.names
            .insert(AccountId(2), ("first".into(), "Claude".into()));
        t.page.turns[0].end = Some(End {
            at: 252001,
            outcome: Outcome::Failed(failure.clone()),
        });
        for last in [true, false] {
            let rows = build(&mut m, &t);
            assert!(rows[1].text().starts_with(title));
            assert!(rows[1].text().contains(part));
            assert!(
                matches!(&rows[1].kind,Kind::Failure{choose:c,command,..} if *c==(last && choose) && command.is_some()==(last && matches!(failure,SignedOut{..})))
            );
            t.page.turns.push(Turn {
                id: TurnId(20),
                end: None,
                ..t.page.turns[0].clone()
            });
        }
    }
    let message = "a\n".repeat(1000);
    let mut t = transcript("u");
    t.page.turns[0].end = Some(End {
        at: 1,
        outcome: Outcome::Failed(Agent {
            message: message.clone(),
        }),
    });
    let rows = build(&mut Model::default(), &t);
    assert!(rows.len() > 80);
    assert!(
        rows[1..]
            .iter()
            .map(Row::text)
            .collect::<Vec<_>>()
            .join("\n")
            .ends_with(&message)
    );
}

#[test]
fn a_refused_conversation_names_the_account_that_had_it() {
    let mut m = Model::default();
    let names = [("Codex a", "Codex"), ("Codex b", "Codex"), ("Kimi", "Kimi")];
    for (id, (name, agent)) in (1..).zip(names) {
        m.names.insert(AccountId(id), (name.into(), agent.into()));
    }
    let mut t = transcript("");
    t.page.turns[0].end = Some(End {
        at: 1,
        outcome: Outcome::Failed(Failure::NoSession),
    });
    for (sessions, had) in [
        (&[1, 3][..], "Codex a"),
        (&[3], "Another account"),
        // It has begun one of its own since.
        (&[2, 3], "Another account"),
    ] {
        m.sessions = sessions.iter().map(|id| AccountId(*id)).collect();
        let row = &build(&mut m, &t)[0];
        let rest = "had this conversation last. Choose that one to go on, or start a new thread.";
        assert!(
            row.text().ends_with(&format!("{had} {rest}")),
            "{sessions:?}"
        );
    }
}

#[test]
fn texts_name_the_agent_of_the_account() {
    use Failure::*;
    let mut m = Model::default();
    m.names
        .insert(AccountId(2), ("Codex client".into(), "Codex".into()));
    let mut t = transcript("t");
    t.page.turns[0].by_agent = true;
    assert_eq!(build(&mut m, &t)[0].text(), "Codex went on by itself");
    t.page.turns[0].by_agent = false;
    let text = String::new;
    let exited = |code, signal| Exited {
        code,
        signal,
        error: text(),
    };
    for failure in [
        NoProgram { path: text() },
        SignedOut { command: text() },
        Limit {
            name: text(),
            until: None,
        },
        NoSession,
        SessionLost,
        exited(Some(1), None),
        exited(None, Some(9)),
        exited(None, None),
        DaemonStopped,
        Agent { message: text() },
    ] {
        t.page.turns[0].end = Some(End {
            at: 252001,
            outcome: Outcome::Failed(failure.clone()),
        });
        let rows = build(&mut m, &t);
        assert!(
            rows.iter().any(|r| r.text().contains("Codex")),
            "{failure:?}"
        );
        assert!(!rows.iter().any(|r| r.text().contains("Claude")));
    }
}

#[test]
fn the_title_of_a_thought_shows_without_its_marks() {
    for (text, detail) in [("**Well**\n\nThen this.", "Well"), ("one\ntwo", "one")] {
        assert_eq!(thinking_detail(text), detail);
    }
}

#[test]
fn a_message_that_was_not_sent_is_sent_again_after_the_sign_in() {
    let mut t = transcript("u");
    t.page.turns[0].end = Some(End {
        at: 252001,
        outcome: Outcome::Failed(bc_proto::Failure::SignedOut {
            command: "login".into(),
        }),
    });
    let mut m = Model::default();
    let mut says = |t: &Transcript, words: &str| {
        let rows = build(&mut m, t);
        rows.iter().any(|row| row.text().contains(words))
    };
    assert!(says(&t, "then send Continue."));
    // It said something before it read the message, or nothing at all.
    for items in [transcript("n").page.items, vec![]] {
        t.page.items = items;
        assert!(says(&t, "then send your message again."));
        assert!(!says(&t, "Continue"));
    }
}

fn pictured(kept: Result<u8, &str>) -> Part {
    Part {
        format: Format::Plain,
        before: 0,
        bytes: 0,
        total: 0,
        file: None,
        picture: Some(Look {
            kept: kept
                .map(|n| Picture {
                    id: PictureId([n; 32]),
                    width: 80,
                    height: 40,
                    bytes: 100,
                })
                .map_err(Into::into),
            file: None,
            original: None,
        }),
    }
}

#[test]
fn a_closed_group_counts_its_pictures_apart_from_the_files() {
    let mut t = transcript("ucrrrt");
    let mut m = Model::default();
    t.page.items[1].parts = vec![pictured(Ok(1)), pictured(Ok(2)), pictured(Err("Empty."))];
    t.page.items[2].parts = vec![pictured(Ok(1))];
    // It is a picture that was looked at, whether it is kept or not.
    t.page.items[3].parts = vec![pictured(Err("Damaged."))];
    let detail = |rows: &[Row]| match &rows[1].kind {
        Kind::Fold { label, detail, .. } => format!("{label}: {detail}"),
        other => panic!("{other:?}"),
    };
    let rows = build(&mut m, &t);
    assert_eq!(
        detail(&rows),
        "Ran 4 calls: 1 command, 1 file read, 5 pictures"
    );
    t.page.turns[0].end = Some(End {
        at: 334001,
        outcome: Outcome::Completed,
    });
    let rows = build(&mut m, &t);
    assert_eq!(detail(&rows), "Worked for 5m 34s: 4 calls, 5 pictures");
}

#[test]
fn an_open_call_has_its_text_and_its_pictures_in_the_order_of_the_result() {
    let mut t = transcript("uc");
    let text = |text: &str| Part {
        format: Format::Plain,
        before: 0,
        bytes: text.len() as u64,
        total: text.len() as u64,
        file: None,
        picture: None,
    };
    t.page.items[1].parts = vec![
        pictured(Ok(1)),
        text("one"),
        pictured(Ok(2)),
        pictured(Ok(3)),
        pictured(Err("The picture is empty.")),
        pictured(Ok(2)),
        text("two"),
    ];
    let mut m = Model::default();
    assert_eq!(build(&mut m, &t).len(), 2);
    m.open.insert(Key::Call(ItemId(3)));
    for (part, said) in [(1, "one"), (6, "two")] {
        let result = Some(Ok(Body::new(Format::Plain, said.into())));
        m.bodies.insert(
            (ItemId(3), part),
            (t.page.items[1].parts[part as usize].clone(), result),
        );
    }
    let rows = build(&mut m, &t);
    let shown = rows[2..].iter().map(|row| match (&row.kind, row.key) {
        (Kind::Pictures(pictures, first), Key::Pictures((_, part))) => {
            let ids: Vec<_> = pictures.iter().map(|p| p.id.0[0]).collect();
            format!("{part}: {ids:?} from {first}")
        }
        (_, Key::Hint((_, part)) | Key::Body((_, part), _)) => format!("{part}: {}", row.text()),
        other => panic!("{other:?}"),
    });
    assert_eq!(
        shown.collect::<Vec<_>>(),
        [
            "0: [1] from 0",
            "1: one",
            "2: [2, 3] from 1",
            "4: The picture is empty.",
            "5: [2] from 4",
            "6: two"
        ]
    );
}

#[test]
fn a_call_is_unfolded_out_of_its_turn_and_its_group() {
    let mut t = transcript("uccctcccct");
    t.page.turns[0].end = Some(End {
        at: 1,
        outcome: Outcome::Completed,
    });
    let mut m = Model::default();
    assert_eq!(kinds(&build(&mut m, &t)), "uwtz");
    m.unfold(&t.page, &t.page.items[6]);
    let rows = build(&mut m, &t);
    assert!(
        rows.iter()
            .any(|row| row.key == Key::Call(t.page.items[6].id))
    );
    // The other group stays closed.
    assert!(
        !rows
            .iter()
            .any(|row| row.key == Key::Call(t.page.items[1].id))
    );
}

#[test]
fn a_card_says_how_far_the_sign_in_is() {
    let mut t = transcript("u");
    t.page.turns[0].end = Some(End {
        at: 1000,
        outcome: Outcome::Failed(bc_proto::Failure::SignedOut {
            command: "login".into(),
        }),
    });
    let account = t.page.turns[0].account.unwrap();
    let mut m = Model::default();
    let ready = Some((account, false));
    let continues = "send Continue. The agent has your message already.";
    for (state, says, button, offers) in [
        (
            SignIn::InTerminal,
            "Run this in a terminal, then ",
            None,
            true,
        ),
        (
            SignIn::Here,
            "Sign in, or run this in a terminal, then ",
            ready,
            true,
        ),
        (
            SignIn::Waiting,
            "Go on in your browser. If no page opened there, run this in a terminal, then ",
            Some((account, true)),
            true,
        ),
        (
            SignIn::Failed("No network.".into()),
            "The sign-in failed: No network.\nSign in, or run this in a terminal, then ",
            ready,
            true,
        ),
        (
            SignIn::Done(2000),
            "You signed in after that. Now ",
            None,
            false,
        ),
        // It ran out again.
        (
            SignIn::Done(999),
            "Sign in, or run this in a terminal, then ",
            ready,
            true,
        ),
    ] {
        m.sign_ins.insert(account, state);
        let rows = build(&mut m, &t);
        let Some(Row {
            kind:
                Kind::Failure {
                    text,
                    choose,
                    command,
                    sign_in,
                    ..
                },
            ..
        }) = rows.last()
        else {
            panic!()
        };
        let (title, rest) = text.split_once('\n').unwrap();
        let rest = rest.strip_suffix("\nlogin").unwrap_or(rest);
        assert_eq!(rest, format!("{says}{continues}"));
        assert_eq!(title.ends_with(" was not signed in"), !offers);
        assert_eq!(
            (*sign_in, *choose, command.is_some()),
            (button, offers, offers)
        );
    }
    // One that is over offers nothing.
    m.sign_ins.insert(account, SignIn::Here);
    t.page.turns.push(Turn {
        id: TurnId(20),
        end: None,
        ..t.page.turns[0].clone()
    });
    let rows = build(&mut m, &t);
    let any = rows.iter().any(|row| {
        matches!(
            row.kind,
            Kind::Failure {
                sign_in: Some(_),
                ..
            }
        )
    });
    assert!(!any);
}

#[test]
fn a_turn_without_both_times_has_no_duration() {
    for (outcome, word) in [
        (Outcome::Completed, "Worked"),
        (Outcome::Stopped, "Stopped"),
        (Outcome::Failed(Failure::SessionLost), "Failed"),
    ] {
        for (start, at) in [(0, 0), (0, 12345), (12345, 0)] {
            let mut t = transcript("uc");
            t.page.turns[0].at = start;
            t.page.turns[0].end = Some(End {
                at,
                outcome: outcome.clone(),
            });
            let rows = build(&mut Model::default(), &t);
            assert!(matches!(&rows[1].kind,Kind::Fold{label,..} if label==word));
            if at == 0 {
                assert!(!rows.iter().any(|r| matches!(r.kind, Kind::Footer { .. })));
            }
        }
    }
}
