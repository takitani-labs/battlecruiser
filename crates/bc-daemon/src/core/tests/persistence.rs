use super::*;

#[test]
fn switches_wait_for_exit_and_only_session_events_change_ownership() {
    let mut c = started();
    assert_eq!(c.err(configure(B)), ErrorCode::Busy);
    c.ev(Event::Session("session".into()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    assert!(commands(&c.call_as(2, configure(A))).is_empty());
    c.ev(asked("approval"));
    c.ev(Event::Background(vec!["work".into()]));
    assert_eq!(
        commands(&c.call_as(2, configure(B))),
        [&Control::Retire { interrupt: false }]
    );
    let live = Live {
        sessions: vec![A],
        ..Live::default()
    };
    assert_eq!(c.current().live, live);
    assert_eq!(
        db::projects(&c.db, None).unwrap()[0].config,
        Some(config(B))
    );
    for (n, account) in [(2, B), (3, B), (4, A)] {
        let out = c.call_as(1, send(n, account));
        assert!(launches(&out).is_empty() && commands(&out).is_empty());
        let saved = c.current();
        c.ev(Event::Session("stale".into()));
        c.ev(Event::TurnStarted { by_agent: true });
        c.ev(end());
        assert_eq!(c.current(), saved);
        let out = c.exit();
        assert_eq!(launches(&out)[0].resume.as_deref(), Some("session"));
        assert_eq!(launches(&out)[0].config.account, account);
        assert_eq!(commands(&out).len(), 1);
        let out = c.ev(Event::TurnEnded(Outcome::Failed(Failure::NoSession)));
        assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
        assert_eq!(
            c.outcome(),
            Outcome::Failed(if account == A {
                Failure::SessionLost
            } else {
                Failure::NoSession
            })
        );
        assert!(
            c.current()
                .live
                .pending
                .iter()
                .all(|p| p.state == PendingState::NotSent)
        );
        if n == 3 {
            c.ok(configure(A));
        }
    }
    let page = c.current().page;
    assert_eq!(page.items.len(), 3);
    assert_eq!(page.items[1].turn, None);
    assert!(page.items[1].id.0 < page.turns[1].id.0);
    assert_eq!(
        page.items[1].content,
        Content::Notice(Notice::Switched { from: A, to: B })
    );
    assert_eq!(
        page.items[2].content,
        Content::Notice(Notice::Switched { from: B, to: A })
    );
    c.exit();
    let out = c.call_as(2, send(5, A));
    assert_eq!(launches(&out)[0].resume, None);
}

#[test]
fn a_signed_out_turn_retires_the_agent_and_keeps_the_session() {
    let mut c = started();
    c.ev(Event::Session("session".into()));
    c.ev(Event::TurnStarted { by_agent: false });
    c.ev(Event::Read(req(1)));
    c.ok(send(2, A));
    let out = c.ev(Event::TurnEnded(Outcome::Failed(Failure::SignedOut {
        command: "kimi login".into(),
    })));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
    assert_eq!(
        c.outcome(),
        Outcome::Failed(Failure::SignedOut {
            command: "kimi login".into(),
        })
    );
    assert_eq!(c.current().live.pending.len(), 1);
    assert_eq!(c.current().live.pending[0].state, PendingState::NotSent);
    c.exit();
    let out = c.call_as(1, send(3, A));
    assert_eq!(launches(&out)[0].resume.as_deref(), Some("session"));
}

#[test]
fn a_start_says_the_first_model_of_the_account() {
    let model = |id: &str| Model {
        id: id.into(),
        name: id.into(),
        efforts: vec![],
        efforts_later: false,
        effort: None,
        ultracode: false,
    };
    let mut c = done();
    c.exit();
    let out = c.call_as(1, send(2, A));
    assert_eq!(launches(&out)[0].first_model, None);
    c.ev(Event::Models(vec![model("m"), model("a")]));
    c.exit();
    let out = c.call_as(1, send(3, A));
    assert_eq!(launches(&out)[0].first_model.as_deref(), Some("m"));
    assert_eq!(launches(&out)[0].own_effort, None);
    // And the effort that the model of the thread has by itself.
    let at = |id: &str, effort: &str| Model {
        effort: Some(effort.into()),
        ..model(id)
    };
    c.ev(Event::Models(vec![at("m", "low"), at("a", "high")]));
    for (request, chosen, own) in [(4, None, "low"), (5, Some("a"), "high")] {
        c.exit();
        c.ok(Call::Configure {
            thread: T,
            config: Config {
                model: chosen.map(str::to_owned),
                ..config(A)
            },
        });
        let out = c.call_as(1, send(request, A));
        assert_eq!(launches(&out)[0].own_effort.as_deref(), Some(own));
    }
}

#[test]
fn ultracode_and_the_mode_stay_with_the_thread_and_its_project() {
    let mut c = done();
    c.exit();
    let on = Config {
        ultracode: true,
        mode: Some("auto".into()),
        ..config(A)
    };
    c.ok(Call::Configure {
        thread: T,
        config: on.clone(),
    });
    assert_eq!(db::thread(&c.db, T).unwrap().unwrap().config, on);
    let project = |c: &Core| db::projects(&c.db, None).unwrap()[0].config.clone();
    assert_eq!(project(&c), Some(on.clone()));
    let out = c.call_as(1, send(2, A));
    assert_eq!(launches(&out)[0].config, on);
    // Also in a new thread, from its first message on.
    c.ok(Call::Start {
        project: P,
        request: req(3),
        config: on.clone(),
        was: Prompt::default(),
        prompt: "second".into(),
        worktree: false,
        approach: None,
    });
    let threads = db::threads(&c.db).unwrap();
    assert_eq!(threads.len(), 2);
    assert!(threads.iter().all(|t| t.config == on));
}

#[test]
fn the_efforts_of_a_model_are_kept_once_they_are_known() {
    let model = |id: &str, efforts: Option<&[&str]>| Model {
        id: id.into(),
        name: id.into(),
        efforts: (efforts.unwrap_or_default().iter())
            .map(|e| (*e).into())
            .collect(),
        efforts_later: efforts.is_none(),
        effort: None,
        ultracode: false,
    };
    let mut c = started();
    c.ok(Call::Watch);
    let list = |b| vec![model("a", Some(&["low"])), model("b", b), model("c", None)];
    c.ev(Event::Models(list(None)));
    let out = c.ev(Event::Model(model("b", Some(&["high"]))));
    assert_eq!(
        db::accounts(&c.db).unwrap()[0].models,
        list(Some(&["high"]))
    );
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Send(_, m) if matches!(**m, ServerMsg::Account(_))))
    );
    // Another new conversation knows as little as the first one.
    for nothing_new in [
        Event::Models(list(None)),
        Event::Model(model("b", Some(&["high"]))),
        Event::Model(model("gone", Some(&["high"]))),
    ] {
        assert!(c.ev(nothing_new).is_empty());
        assert_eq!(
            db::accounts(&c.db).unwrap()[0].models,
            list(Some(&["high"]))
        );
    }
    // An old conversation does not say which one the model has by itself.
    let own = Model {
        effort: Some("high".into()),
        ..model("b", Some(&["high"]))
    };
    c.ev(Event::Model(own.clone()));
    for says_less in [
        Event::Model(model("b", Some(&["high"]))),
        Event::Models(list(None)),
    ] {
        assert!(c.ev(says_less).is_empty());
        assert_eq!(db::accounts(&c.db).unwrap()[0].models[1], own);
    }
    c.ev(Event::Models(list(Some(&[]))));
    c.ev(Event::Models(list(None)));
    assert_eq!(db::accounts(&c.db).unwrap()[0].models, list(Some(&[])));
}

#[test]
fn newest_thread_sets_project_config_and_models_survive_scan() {
    let mut c = done();
    c.ok(Call::Start {
        project: P,
        request: req(2),
        config: config(B),
        was: Prompt::default(),
        prompt: "second".into(),
        worktree: false,
        approach: None,
    });
    let mut new = config(A);
    new.model = Some("m".into());
    c.ok(Call::Configure {
        thread: T,
        config: new,
    });
    assert_eq!(
        db::projects(&c.db, None).unwrap()[0].config,
        Some(config(B))
    );
    let models = vec![Model {
        id: "m".into(),
        name: "model".into(),
        efforts: vec![],
        efforts_later: false,
        effort: None,
        ultracode: false,
    }];
    c.ev(Event::Models(models.clone()));
    assert!(db::accounts(&c.db).unwrap()[0].models.is_empty());
    c.exit();
    c.ok(send(3, A));
    c.ev(Event::Models(models.clone()));
    c.apply(Input::Accounts(vec![account("one")]));
    let accounts = db::accounts(&c.db).unwrap();
    assert_eq!(accounts[0].models, models);
    assert!(!accounts[1].present);
    c.apply(Input::Accounts(vec![account("two"), account("new")]));
    assert_eq!(db::accounts(&c.db).unwrap()[1].id, B);
    assert_eq!(db::accounts(&c.db).unwrap()[2].id, AccountId(3));
}

#[test]
fn a_scan_brings_the_models_of_an_account_that_has_none_yet() {
    let mut c = done();
    let found = |id: &str| {
        let mut found = account("one");
        found.models = vec![Model {
            id: id.into(),
            name: "model".into(),
            efforts: vec!["high".into()],
            efforts_later: false,
            effort: None,
            ultracode: false,
        }];
        found
    };
    let models = |c: &Core| db::accounts(&c.db).unwrap()[0].models.clone();
    assert!(models(&c).is_empty());
    c.apply(Input::Accounts(vec![found("kept")]));
    assert_eq!(models(&c), found("kept").models);
    c.apply(Input::Accounts(vec![account("one")]));
    assert_eq!(models(&c), found("kept").models);
    c.apply(Input::Accounts(vec![found("other")]));
    assert_eq!(models(&c), found("kept").models, "the agent's own list");
}

#[test]
fn a_scan_fills_missing_efforts_without_replacing_the_model_list() {
    let mut c = done();
    let model = |id: &str, name: &str, efforts: &[&str], later: bool, effort: Option<&str>| Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
        efforts_later: later,
        effort: effort.map(str::to_owned),
        ultracode: false,
    };
    let mut initial = account("one");
    initial.models = vec![
        model("k3", "K3", &[], true, None),
        model("grok-4.6", "Grok 4.6", &[], false, None),
        model("haiku", "Haiku 4.5", &[], false, None),
        model("kept", "Kept", &["low"], false, Some("low")),
    ];
    c.apply(Input::Accounts(vec![initial]));

    let mut scanned = account("one");
    scanned.models = vec![
        model("k3", "K3", &["low", "high", "max"], false, Some("high")),
        model(
            "grok-4.6",
            "Grok 4.6",
            &["xhigh", "high", "low"],
            false,
            Some("high"),
        ),
        // A static placeholder with a different display name does not overwrite a known empty list.
        model("haiku", "Haiku", &["low", "high"], false, None),
        model("kept", "Kept", &["max"], false, Some("max")),
        model("extra", "Extra", &["high"], false, None),
    ];
    c.apply(Input::Accounts(vec![scanned]));

    assert_eq!(
        db::accounts(&c.db).unwrap()[0].models,
        vec![
            model("k3", "K3", &["low", "high", "max"], false, Some("high")),
            model(
                "grok-4.6",
                "Grok 4.6",
                &["xhigh", "high", "low"],
                false,
                Some("high")
            ),
            model("haiku", "Haiku 4.5", &[], false, None),
            model("kept", "Kept", &["low"], false, Some("low")),
        ]
    );

    // A stale disjoint placeholder list is replaced once the scan includes the account's default model.
    let mut proxy = account("two");
    proxy.model = Some("k3.1-pro".into());
    proxy.models = vec![
        model("opus", "Opus", &["high"], false, None),
        model("haiku", "Haiku", &["high"], false, None),
    ];
    c.apply(Input::Accounts(vec![proxy]));

    let mut proxy_scanned = account("two");
    proxy_scanned.model = Some("k3.1-pro".into());
    proxy_scanned.models = vec![
        model("k3.1-pro", "k3.1-pro", &["low", "high", "max"], false, None),
        model(
            "k3.2-flash",
            "k3.2-flash",
            &["low", "high", "max"],
            false,
            None,
        ),
    ];
    c.apply(Input::Accounts(vec![proxy_scanned.clone()]));
    assert_eq!(db::accounts(&c.db).unwrap()[1].models, proxy_scanned.models);
}

#[test]
fn an_account_has_the_mode_that_its_agent_said_last() {
    let mode = |name: &str, full| {
        let name = name.into();
        Some(Mode { name, full })
    };
    let found = |name: &str| {
        let mut found = account("one");
        found.mode = mode(name, true);
        vec![found]
    };
    let mut c = done();
    let now = |c: &Core| db::accounts(&c.db).unwrap()[0].mode.clone();
    assert_eq!(now(&c), None);
    c.apply(Input::Accounts(found("all")));
    assert_eq!(now(&c), mode("all", true));
    // The next build can start the agent in another way.
    c.apply(Input::Accounts(found("everything")));
    assert_eq!(now(&c), mode("everything", true));

    c.ok(Call::Watch);
    c.ok(send(3, A));
    let out = c.ev(Event::Mode(mode("some", false).unwrap()));
    let said = |out: &Out| matches!(out, Out::Send(_, m) if matches!(&**m, ServerMsg::Account(_)));
    assert!(out.iter().any(said));
    let again = c.ev(Event::Mode(mode("some", false).unwrap()));
    assert!(!again.iter().any(said));
    c.apply(Input::Accounts(found("everything")));
    assert_eq!(now(&c), mode("some", false));
    c.ev(Event::Mode(mode("everything", true).unwrap()));
    assert_eq!(now(&c), mode("everything", true));
}

#[test]
fn item_replacement_removal_and_hidden_subagents() {
    let mut c = started();
    c.ev(begin());
    c.ev(text(10, "a", Status::Running));
    let bytes = c.db.total_changes();
    let out = c.ev(Event::Append {
        key: Key(10),
        text: "Ω".into(),
    });
    assert!(matches!(&out[0],Out::Send(_,m) if matches!(**m,ServerMsg::Append(Append{at:1,..}))));
    assert_eq!(c.db.total_changes(), bytes);
    let item = c.current().page.items.pop().unwrap();
    assert_eq!(item.content, Content::Text("aΩ".into()));
    assert!(db::item(&c.db, item.id).unwrap().is_none());
    c.ev(text(1, "new", Status::Done));
    c.ev(text(10, "final", Status::Done));
    assert_eq!(c.current().page.items[0].id, item.id);
    assert_eq!(
        db::item(&c.db, item.id).unwrap().unwrap().content,
        Content::Text("final".into())
    );
    c.ev(text(10, "revised", Status::Running));
    let page = c.current().page;
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].id, item.id);
    assert_eq!(page.items[0].status, Status::Running);
    assert_eq!(page.items[0].content, Content::Text("revised".into()));
    let out = c.ev(Event::Removed(Key(10)));
    assert_eq!(change(&out).removed, [item.id]);
    assert!(db::item(&c.db, item.id).unwrap().is_none());
    assert!(c.current().page.items[0].id > item.id);
    for status in [Status::Running, Status::Done] {
        assert!(
            c.ev(Event::Item {
                parent: Some(Key(1)),
                key: Key(2),
                status,
                content: Content::Thinking("inside".into()),
                parts: None
            })
            .is_empty()
        );
        assert_eq!(c.current().page.items.len(), 1);
    }
    let parent: i64 =
        c.db.query_row(
            "SELECT parent FROM items WHERE parent IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(parent, c.current().page.items[0].id.0);
}

fn tool(status: Status, parts: Option<Vec<NewPart>>) -> Event {
    Event::Item {
        key: Key(1),
        parent: None,
        status,
        content: Content::Tool(Tool {
            name: "test".into(),
            kind: ToolKind::Agent,
            label: "test".into(),
            detail: String::new(),
            note: String::new(),
            changed: None,
            outside: None,
        }),
        parts,
    }
}

#[test]
fn bodies_are_separate_cut_on_characters_and_survive_late_results() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let text = format!("é{}界", "x".repeat(256 * 1024 - 3));
    let p = NewPart {
        format: Format::Plain,
        total: Some(1_000_000),
        text,
        file: Some("log".into()),
        picture: None,
    };
    c.ev(tool(Status::Running, Some(vec![p])));
    let i = c.current().page.items.pop().unwrap();
    assert_eq!(i.parts[0].bytes, 256 * 1024 - 1);
    assert_eq!(i.parts[0].total, 1_000_000);
    assert_eq!(db::item(&c.db, i.id).unwrap(), Some(i.clone()));
    c.ev(Event::Background(vec!["running".into()]));
    c.ev(end());
    c.ok(send(2, A));
    c.ev(tool(Status::Done, None));
    let now = c.current().page.items.pop().unwrap();
    assert_eq!(now.turn, i.turn);
    assert_eq!(now.parts, i.parts);
    let fetch = Call::Body {
        item: i.id,
        part: 0,
    };
    let kept = format!("é{}", "x".repeat(256 * 1024 - 3));
    assert_eq!(c.ok(fetch.clone()), Reply::Body(kept));
    c.ev(tool(Status::Done, Some(vec![])));
    assert_eq!(c.err(fetch), ErrorCode::NotFound);

    let part = NewPart {
        format: Format::Plain,
        total: None,
        text: "x".into(),
        file: None,
        picture: None,
    };
    for (status, kept) in [(Status::Running, 0), (Status::Done, 1)] {
        c.ev(Event::Item {
            key: Key(2),
            parent: None,
            status,
            content: Content::Text("answer".into()),
            parts: Some(vec![part.clone()]),
        });
        let item = c.current().page.items.pop().unwrap();
        assert_eq!(item.parts.len(), kept);
    }
}

#[test]
fn whole_turns_and_interstitial_notices_have_exactly_one_page() {
    let mut c = done();
    c.ev(text(1, "between", Status::Done));
    c.ok(send(2, A));
    c.ev(begin());
    c.ev(Event::Read(req(2)));
    c.ev(text(2, "a", Status::Done));
    c.ev(end());
    c.ev(text(3, "newest", Status::Done));
    let all = c.current();
    assert_eq!(all.page.items.len(), 5);
    c.page_size = 1;
    let mut t = c.current();
    assert_eq!(t.page.more, Some(t.page.items[0].id.0));
    assert_eq!(t.page.items.len(), 4);
    assert_eq!(t.page.items[0].turn, None);
    let Reply::Older(p) = c.ok(Call::Older {
        thread: T,
        before: t.page.more.unwrap(),
    }) else {
        panic!()
    };
    t.prepend(p);
    assert_eq!(t, all);
    c.page_size = 200;
    c.ok(send(3, A));
    c.ev(text(4, &"x".repeat(1024 * 1024), Status::Running));
    assert!(c.current().page.more.is_some());
    assert_eq!(c.current().page.turns.len(), 1);
}

#[test]
fn orderly_and_abrupt_shutdown() {
    for orderly in [true, false] {
        let mut c = started();
        c.ev(begin());
        c.ev(tool(Status::Running, None));
        c.ev(text(2, "unfinished", Status::Running));
        c.ev(asked("question"));
        c.ev(Event::Background(vec!["work".into()]));
        if orderly {
            let out = c.apply(Input::Stop(Some(3), false));
            assert_eq!(commands(&out), [&Control::Retire { interrupt: true }]);
            assert_eq!(c.err(Call::Watch), ErrorCode::Stopping);
            assert!(!c.finished());
            c.ev(end());
            c.exit();
            assert!(c.finished());
        }
        let c = Core::new(c.db, "again".into(), 3000).unwrap();
        let t = c.current();
        assert_eq!(c.outcome(), Outcome::Failed(Failure::DaemonStopped));
        assert!(t.page.items.iter().all(|i| i.status == Status::Stopped));
        assert_eq!(t.page.items.len(), if orderly { 2 } else { 1 });
        assert!(t.live.asks.is_empty() && t.live.background.is_empty());
        assert_eq!(
            t.live.pending[0].state,
            if orderly {
                PendingState::NotSent
            } else {
                PendingState::Unsure
            }
        );
        assert_eq!(c.row().state, State::Failed);
        assert!(c.row().unseen);
    }
}

#[test]
fn a_constraint_only_reverts_its_own_step() {
    let mut c = started();
    c.db.execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT,'refused'); END;",
    )
    .unwrap();
    let Reply::Thread(other) = c.ok(Call::Start {
        project: P,
        request: req(2),
        config: config(A),
        was: Prompt::default(),
        prompt: "second".into(),
        worktree: false,
        approach: None,
    }) else {
        panic!()
    };
    let out = c
        .batch(
            900,
            vec![
                Input::Agent(other, text(1, "partial", Status::Running)),
                Input::Agent(other, Event::Session("refused".into())),
                Input::Agent(T, begin()),
                Input::Agent(T, Event::Read(req(1))),
            ],
        )
        .unwrap();
    assert!(out.iter().any(|o| matches!(o, Out::Drop(1))));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: true }]);
    let t = c.snapshot(other).unwrap();
    assert_eq!(t.page.items[0].status, Status::Stopped);
    assert_eq!(t.live.pending[0].state, PendingState::NotSent);
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Stopped
    );
    assert_eq!(c.current().page.items.len(), 1);
    assert_eq!(c.active[&T].process, Process::Up);
}

#[test]
fn a_thread_does_not_go_on_in_the_conversation_of_another_one() {
    let mut c = started();
    c.ev(Event::Session("one".into()));
    let start = Call::Start {
        project: P,
        request: req(2),
        config: config(B),
        was: Prompt::default(),
        prompt: "second".into(),
        worktree: false,
        approach: None,
    };
    let Reply::Thread(other) = c.ok(start) else {
        panic!()
    };
    let out = c.apply(Input::Agent(other, Event::Session("one".into())));
    assert!(!out.iter().any(|o| matches!(o, Out::Drop(_))));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: true }]);
    let t = c.snapshot(other).unwrap();
    let Outcome::Failed(Failure::Agent { message }) =
        &t.page.turns[0].end.as_ref().unwrap().outcome
    else {
        panic!("{t:?}")
    };
    assert_eq!(
        message,
        "It opened the conversation of another thread. Send your message again."
    );
    assert_eq!(t.live.pending[0].state, PendingState::NotSent);
    assert_eq!(t.live.sessions, []);
    assert_eq!(c.current().live.sessions, [A]);
    assert_eq!(c.active[&T].process, Process::Up);

    // The next one is its own.
    c.apply(Input::Exit(other, crashed()));
    let again = Call::Send {
        by: None,
        thread: other,
        account: B,
        request: req(3),
        was: Prompt::default(),
        prompt: "again".into(),
    };
    let out = c.call_as(1, again);
    assert_eq!(launches(&out)[0].resume, None);
    c.apply(Input::Agent(other, Event::Session("two".into())));
    // What the thread has itself is no reason to stop.
    c.apply(Input::Agent(other, Event::Session("two".into())));
    assert_eq!(c.snapshot(other).unwrap().live.sessions, [B]);
    assert_eq!(c.active[&other].process, Process::Up);
}

#[test]
fn a_message_that_was_not_stored_does_not_reach_the_agent() {
    let mut c = started();
    // The thread is saved after the message.
    c.db.execute_batch(
        "CREATE TRIGGER refuse BEFORE UPDATE ON threads WHEN (SELECT count(*) FROM pending)=2
         BEGIN SELECT RAISE(ABORT,'refused'); END;",
    )
    .unwrap();
    let out = c.call_as(1, send(2, A));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: true }]);
    assert!(out.iter().any(|o| matches!(o, Out::Drop(1))));
}

#[test]
fn failure_to_write_storage_does_not_return_any_output() {
    let mut c = started();
    c.db.execute_batch("PRAGMA query_only=ON").unwrap();
    let result = c.batch(
        400,
        vec![
            Input::Call(Token(1, 1), Call::Open { thread: T }),
            Input::Call(Token(1, 2), send(2, A)),
        ],
    );
    assert!(result.is_err());
}

#[test]
fn a_message_waits_for_another_program_that_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let mut c = Core::new(db::open(&path).unwrap(), "test".into(), 1).unwrap();
    c.batch(
        1,
        vec![
            Input::Hello(1, PROTO),
            Input::Accounts(vec![account("one")]),
            Input::Project(Token(1, 1), Ok(("/p".into(), "p".into()))),
        ],
    )
    .unwrap();
    c.ok(Call::Choose {
        accounts: vec![(A, true)],
        search: true,
    });
    c.ok(start());
    let other = Connection::open(&path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        other.execute_batch("COMMIT").unwrap();
    });
    c.ok(send(2, A));
    writer.join().unwrap();
}

#[test]
fn a_conversation_that_cannot_be_read_fails_alone() {
    let mut c = done();
    c.db.execute(r#"UPDATE items SET content='{"new_kind":1}'"#, [])
        .unwrap();
    assert_eq!(c.err(Call::Open { thread: T }), ErrorCode::Internal);
    let before = i64::MAX;
    assert_eq!(
        c.err(Call::Older { thread: T, before }),
        ErrorCode::Internal
    );
    c.exit();
    c.ok(send(2, A));
    c.exit();
    c.db.execute(r#"UPDATE pending SET state='"new_state"'"#, [])
        .unwrap();
    assert_eq!(c.err(send(3, A)), ErrorCode::Internal);
    assert!(c.active.is_empty());
    assert!(matches!(c.ok(Call::Watch), Reply::Shell(_)));
}

#[test]
fn a_change_of_pictures_alone_replaces_the_draft_in_other_windows() {
    let mut c = empty();
    let place = Place::NewIn(P);
    let first = Prompt {
        pictures: vec![picture(2)],
        ..Prompt::default()
    };
    let second = Prompt {
        pictures: vec![picture(3), picture(1)],
        ..Prompt::default()
    };
    let save = |was: &Prompt, prompt: &Prompt| Call::SaveDraft {
        place,
        was: was.clone(),
        prompt: prompt.clone().into(),
    };
    let blank = Prompt::default();
    assert_eq!(c.ok(save(&blank, &first)), Reply::Done);
    let mut c = Core::new(c.db, "again".into(), 3).unwrap();
    for client in [1, 2] {
        c.apply(Input::Hello(client, PROTO));
        c.apply(Input::Call(Token(client, 1), Call::Watch));
    }
    assert_eq!(
        c.ok(Call::Draft { place }),
        Reply::Draft(first.clone().into())
    );
    let out = c.call_as(2, save(&first, &second));
    assert!(matches!(&out[..], [Out::Send(to, msg), _]
        if to == &[2] && **msg == ServerMsg::Draft {place, prompt: second.clone().into()}));
    assert_eq!(reply(out, 2), Ok(Reply::Done));
    let stale = c.apply(Input::Call(Token(2, 3), save(&first, &blank)));
    assert_eq!(stale.len(), 1);
    assert_eq!(reply(stale, 3), Ok(Reply::Draft(second.clone().into())));
    let spaces = Prompt::from("  ");
    assert_eq!(c.ok(save(&second, &spaces)), Reply::Done);
    assert_eq!(
        c.ok(Call::Draft { place }),
        Reply::Draft(spaces.clone().into())
    );
    assert_eq!(c.ok(save(&spaces, &blank)), Reply::Done);
    assert_eq!(
        c.db.query_row("SELECT count(*) FROM drafts", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn the_place_of_a_new_thread_stays_with_its_draft() {
    let mut c = empty();
    let place = Place::NewIn(P);
    let draft = |text: &str, worktree| Draft {
        prompt: text.into(),
        worktree,
    };
    let save = |was: &str, prompt: &Draft| Call::SaveDraft {
        place,
        was: was.into(),
        prompt: prompt.clone(),
    };
    c.ok(save("", &draft("a", Some(true))));
    let mut c = Core::new(c.db, "again".into(), 3).unwrap();
    for client in [1, 2] {
        c.apply(Input::Hello(client, PROTO));
        c.apply(Input::Call(Token(client, 1), Call::Watch));
    }
    let kept = Reply::Draft(draft("a", Some(true)));
    assert_eq!(c.ok(Call::Draft { place }), kept);
    // Without another word, and the window that wrote it does not hear of it.
    let other = draft("a", Some(false));
    let out = c.call_as(2, save("a", &other));
    assert!(matches!(&out[..], [Out::Send(to, msg), _]
        if to == &[2] && **msg == ServerMsg::Draft {place, prompt: other.clone()}));
    assert_eq!(c.ok(Call::Draft { place }), Reply::Draft(other));
    // It goes with the message.
    c.ok(Call::Start {
        request: req(1),
        project: P,
        config: config(A),
        was: "a".into(),
        prompt: "a".into(),
        worktree: false,
        approach: None,
    });
    assert_eq!(c.ok(Call::Draft { place }), Reply::Draft(Draft::default()));
}

#[test]
fn after_a_lost_conversation_the_next_message_starts_a_new_one() {
    let mut c = started();
    c.ev(Event::Session("session".into()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let out = c.ev(Event::TurnEnded(Outcome::Failed(Failure::NoSession)));
    assert_eq!(c.outcome(), Outcome::Failed(Failure::SessionLost));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
    c.exit();
    let out = c.call_as(1, send(2, A));
    assert_eq!(launches(&out)[0].resume, None);
}

#[test]
fn a_thread_keeps_the_conversation_of_each_agent() {
    let mut c = started();
    let other =
        "UPDATE accounts SET engine='other',data=json_set(data,'$.engine','other') WHERE id=2";
    c.db.execute(other, []).unwrap();
    let answer = |c: &mut Core, n, session: &str| {
        let out = c.ev(Event::Session(session.into()));
        // The window says what the next agent knows.
        let live = change(&out).live.clone().unwrap();
        c.ev(begin());
        c.ev(Event::Read(req(n)));
        c.ev(end());
        live.sessions
    };
    assert_eq!(answer(&mut c, 1, "of A"), [A]);
    for (n, account, resume, session) in [
        (2, B, None, "of B"),
        (3, A, Some("of A"), "of A"),
        (4, B, Some("of B"), "of B"),
    ] {
        c.ok(configure(account));
        c.exit();
        let out = c.call_as(1, send(n, account));
        assert_eq!(launches(&out)[0].resume.as_deref(), resume);
        assert_eq!(answer(&mut c, n, session), [B, A]);
    }
    // One of them forgets it, and also the thread that is read again says so.
    c.exit();
    c.call_as(1, send(5, B));
    let out = c.ev(Event::TurnEnded(Outcome::Failed(Failure::NoSession)));
    assert_eq!(change(&out).live.as_ref().unwrap().sessions, [A]);
    assert_eq!(c.outcome(), Outcome::Failed(Failure::SessionLost));
    c.exit();
    c.active.clear();
    assert_eq!(c.current().live.sessions, [A]);
}

#[test]
fn a_thread_of_version_two_goes_on() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../../db/schema.sql"))
        .unwrap();
    db.execute_batch(include_str!("../../db/pictures.sql"))
        .unwrap();
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'claude','/a','{"id":1,"engine":"claude","agent":"Claude","name":"a",
            "home":"/a","present":true,"models":[],"model":null,"effort":null,"limited_until":null}');
        INSERT INTO accounts VALUES(2,'claude','/b','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','p');
        INSERT INTO threads VALUES(1,1,'/p','one',1,NULL,NULL,'claude','of B',2,'"idle"',0,0,0);
        INSERT INTO threads VALUES(2,1,'/p','two',1,NULL,NULL,NULL,NULL,NULL,'"idle"',0,0,0);
        INSERT INTO threads VALUES(3,1,'/p','three',1,NULL,NULL,'claude',NULL,NULL,'"idle"',0,0,0);
    "#,
    )
    .unwrap();
    db::migrate(&mut db, 2, db::VERSION).unwrap();
    let mut c = Core::new(db, "test".into(), 1).unwrap();
    c.apply(Input::Hello(1, PROTO));
    for (id, resume, sessions) in [(1, Some("of B"), &[B][..]), (2, None, &[]), (3, None, &[])] {
        let thread = ThreadId(id);
        assert_eq!(c.snapshot(thread).unwrap().live.sessions, sessions);
        let send = Call::Send {
            by: None,
            thread,
            account: A,
            request: req(id as u128),
            was: Prompt::default(),
            prompt: "m".into(),
        };
        let out = c.call_as(1, send);
        assert_eq!(launches(&out)[0].resume.as_deref(), resume);
    }
}

#[test]
fn a_threads_reported_mode_does_not_change_what_its_account_requests() {
    let mut c = done();
    let mut found = account("one");
    let full = Mode {
        name: "bypass permissions".into(),
        full: true,
    };
    found.mode = Some(full.clone());
    found.modes.push(ModeChoice {
        id: "auto".into(),
        name: "auto".into(),
        does: "asks".into(),
    });
    c.apply(Input::Accounts(vec![found, account("two")]));
    let actual = Mode {
        name: "auto".into(),
        full: false,
    };
    c.ev(Event::Mode(full.clone()));
    assert_eq!(c.current().live.mode, None);
    c.ev(Event::Mode(actual.clone()));
    assert_eq!(c.current().live.mode, Some(actual.clone()));
    c.ev(Event::Mode(full.clone()));
    assert_eq!(c.current().live.mode, None);
    c.ev(Event::Mode(actual));
    assert_eq!(db::account(&c.db, A).unwrap().unwrap().mode, Some(full));
    c.ok(configure(B));
    assert_eq!(c.current().live.mode, None);
}
