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
