use super::*;
use crate::core::interactive::News;

fn interact(place: Place) -> Call {
    Call::Interact {
        place,
        config: config(A),
        worktree: false,
    }
}

fn claude() -> Core {
    with_engine("claude")
}

fn with_engine(engine: &str) -> Core {
    let c = empty();
    c.db.execute(
        "UPDATE accounts SET engine=?1,data=json_set(data,'$.engine',?1) WHERE id=1",
        [engine],
    )
    .unwrap();
    c
}

fn first_in_terminal() -> Call {
    Call::StartInteractive {
        request: req(1),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: Prompt {
            text: "Check the layout".into(),
            pictures: vec![picture(1)],
        },
        worktree: false,
        approach: None,
    }
}

#[test]
fn a_first_prompt_waits_for_the_interactive_record_and_cannot_be_sent_twice() {
    let mut c = claude();
    let out = c.call_as(1, first_in_terminal());
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let prompt = c.current().live.pending[0].prompt.clone();
    assert!(out.iter().any(|o| matches!(o, Out::Interact(T, key, start) if *key == instance && start.first.as_ref() == Some(&prompt))));
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Start(..) | Out::Control(..)))
    );
    assert_eq!(c.row().title, "Check the layout");
    assert_eq!(c.ok(first_in_terminal()), Reply::Thread(T));
    c.apply(Input::Interactive(T, instance, News::Ready));
    assert_eq!(
        c.err(Call::TakeBack {
            thread: T,
            request: req(1)
        }),
        ErrorCode::Busy
    );
    let item = Event::Item {
        key: Key(1),
        parent: None,
        status: Status::Done,
        content: Content::User(prompt.clone()),
        parts: None,
    };
    c.apply(Input::Interactive(
        T,
        instance,
        News::Records(vec![begin(), item, end()]),
    ));
    assert!(c.current().live.pending.is_empty());
    assert_eq!(
        c.current()
            .page
            .items
            .iter()
            .filter(|i| matches!(&i.content, Content::User(p) if p == &prompt))
            .count(),
        1
    );
    let retry = c.call_as(2, first_in_terminal());
    assert!(
        !retry
            .iter()
            .any(|o| matches!(o, Out::Interact(..) | Out::Start(..)))
    );
    assert_eq!(reply(retry, 2).unwrap(), Reply::Thread(T));
}

#[test]
fn hybrid_followups_wait_for_the_cli_across_turns_and_reload_without_a_second_send() {
    let mut c = with_engine("codex");
    c.ok(first_in_terminal());
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    let user = |key, prompt| Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content: Content::User(prompt),
        parts: None,
    };
    let first = c.current().live.pending[0].prompt.clone();
    c.apply(news(News::Ready));
    c.apply(news(News::Records(vec![begin(), user(1, first)])));
    for text in ["also check this", "one more"] {
        let out = c.apply(news(News::Submitted(1, text.into())));
        assert!(
            !out.iter()
                .any(|o| matches!(o, Out::Start(..) | Out::Interact(..) | Out::Control(..)))
        );
    }
    let pending = c.current().live.pending;
    assert_eq!(pending.len(), 2);
    c.make_way("/next".into());
    c.apply(news(News::Left));
    let data = serde_json::to_vec(&c.kept().unwrap().1).unwrap();
    let kept = serde_json::from_slice(&data).unwrap();
    let mut c = Core::take_over(c.db, "/next".into(), c.now, kept).unwrap();
    c.apply(news(News::Records(vec![end()])));
    assert_eq!(c.current().live.pending, pending);
    assert_eq!(c.current().live.activity, Activity::Resting);
    assert!(c.active[&T].turn.is_none());
    for (i, p) in pending.iter().enumerate() {
        c.apply(news(News::Records(vec![
            begin(),
            user(2 + i as u64, p.prompt.clone()),
            end(),
        ])));
        let t = c.current();
        assert_eq!(t.live.pending, pending[i + 1..]);
        assert_eq!(
            t.page
                .items
                .iter()
                .filter(
                    |item| matches!(&item.content, Content::User(prompt) if prompt == &p.prompt)
                )
                .count(),
            1
        );
    }
}

#[test]
fn a_cancelled_hybrid_followup_does_not_hold_the_composer_or_get_sent_again() {
    let mut c = with_engine("codex");
    c.ok(first_in_terminal());
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    let check = |c: &mut Core| {
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        c.apply(news(News::CheckQueue(tx)));
        rx.try_recv().unwrap()
    };
    let user = |key, prompt| Event::Item {
        key: Key(key),
        parent: None,
        status: Status::Done,
        content: Content::User(prompt),
        parts: None,
    };
    let first = c.current().live.pending[0].prompt.clone();
    c.apply(news(News::Ready));
    c.apply(news(News::Records(vec![begin(), user(1, first.clone())])));
    c.apply(news(News::Submitted(1, first.clone())));
    assert_eq!(check(&mut c), 0);
    c.apply(news(News::Records(vec![end()])));
    assert_eq!(c.current().live.activity, Activity::Resting);
    c.apply(news(News::Records(vec![
        begin(),
        user(2, "different".into()),
    ])));
    c.apply(news(News::Submitted(1, "queued now".into())));
    assert_eq!(check(&mut c), 1);
    let pending = c.current().live.pending;
    assert_eq!(pending[0].state, PendingState::Unsure);
    assert_eq!(pending[1].state, PendingState::Waiting);
    c.apply(news(News::Records(vec![user(3, first), end()])));
    assert_eq!(c.current().live.pending, pending[1..]);
    assert_eq!(check(&mut c), 1);
    assert_eq!(
        c.ok(Call::TakeBack {
            thread: T,
            request: pending[1].request
        }),
        Reply::Done
    );
    assert!(c.current().live.pending.is_empty());
}

#[test]
fn finishing_without_a_matching_record_never_retries_the_first_message() {
    let mut c = claude();
    c.ok(first_in_terminal());
    let instance = c.active[&T].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(T, instance, News::Ready));
    c.apply(Input::Interactive(
        T,
        instance,
        News::Records(vec![begin(), end()]),
    ));
    assert_eq!(c.current().live.pending[0].state, PendingState::Unsure);
    assert_eq!(c.current().live.activity, Activity::Resting);
    assert!(c.active[&T].turn.is_none());
    assert_eq!(c.ok(first_in_terminal()), Reply::Thread(T));
}

#[test]
fn an_unconfirmed_antigravity_paste_keeps_the_picture_until_take_back_or_a_late_record() {
    for recorded in [false, true] {
        let mut c = with_engine("antigravity");
        c.ok(first_in_terminal());
        let instance = c.active[&T].live.interactive.unwrap().instance;
        let news = |event| Input::Interactive(T, instance, event);
        c.apply(news(News::Ready));
        let prompt = c.current().live.pending[0].prompt.clone();
        c.make_way("/next".into());
        c.apply(news(News::Left));
        let kept = c.kept().unwrap().1;
        let mut c = Core::take_over(c.db, "/next".into(), c.now, kept).unwrap();
        c.apply(Input::Hello(1, PROTO));
        let out = c.apply(news(News::FirstUnconfirmed));
        assert!(
            !out.iter()
                .any(|o| matches!(o, Out::Interact(..) | Out::Start(..) | Out::Control(..)))
        );
        let live = c.current().live;
        assert_eq!(live.pending[0].state, PendingState::Unsure);
        assert_eq!(live.pending[0].prompt, prompt);
        assert_eq!(live.activity, Activity::Resting);
        assert_eq!(live.interactive.unwrap().instance, instance);
        if recorded {
            let item = Event::Item {
                key: Key(1),
                parent: None,
                status: Status::Done,
                content: Content::User(prompt.clone()),
                parts: None,
            };
            c.apply(news(News::Records(vec![begin(), item, end()])));
            assert_eq!(
                c.current()
                    .page
                    .items
                    .iter()
                    .filter(|i| matches!(&i.content, Content::User(p) if p == &prompt))
                    .count(),
                1
            );
        } else {
            c.ok(Call::TakeBack {
                thread: T,
                request: req(1),
            });
        }
        assert!(c.current().live.pending.is_empty());
    }
}

#[test]
fn a_failed_first_paste_can_be_taken_back_without_leaving_hybrid() {
    let mut c = claude();
    c.ok(first_in_terminal());
    let instance = c.active[&T].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(T, instance, News::Ready));
    c.apply(Input::Interactive(
        T,
        instance,
        News::FirstFailed("Not ready".into()),
    ));
    assert_eq!(c.current().live.pending[0].state, PendingState::NotSent);
    assert_eq!(c.current().live.activity, Activity::Resting);
    c.ok(Call::TakeBack {
        thread: T,
        request: req(1),
    });
    assert!(c.current().live.pending.is_empty());
    assert_eq!(c.err(first_in_terminal()), ErrorCode::Gone);
}

#[test]
fn a_codex_terminal_can_list_its_skills_without_opening_another_thread() {
    let ask = Call::Commands {
        account: A,
        place: Place::Thread(T),
    };
    let mut c = with_engine("codex");
    c.ok(interact(Place::NewIn(P)));
    let out = c.call_as(1, ask.clone());
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Commands(_, a, _) if a.id == A))
    );
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Start(..) | Out::Interact(..) | Out::Control(..)))
    );
    let mut c = claude();
    c.ok(interact(Place::NewIn(P)));
    assert_eq!(c.err(ask), ErrorCode::Busy);
}

#[test]
fn terminal_dialogs_need_attention_but_have_no_native_answer() {
    use terminal::PromptKind::*;
    let mut c = with_engine("codex");
    c.ok(interact(Place::NewIn(P)));
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    c.apply(news(News::Ready));
    for (prompt, state) in [(Permission, State::Approval), (Question, State::Question)] {
        c.apply(news(News::Prompt(Some(prompt))));
        assert_eq!(c.row().state, state);
        assert!(c.active[&T].working());
        assert!(c.current().live.asks.is_empty());
        c.apply(Input::Interactive(T, req(99), News::Prompt(None)));
        assert_eq!(c.row().state, state);
    }
    c.apply(news(News::Prompt(None)));
    assert!(!c.active[&T].working());
    assert_eq!(c.row().state, State::Idle);
}

#[test]
fn recorded_antigravity_terminals_reconnect_only_to_the_same_saved_session() {
    let mut c = with_engine("antigravity");
    c.ok(interact(Place::NewIn(P)));
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    c.apply(news(News::Ready));
    c.apply(news(News::Records(vec![
        Event::Session(req(42).to_string()),
        begin(),
        text(1, "before", Status::Done),
        end(),
    ])));
    c.apply(news(News::Detached));
    c.make_way("/next".into());
    c.apply(news(News::Left));
    let kept = c.kept().unwrap().1;
    let mut c = Core::take_over(c.db, "/next".into(), c.now, kept).unwrap();
    for (session, accepted) in [(req(43), false), (req(42), true)] {
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        c.apply(news(News::Reconnect(session.to_string(), tx)));
        assert_eq!(rx.try_recv().is_ok(), accepted);
        assert_eq!(c.current().live.interactive.unwrap().detached, !accepted);
    }
    c.apply(news(News::Records(vec![
        begin(),
        text(2, "after", Status::Done),
        end(),
    ])));
    let t = c.current();
    let answers: Vec<_> = t
        .page
        .items
        .iter()
        .filter_map(|item| match &item.content {
            Content::Text(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(answers, ["before", "after"]);
    assert_eq!(t.live.interactive.unwrap().instance, instance);
}

#[test]
fn recovering_an_empty_antigravity_terminal_leaves_the_first_prompt_for_the_user() {
    let mut c = with_engine("antigravity");
    c.ok(first_in_terminal());
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    c.apply(news(News::Ready));
    c.apply(news(News::Detached));
    let pending = c.current().live.pending;
    assert_eq!(pending[0].state, PendingState::NotSent);
    let out = c.apply(news(News::RecoveredStart));
    let live = c.current().live;
    assert!(!live.interactive.unwrap().detached);
    assert_eq!(live.pending, pending);
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Interact(..) | Out::Start(..) | Out::Control(..)))
    );
    c.ok(Call::TakeBack {
        thread: T,
        request: req(1),
    });
    assert!(c.current().live.pending.is_empty());
    c.apply(news(News::Records(vec![Event::Session(
        req(42).to_string(),
    )])));
    c.apply(news(News::Detached));
    c.apply(news(News::RecoveredStart));
    assert!(c.current().live.interactive.unwrap().detached);
}

#[test]
fn starting_with_a_prompt_checks_terminal_access_before_creating_a_thread() {
    let mut c = claude();
    c.clients.entry(2).or_default().phone = Some(PhoneId(2));
    assert_eq!(
        reply(c.apply(Input::Call(Token(2, 5), first_in_terminal())), 5)
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    c.ok(Call::Switch {
        feature: Feature::Terminal,
        on: false,
        stop: false,
    });
    assert_eq!(c.err(first_in_terminal()), ErrorCode::Denied);
    assert!(db::thread(&c.db, T).unwrap().is_none());
}

#[test]
fn a_terminal_requires_the_account_that_saved_the_session() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Session(req(123).to_string()));
    c.ev(end());
    c.db.execute("UPDATE sessions SET account=2", []).unwrap();
    assert_eq!(c.err(interact(Place::Thread(T))), ErrorCode::Busy);
    assert!(c.active[&T].live.interactive.is_none());
}

#[test]
fn an_agent_prompt_requires_two_open_threads_in_one_project_until_commit() {
    let mut c = with_engine("codex");
    c.ok(interact(Place::NewIn(P)));
    let instance = c.current().live.interactive.unwrap().instance;
    c.apply(Input::Interactive(T, instance, News::Ready));
    c.apply(Input::Interactive(
        T,
        instance,
        News::Records(vec![Event::Session(req(42).to_string())]),
    ));
    let Reply::Thread(source) = c.ok(interact(Place::NewIn(P))) else {
        panic!()
    };
    let prompt = |by| Call::Send {
        by: Some(by),
        thread: T,
        account: A,
        request: req(9),
        was: Prompt::default(),
        prompt: "hello".into(),
    };
    assert_eq!(c.err(prompt(T)), ErrorCode::Denied);
    assert_eq!(c.err(prompt(ThreadId(999))), ErrorCode::Denied);
    c.apply(Input::Project(Token(1, 3), Ok(("/q".into(), "q".into()))));
    let Reply::Thread(other) = c.ok(interact(Place::NewIn(ProjectId(2)))) else {
        panic!()
    };
    assert_eq!(c.err(prompt(other)), ErrorCode::Denied);
    c.clients.entry(2).or_default().phone = Some(PhoneId(2));
    let spoof = c.apply(Input::Call(Token(2, 8), prompt(source)));
    assert_eq!(reply(spoof, 8).unwrap_err().code, ErrorCode::Denied);
    let key = c.active[&source].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(source, key, News::Ended(None)));
    c.ok(Call::CloseThread {
        thread: source,
        stop: false,
    });
    assert_eq!(c.err(prompt(source)), ErrorCode::Denied);
    c.ok(Call::ReopenThread { thread: source });
    let dialog = |p| Input::Interactive(T, instance, News::Prompt(p));
    c.apply(dialog(Some(terminal::PromptKind::Permission)));
    assert_eq!(c.err(prompt(source)), ErrorCode::Busy);
    c.apply(dialog(None));
    let mut out = c.call_as(9, prompt(source)).into_iter();
    let (token, call) = out
        .find_map(|o| match o {
            Out::ForwardedMessage(key, token, _, call) if key == instance => Some((token, call)),
            _ => None,
        })
        .unwrap();
    c.ok(Call::Switch {
        feature: Feature::Agents,
        on: false,
        stop: false,
    });
    let (commit, _) = oneshot::channel();
    let out = c.apply(Input::ForwardedMessage(token, call, instance, Ok(commit)));
    assert!(!out.iter().any(|o| matches!(o, Out::Room(_))));
    assert_eq!(reply(out, 9).unwrap_err().code, ErrorCode::Denied);
    assert!(c.current().live.pending.is_empty());
}

#[test]
fn a_phone_paste_requires_the_same_live_terminal_and_a_new_request_at_commit() {
    let mut c = with_engine("codex");
    c.ok(interact(Place::NewIn(P)));
    c.clients.entry(2).or_default().phone = Some(PhoneId(2));
    let token = Token(2, 8);
    let instance = c.current().live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    c.apply(news(News::Ready));
    let phone = |account| Input::Call(token, send(8, account));
    assert_eq!(
        reply(c.apply(phone(A)), 8).unwrap_err().code,
        ErrorCode::Busy
    );
    c.apply(news(News::Records(vec![Event::Session(
        req(42).to_string(),
    )])));
    assert_eq!(
        reply(c.apply(phone(B)), 8).unwrap_err().code,
        ErrorCode::OtherAccount
    );
    let prepare = |c: &mut Core| {
        let mut out = c.apply(phone(A)).into_iter();
        out.find_map(|o| match o {
            Out::ForwardedMessage(key, by, prompt, call) => {
                assert_eq!((key, by, prompt.text.as_str()), (instance, token, "m8"));
                Some(call)
            }
            _ => None,
        })
        .unwrap()
    };
    let finish = |c: &mut Core, call, key| {
        let (commit, _) = oneshot::channel();
        let out = c.apply(Input::ForwardedMessage(token, call, key, Ok(commit)));
        let pasted = out.iter().any(|o| matches!(o, Out::Room(_)));
        (pasted, reply(out, 8).map_err(|e| e.code))
    };
    let stale = prepare(&mut c);
    assert_eq!(
        finish(&mut c, stale, req(999)),
        (false, Err(ErrorCode::Gone))
    );
    let late = prepare(&mut c);
    c.apply(news(News::Prompt(Some(terminal::PromptKind::Permission))));
    assert_eq!(
        finish(&mut c, late, instance),
        (false, Err(ErrorCode::Busy))
    );
    assert!(c.current().live.pending.is_empty());
    c.apply(news(News::Prompt(None)));
    let first = prepare(&mut c);
    let retry = prepare(&mut c);
    assert_eq!(finish(&mut c, first, instance), (true, Ok(Reply::Done)));
    assert_eq!(finish(&mut c, retry, instance), (false, Ok(Reply::Done)));
    assert_eq!(c.current().live.pending.len(), 1);
    assert!(c.current().page.turns.is_empty());
    let (tx, mut rx) = oneshot::channel();
    c.apply(news(News::CheckQueue(tx)));
    assert_eq!(rx.try_recv().unwrap(), 1);
    assert_eq!(c.current().live.pending[0].state, PendingState::Unsure);
    c.apply(news(News::Detached));
    let another = Input::Call(token, send(9, A));
    assert_eq!(
        reply(c.apply(another), 8).unwrap_err().code,
        ErrorCode::Busy
    );
}

#[test]
fn a_handoff_excludes_all_senders_even_while_native_is_retiring() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let id = req(123).to_string();
    c.ev(Event::Session(id.clone()));
    let handoff = interact(Place::Thread(T));
    assert_eq!(c.err(handoff.clone()), ErrorCode::Busy);
    c.ev(end());
    let out = c.call_as(1, handoff.clone());
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Control(T, Control::Retire { interrupt: false })))
    );
    assert!(!out.iter().any(|o| matches!(o, Out::Interact(..))));
    let instance = c.active[&T].live.interactive.unwrap().instance;
    assert_eq!(c.err(send(2, A)), ErrorCode::Busy);
    c.clients.entry(2).or_default().phone = Some(PhoneId(2));
    for (call, code) in [
        (send(3, A), ErrorCode::Busy),
        (handoff.clone(), ErrorCode::Denied),
        (
            Call::AgentTerminal {
                instance,
                call: bc_proto::terminal::Call::Next,
            },
            ErrorCode::Denied,
        ),
    ] {
        assert_eq!(
            reply(c.apply(Input::Call(Token(2, 9), call)), 9)
                .unwrap_err()
                .code,
            code
        );
    }
    let out = c.apply(Input::Exit(T, crashed()));
    assert!(out.iter().any(|o| matches!(o, Out::Interact(T, key, start) if *key==instance && start.resume.as_ref()==Some(&id))));
    c.apply(Input::Interactive(T, instance, News::Ready));
    for call in [
        handoff,
        configure(B),
        stop(true),
        send(4, A),
        Call::RemoveWorktree { thread: T },
        Call::Answer {
            thread: T,
            ask: AskId(1),
            answer: Answer::Allow,
        },
    ] {
        assert_eq!(c.err(call), ErrorCode::Busy);
    }
    for stop in [false, true] {
        let off = Call::Switch {
            feature: Feature::Terminal,
            on: false,
            stop,
        };
        assert_eq!(
            reply(c.apply(Input::Call(Token(2, 10), off.clone())), 10)
                .unwrap_err()
                .code,
            ErrorCode::Denied
        );
        assert_eq!(c.err(off), ErrorCode::Denied);
    }
    c.apply(Input::Interactive(T, req(777), News::Ended(None)));
    assert!(c.active[&T].live.interactive.is_some());
    c.apply(Input::Interactive(
        T,
        instance,
        News::Records(vec![asked("question")]),
    ));
    assert!(c.active[&T].live.asks.is_empty());
    c.apply(Input::Interactive(T, instance, News::Ended(None)));
    let out = c.call_as(10, send(5, A));
    assert!(
        out.iter()
            .any(|o| matches!(o, Out::Start(T, start) if start.resume.as_ref()==Some(&id)))
    );
    assert_eq!(
        out.iter()
            .filter(|o| matches!(o, Out::Control(T, Control::Message { .. })))
            .count(),
        1
    );
}

#[test]
fn closing_before_the_terminal_starts_checks_the_shell_and_cancels_the_launch() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(Event::Session(req(123).to_string()));
    c.ev(end());
    c.ok(interact(Place::Thread(T)));
    assert!(!c.active[&T].live.interactive.unwrap().ready);
    c.shells.insert(T);
    assert_eq!(c.err(close(false)), ErrorCode::Busy);
    c.ok(close(true));
    let out = c.apply(Input::Exit(T, crashed()));
    assert!(!out.iter().any(|o| matches!(o, Out::Interact(..))));
    assert!(c.row().closed.is_some());
    assert!(c.current().live.interactive.is_none());
}

#[test]
fn stopping_a_terminal_needs_confirmation_for_this_instance_and_client() {
    let mut c = claude();
    c.ok(interact(Place::NewIn(P)));
    let instance = c.active[&T].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(T, instance, News::Ready));
    let ask =
        |c: &mut Core, client, stop, force| {
            let out = c.apply(Input::Call(Token(client, 3), close(stop)));
            assert!(out.iter().any(
                |o| matches!(o,Out::CloseAgent(key,forced) if *key==instance && *forced==force)
            ));
            assert!(c.row().closed.is_none());
        };
    ask(&mut c, 1, false, false);
    let out = c.apply(Input::Interactive(T, instance, News::ConfirmClose));
    assert_eq!(reply(out, 3).unwrap_err().code, ErrorCode::Busy);
    c.apply(Input::Hello(2, PROTO));
    c.clients.entry(2).or_default().phone = Some(PhoneId(2));
    ask(&mut c, 2, true, false);
    let out = c.apply(Input::Interactive(T, instance, News::ConfirmClose));
    assert_eq!(reply(out, 3).unwrap_err().code, ErrorCode::Busy);
    ask(&mut c, 1, true, true);
    c.apply(Input::Interactive(T, req(876), News::Ended(None)));
    assert!(c.row().closed.is_none());
    let out = c.apply(Input::Interactive(T, instance, News::Ended(None)));
    assert_eq!(reply(out, 3), Ok(Reply::Done));
    assert!(c.row().closed.is_some());
    assert!(c.current().live.interactive.is_none());
}

#[test]
fn a_new_terminal_needs_a_chosen_account_and_no_native_prompt() {
    let call = interact(Place::NewIn(P));
    let mut unused = empty();
    unused
        .db
        .execute(
            "UPDATE accounts SET data=json_set(data, '$.used', json('false')) WHERE id=1",
            [],
        )
        .unwrap();
    assert_eq!(unused.err(call.clone()), ErrorCode::NotFound);
    let mut c = claude();
    let off = Call::Switch {
        feature: Feature::Terminal,
        on: false,
        stop: false,
    };
    c.ok(off);
    assert_eq!(c.err(call.clone()), ErrorCode::Denied);
    let mut c = claude();
    let out = c.call_as(1, call);
    assert!(
        !out.iter()
            .any(|o| matches!(o, Out::Start(..) | Out::Control(..) | Out::Brief(..)))
    );
    let owner = c.active[&T].live.interactive.unwrap();
    assert!(c.active[&T].live.pending.is_empty());
    c.apply(Input::Interactive(
        T,
        owner.instance,
        News::Ended(Some("Missing executable".into())),
    ));
    let t = c.snapshot(T).unwrap();
    assert!(t.live.interactive.is_none());
    assert!(t.page.turns.is_empty());
    assert!(matches!(
        &t.page.items[0].content,
        Content::Notice(Notice::Said { warning: true, .. })
    ));
    assert_eq!(c.ok(send(2, A)), Reply::Done);
}

#[test]
fn a_placeholder_takes_the_first_prompt_unless_manually_named() {
    for manual in [false, true] {
        let mut c = claude();
        c.ok(interact(Place::NewIn(P)));
        let owner = c.active[&T].live.interactive.unwrap();
        if manual {
            c.ok(Call::Rename {
                thread: T,
                title: "Claude Code".into(),
            });
        }
        for (n, prompt) in [(1, "First message"), (2, "Second message")] {
            let item = Event::Item {
                key: Key(n),
                parent: None,
                status: Status::Done,
                content: Content::User(prompt.into()),
                parts: None,
            };
            let out = c.apply(Input::Interactive(
                T,
                owner.instance,
                News::Records(vec![begin(), item, end()]),
            ));
            assert!(!out.iter().any(|o| matches!(o, Out::Brief(..))));
            assert_eq!(
                c.active[&T].row.title,
                if manual {
                    "Claude Code"
                } else {
                    "First message"
                }
            );
        }
    }
}

#[test]
fn a_stale_interactive_request_cannot_create_a_disabled_worktree() {
    let mut c = claude();
    c.ok(Call::Switch {
        feature: Feature::Worktree,
        on: false,
        stop: false,
    });
    let call = Call::Interact {
        place: Place::NewIn(P),
        config: config(A),
        worktree: true,
    };
    assert_eq!(c.err(call), ErrorCode::Denied);
    assert!(c.starting.is_empty());
}

#[test]
fn session_metadata_is_not_a_message_and_background_work_keeps_the_terminal() {
    let mut c = claude();
    c.ok(interact(Place::NewIn(P)));
    let instance = c.active[&T].live.interactive.unwrap().instance;
    let news = |event| Input::Interactive(T, instance, event);
    let records = |events| news(News::Records(events));
    let allowed = |c: &mut Core| {
        let (tx, mut answer) = tokio::sync::oneshot::channel();
        c.apply(news(News::CanReturn(None, tx)));
        answer.try_recv().unwrap()
    };
    c.apply(news(News::Ready));
    c.apply(records(vec![Event::Session(req(42).to_string())]));
    assert!(!c.active[&T].live.interactive.unwrap().recorded);
    c.apply(records(vec![
        begin(),
        text(1, "started", Status::Done),
        Event::Background(vec!["test suite".into()]),
        end(),
    ]));
    assert!(c.active[&T].live.interactive.unwrap().recorded);
    assert_eq!(allowed(&mut c).unwrap_err().code, ErrorCode::Busy);
    c.apply(records(vec![Event::Background(vec![])]));
    assert!(allowed(&mut c).is_ok());
}

#[test]
fn a_terminal_cannot_import_another_threads_turns() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let session = req(88).to_string();
    c.ev(Event::Session(session.clone()));
    c.ev(end());
    let Reply::Thread(other) = c.ok(interact(Place::NewIn(P))) else {
        panic!()
    };
    let instance = c.active[&other].live.interactive.unwrap().instance;
    c.apply(Input::Interactive(other, instance, News::Ready));
    for records in [
        vec![
            Event::Session(session),
            begin(),
            text(1, "private", Status::Done),
        ],
        vec![text(2, "still private", Status::Done), end()],
    ] {
        c.apply(Input::Interactive(other, instance, News::Records(records)));
    }
    let t = c.snapshot(other).unwrap();
    assert!(t.page.turns.is_empty());
    assert!(t.live.interactive.unwrap().detached);
    assert!(t.live.sessions.is_empty());
    assert_eq!(t.page.items.len(), 1);
    assert!(matches!(&t.page.items[0].content, Content::Notice(_)));
}

#[test]
fn a_detached_terminal_blocks_sends_to_the_session_it_now_owns() {
    let mut c = claude();
    c.ok(start());
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    let session = req(88).to_string();
    c.ev(Event::Session(session.clone()));
    c.ev(end());
    let Reply::Thread(other) = c.ok(interact(Place::NewIn(P))) else {
        panic!()
    };
    let instance = c.active[&other].live.interactive.unwrap().instance;
    let claim = |home: &str| {
        News::Switched(Some(interactive::Claim {
            session: session.clone(),
            homes: vec![home.into()],
        }))
    };
    c.apply(Input::Interactive(other, instance, claim("/one")));
    c.apply(Input::Interactive(other, instance, News::Detached));
    assert_eq!(c.err(send(2, A)), ErrorCode::Busy);
    assert!(c.current().live.pending.is_empty());
    c.exit();
    assert_eq!(c.err(interact(Place::Thread(T))), ErrorCode::Busy);
    assert_eq!(c.err(send(2, A)), ErrorCode::Busy);
    c.apply(Input::Interactive(other, instance, claim("/unrelated")));
    assert!(!c.claimed(T).unwrap());
    c.apply(Input::Interactive(other, instance, claim("/one")));
    c.apply(Input::Interactive(other, instance, News::Switched(None)));
    assert!(!c.claimed(T).unwrap());
    c.apply(Input::Interactive(other, instance, claim("/one")));
    c.apply(Input::Interactive(other, instance, News::Ended(None)));
    assert_eq!(c.ok(send(2, A)), Reply::Done);
}

#[test]
fn the_delegated_card_finishes_while_the_terminal_stays_open() {
    let mut c = claude();
    c.ok(start());
    let Reply::Thread(child) = c.ok(Call::StartFor {
        request: req(2),
        by: T,
        config: config(A),
        prompt: "check".into(),
    }) else {
        panic!()
    };
    for event in [
        begin(),
        Event::Read(req(2)),
        Event::Session(req(12).to_string()),
        end(),
    ] {
        c.apply(Input::Agent(child, event));
    }
    c.ok(interact(Place::Thread(child)));
    c.apply(Input::Exit(child, crashed()));
    let instance = c.active[&child].live.interactive.unwrap().instance;
    let card = |c: &Core| db::delegated_item(&c.db, T, child).unwrap().unwrap().status;
    c.apply(Input::Interactive(
        child,
        instance,
        News::Records(vec![begin()]),
    ));
    assert_eq!(card(&c), Status::Running);
    c.apply(Input::Interactive(
        child,
        instance,
        News::Records(vec![end()]),
    ));
    assert_eq!(card(&c), Status::Done);
    c.apply(Input::Interactive(child, instance, News::Ended(None)));
    assert_eq!(card(&c), Status::Done);
}
