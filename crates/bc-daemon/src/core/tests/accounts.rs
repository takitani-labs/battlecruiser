use super::*;

fn choose(accounts: &[(AccountId, bool)], search: bool) -> Call {
    Call::Choose {
        accounts: accounts.to_vec(),
        search,
    }
}

fn watch(c: &mut Core) -> Shell {
    let Reply::Shell(shell) = c.ok(Call::Watch) else {
        panic!()
    };
    shell
}

#[test]
fn discovery_alone_allows_no_start_or_search() {
    let mut c = fresh();
    let shell = watch(&mut c);
    assert_eq!(shell.search, None);
    assert_eq!(shell.accounts.len(), 2);
    assert!(
        shell
            .accounts
            .iter()
            .all(|a| a.used.is_none() && !a.in_use())
    );
    let out = c.call_as(2, Call::Recent);
    assert!(!out.iter().any(|o| matches!(o, Out::Recent(..))));
    assert_eq!(reply(out, 2), Ok(Reply::Recent(vec![])));
    for a in [A, B] {
        let mut call = start();
        if let Call::Start { config, .. } = &mut call {
            config.account = a;
        }
        let out = c.call_as(1, call);
        assert!(launches(&out).is_empty());
        let error = reply(out, 1).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(
            error.message,
            "This account is not in use. Choose it under Accounts first."
        );
    }
    assert!(watch(&mut c).threads.is_empty());
    assert_eq!(c.ok(choose(&[(A, true)], false)), Reply::Done);
    assert_eq!(c.ok(start()), Reply::Thread(T));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    let out = c.call_as(1, configure(B));
    assert!(commands(&out).is_empty());
    assert_eq!(
        reply(out, 1).unwrap_err().message,
        "This account is not in use. Choose it under Accounts first."
    );
    assert_eq!(c.row().config, config(A));
    assert_eq!(c.ok(Call::Recent), Reply::Recent(vec![]));
}

#[test]
fn a_choice_is_atomic_and_reaches_every_window_before_the_reply() {
    let mut c = fresh();
    let before = watch(&mut c);
    c.apply(Input::Call(Token(2, 1), Call::Watch));
    let unknown = choose(&[(A, true), (AccountId(99), false)], true);
    let out = c.call_as(2, unknown);
    assert_eq!(out.len(), 1);
    assert_eq!(reply(out, 2).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(watch(&mut c), before);
    let call = choose(&[(B, true)], true);
    let out = c.call_as(3, call.clone());
    let mut changed = before.accounts[1].clone();
    changed.used = Some(true);
    let homes = Homes::from([(changed.engine.clone(), changed.home.clone())]);
    assert_eq!(out.len(), 4);
    for (action, want) in out
        .iter()
        .zip([ServerMsg::Account(changed), ServerMsg::Search(true)])
    {
        let Out::Send(to, msg) = action else { panic!() };
        assert_eq!(to.len(), 2);
        assert!(to.contains(&1) && to.contains(&2));
        assert_eq!(**msg, want);
    }
    assert!(matches!(&out[2], Out::Scan(h) if h == &homes));
    assert_eq!(reply(out, 3), Ok(Reply::Done));
    let out = c.call_as(4, call);
    assert_eq!(out.len(), 2);
    assert_eq!(reply(out, 4), Ok(Reply::Done));
    assert_eq!(watch(&mut c).accounts[0].used, None);
    c.apply(Input::Accounts(vec![account("one")]));
    for call in [Call::Recent, Call::LookForAccounts] {
        let out = c.call_as(5, call);
        assert!(matches!(&out[0], Out::Recent(_, h) | Out::Scan(h) if h == &homes));
    }
}

#[test]
fn a_new_account_waits_and_every_choice_survives_absence() {
    let mut c = fresh();
    c.ok(choose(&[(A, false), (B, true)], true));
    watch(&mut c);
    let all = || vec![account("one"), account("two"), account("three")];
    let out = c.apply(Input::Accounts(all()));
    let [Out::Send(to, msg)] = out.as_slice() else {
        panic!()
    };
    assert_eq!(to, &[1]);
    let ServerMsg::Account(new) = &**msg else {
        panic!()
    };
    assert_eq!(new.used, None);
    let mut call = start();
    if let Call::Start { config, .. } = &mut call {
        config.account = new.id;
    }
    assert_eq!(c.err(call), ErrorCode::NotFound);
    let before = watch(&mut c);
    c.apply(Input::Accounts(vec![]));
    assert!(watch(&mut c).accounts.iter().all(|a| !a.present));
    c.apply(Input::Accounts(all()));
    assert_eq!(watch(&mut c), before);
    assert_eq!(
        before.accounts.iter().map(|a| a.used).collect::<Vec<_>>(),
        [Some(false), Some(true), None]
    );
}

#[test]
fn leaving_an_account_allows_the_current_turn_and_preserves_the_next_draft() {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let out = c.call_as(1, choose(&[(A, false)], false));
    assert!(commands(&out).is_empty());
    assert_eq!(reply(out, 1), Ok(Reply::Done));
    let out = c.call_as(2, send(2, A));
    assert!(matches!(
        commands(&out).as_slice(),
        [Control::Message { .. }]
    ));
    assert_eq!(reply(out, 2), Ok(Reply::Done));
    c.ev(Event::Read(req(2)));
    c.ev(end());
    let place = Place::Thread(T);
    let draft = Draft {
        prompt: "kept".into(),
        ..Default::default()
    };
    c.ok(Call::SaveDraft {
        place,
        was: Prompt::default(),
        prompt: draft.clone(),
    });
    let mut call = send(3, A);
    if let Call::Send { was, .. } = &mut call {
        *was = draft.prompt.clone();
    }
    let out = c.call_as(3, call);
    assert!(commands(&out).is_empty() && launches(&out).is_empty());
    let error = reply(out, 3).unwrap_err();
    assert_eq!(error.code, ErrorCode::NotFound);
    assert_eq!(
        error.message,
        "The account of this thread is not in use any more. Choose another one in the window."
    );
    assert_eq!(c.ok(Call::Draft { place }), Reply::Draft(draft));
    assert_eq!(c.err(configure(A)), ErrorCode::NotFound);
    c.ok(choose(&[(A, true)], false));
    c.apply(Input::Accounts(vec![account("two")]));
    assert_eq!(c.ok(send(3, A)), Reply::Done);
}

#[test]
fn only_an_account_in_use_whose_agent_can_do_it_is_signed_in_to() {
    let mut c = fresh();
    let sign_in = |account| Call::SignIn { account };
    assert_eq!(c.err(sign_in(A)), ErrorCode::NotFound);
    c.ok(choose(&[(A, true), (B, true)], false));
    let out = c.call_as(1, sign_in(A));
    assert!(matches!(&out[..], [Out::SignIn(Token(1, 1), a)] if a.id == A));
    // Its credentials are gone until it is done, and somebody looked for accounts in between.
    let mut found = watch(&mut c).accounts;
    c.apply(Input::Accounts(found[1..].to_vec()));
    assert!(!watch(&mut c).accounts[0].in_use());
    let out = c.call_as(2, sign_in(A));
    assert!(matches!(&out[..], [Out::SignIn(..)]));
    let gone = c.apply(Input::SignedIn(Token(1, 1), Err(error(ErrorCode::Gone))));
    assert!(!gone.iter().any(|out| matches!(out, Out::Scan(_))));
    assert_eq!(reply(gone, 1).unwrap_err().code, ErrorCode::Gone);
    let done = c.apply(Input::SignedIn(Token(1, 2), Ok(Reply::Done)));
    assert!(
        done.iter()
            .any(|out| matches!(out, Out::Scan(homes) if homes.len() == 2))
    );
    assert_eq!(reply(done, 2), Ok(Reply::Done));
    found[0].signs_in = false;
    c.apply(Input::Accounts(found));
    assert_eq!(c.err(sign_in(A)), ErrorCode::NotFound);
    assert_eq!(c.err(sign_in(AccountId(9))), ErrorCode::NotFound);
}

fn models() -> Vec<Model> {
    [("a", "low"), ("b", "medium")]
        .map(|(id, effort)| Model {
            id: id.into(),
            name: id.into(),
            efforts: ["low", "medium", "high"].map(String::from).into(),
            effort: Some(effort.into()),
            efforts_later: false,
            ultracode: false,
        })
        .into()
}

fn default_model(model: Option<&str>) -> Call {
    Call::SetDefault {
        account: A,
        choice: DefaultChoice::Model(model.map(str::to_owned)),
    }
}

fn default_effort(model: &str, effort: Option<&str>) -> Call {
    Call::SetDefault {
        account: A,
        choice: DefaultChoice::Effort {
            model: model.into(),
            effort: effort.map(str::to_owned),
        },
    }
}

#[test]
fn defaults_require_an_account_in_use_and_supported_choices() {
    let mut c = fresh();
    let set = default_model(Some("a"));
    assert_eq!(c.err(set.clone()), ErrorCode::NotFound);
    c.ok(choose(&[(A, true)], false));
    assert_eq!(
        c.err(Call::SetDefault {
            account: AccountId(99),
            choice: DefaultChoice::Model(None),
        }),
        ErrorCode::NotFound
    );
    for call in [
        default_model(Some(" \t")),
        default_effort("", Some("low")),
        default_effort("a", Some("\n")),
        default_effort(" ", None),
    ] {
        assert_eq!(c.err(call), ErrorCode::Internal);
    }
    c.ok(default_model(Some("gone")));
    c.ok(default_effort("gone", Some("high")));
    let out = c.call_as(1, start());
    let launch = launches(&out)[0];
    assert_eq!(launch.config.model.as_deref(), Some("gone"));
    assert_eq!(launch.config.effort.as_deref(), Some("high"));
    c.ev(Event::Models(models()));
    let before = watch(&mut c);
    for (call, message) in [
        (
            default_model(Some("other")),
            "This account has no such model.",
        ),
        (
            default_effort("other", Some("low")),
            "This account has no such model.",
        ),
        (
            default_effort("a", Some("max")),
            "This model has no such effort.",
        ),
    ] {
        let error = reply(c.call_as(1, call), 1).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, message);
    }
    assert_eq!(watch(&mut c), before);
    c.ok(default_model(None));
    c.ok(default_effort("gone", None));
    assert_eq!(c.call_as(2, default_effort("gone", None)).len(), 1);
    assert_eq!(watch(&mut c).accounts[0].defaults, Defaults::default());
    c.apply(Input::Accounts(vec![]));
    assert_eq!(c.err(set), ErrorCode::NotFound);
}

#[test]
fn defaults_reach_windows_before_the_reply_and_survive_rediscovery_and_restart()
-> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("state.db");
    let mut c = Core::new(db::open(&path)?, "test".into(), 1)?;
    c.apply(Input::Hello(1, PROTO));
    c.apply(Input::Hello(2, PROTO));
    let scan = || Input::Accounts(vec![account("one")]);
    c.apply(scan());
    c.apply(Input::Project(Token(1, 1), Ok(("/p".into(), "p".into()))));
    c.ok(choose(&[(A, true)], false));
    watch(&mut c);
    c.apply(Input::Call(Token(2, 1), Call::Watch));
    for call in [default_model(Some("b")), default_effort("b", Some("high"))] {
        let out = c.call_as(3, call.clone());
        let [Out::Send(to, msg), Out::Send(..)] = out.as_slice() else {
            panic!()
        };
        assert!(to.contains(&1) && to.contains(&2));
        assert_eq!(**msg, ServerMsg::Account(watch(&mut c).accounts.remove(0)));
        assert_eq!(reply(out, 3), Ok(Reply::Done));
        assert_eq!(c.call_as(4, call).len(), 1);
    }
    let expected = Defaults {
        model: Some("b".into()),
        efforts: [("b".into(), "high".into())].into(),
    };
    c.ok(start());
    c.ev(Event::Models(models()));
    let mut changed = models().remove(1);
    changed.name = "New name".into();
    c.ev(Event::Model(changed.clone()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    c.exit();
    c.ok(choose(&[(A, false)], false));
    c.apply(scan());
    assert_eq!(watch(&mut c).accounts[0].defaults, expected);
    assert_eq!(c.err(default_model(None)), ErrorCode::NotFound);
    c.apply(Input::Accounts(vec![]));
    c.apply(scan());
    c.ok(choose(&[(A, true)], false));
    c.apply(scan());
    drop(c);

    let mut c = Core::new(db::open(&path)?, "next".into(), 100)?;
    c.apply(Input::Hello(1, PROTO));
    c.apply(scan());
    let a = watch(&mut c).accounts.remove(0);
    assert_eq!(a.defaults, expected);
    assert_eq!(a.effective_model(None), Some(&changed));
    let out = c.call_as(5, send(2, A));
    let launch = launches(&out)[0];
    assert_eq!(launch.config.model.as_deref(), Some("b"));
    assert_eq!(launch.config.effort.as_deref(), Some("high"));
    Ok(())
}

#[test]
fn session_defaults_leave_thread_choices_and_vendor_resume_values_alone() {
    let mut c = done();
    c.ev(Event::Models(models()));
    c.ok(default_model(Some("b")));
    c.ok(default_effort("a", Some("medium")));
    c.ok(default_effort("b", Some("high")));
    for (n, model, effort, want_model, want_effort, own) in [
        (2, None, None, Some("b"), Some("high"), "medium"),
        (3, Some("a"), None, Some("a"), Some("medium"), "low"),
        (4, Some("a"), Some("high"), Some("a"), Some("high"), "low"),
        (5, None, Some("low"), Some("b"), Some("low"), "medium"),
        (6, None, None, Some("b"), None, "medium"),
        (7, None, None, None, Some("medium"), "low"),
        (8, None, None, None, None, "low"),
    ] {
        c.exit();
        match n {
            6 => {
                c.ok(default_effort("b", None));
            }
            7 => {
                c.ok(default_model(None));
            }
            8 => {
                c.ok(default_effort("a", None));
            }
            _ => {}
        }
        let chosen = Config {
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            ..config(A)
        };
        c.ok(Call::Configure {
            thread: T,
            config: chosen.clone(),
        });
        let out = c.call_as(1, send(n, A));
        let launch = launches(&out)[0];
        assert_eq!(launch.config.model.as_deref(), want_model);
        assert_eq!(launch.config.effort.as_deref(), want_effort);
        assert_eq!(launch.first_model.as_deref(), Some("a"));
        assert_eq!(launch.own_effort.as_deref(), Some(own));
        assert_eq!(c.row().config, chosen);
        assert_eq!(db::thread(&c.db, T).unwrap().unwrap().config, chosen);
        c.ev(begin());
        c.ev(Event::Read(req(n)));
        c.ev(end());
    }
}

#[test]
fn changing_a_default_retires_only_idle_agents_that_use_it() {
    let set = default_model(Some("b"));
    let high = default_effort("a", Some("high"));
    for (model, effort, change, affected) in [
        (None, None, set.clone(), true),
        (Some("a"), None, set.clone(), false),
        (None, None, high.clone(), true),
        (None, None, default_effort("b", Some("high")), false),
        (Some("a"), None, high.clone(), true),
        (Some("b"), None, high.clone(), false),
        (None, Some("medium"), high.clone(), false),
    ] {
        let mut c = empty();
        let mut call = start();
        let Call::Start { config, .. } = &mut call else {
            panic!()
        };
        config.model = model.map(str::to_owned);
        config.effort = effort.map(str::to_owned);
        c.ok(call);
        c.ev(Event::Models(models()));
        c.ev(begin());
        c.ev(Event::Read(req(1)));
        c.ev(end());
        let out = c.call_as(2, change);
        if affected {
            assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
            assert!(launches(&c.call_as(3, send(2, A))).is_empty());
            assert_eq!(launches(&c.exit()).len(), 1);
        } else {
            assert!(commands(&out).is_empty());
        }
    }
}

#[test]
fn a_changed_default_waits_for_the_turn_questions_and_background_work() {
    for (event, finished) in [
        (None, end()),
        (
            Some(asked("question")),
            Event::AskWithdrawn("question".into()),
        ),
        (
            Some(Event::Background(vec!["job".into()])),
            Event::Background(vec![]),
        ),
    ] {
        let mut c = started();
        c.ev(Event::Models(models()));
        c.ev(begin());
        c.ev(Event::Read(req(1)));
        if let Some(event) = event {
            c.ev(end());
            c.ev(event);
        }
        let before = c.current();
        for change in [default_model(Some("b")), default_effort("b", Some("high"))] {
            assert!(commands(&c.call_as(1, change)).is_empty());
            assert_eq!(c.current(), before);
            assert_eq!(c.active[&T].process, Process::Up);
        }
        let out = c.ev(finished);
        assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
        assert_eq!(c.outcome(), Outcome::Completed);
        assert!(!c.active[&T].retire_when_idle);
        assert!(launches(&c.call_as(2, send(2, A))).is_empty());
        let out = c.exit();
        let launch = launches(&out)[0];
        assert_eq!(launch.config.model.as_deref(), Some("b"));
        assert_eq!(launch.config.effort.as_deref(), Some("high"));
        assert_eq!(c.row().config, config(A));
    }
}

#[test]
fn a_changed_effort_waits_for_queued_messages() {
    let mut c = started();
    c.ev(Event::Models(models()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ok(send(2, A));
    assert!(commands(&c.call_as(1, default_effort("a", Some("high")))).is_empty());
    assert!(commands(&c.ev(end())).is_empty());
    assert_eq!(c.active[&T].waiting().next().unwrap().request, req(2));
    c.ev(begin());
    c.ev(Event::Read(req(2)));
    assert_eq!(
        commands(&c.ev(end())),
        [&Control::Retire { interrupt: false }]
    );
    assert_eq!(c.outcome(), Outcome::Completed);
}

#[test]
fn changing_the_inherited_effort_retires_an_idle_agent_before_models_arrive() {
    let mut c = empty();
    c.ok(default_model(Some("a")));
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    let out = c.call_as(1, default_effort("a", Some("high")));
    assert_eq!(commands(&out), [&Control::Retire { interrupt: false }]);
    c.exit();
    let out = c.call_as(2, send(2, A));
    assert_eq!(launches(&out)[0].config.effort.as_deref(), Some("high"));
}

#[test]
fn the_first_models_effort_does_not_apply_to_a_vendor_alias() {
    let mut c = empty();
    let mut a = account("one");
    a.model = Some("alias".into());
    a.models = models();
    c.apply(Input::Accounts(vec![a]));
    c.ok(default_effort("a", Some("high")));
    let out = c.call_as(1, start());
    let launch = launches(&out)[0];
    assert_eq!(launch.first_model.as_deref(), Some("a"));
    assert_eq!(launch.config.effort, None);
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    assert!(commands(&c.call_as(2, default_effort("a", None))).is_empty());
    assert_eq!(c.active[&T].process, Process::Up);
}
