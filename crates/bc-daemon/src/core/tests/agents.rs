use super::*;

fn beside(n: u128, by: ThreadId, account: AccountId) -> Call {
    Call::StartFor {
        request: req(n),
        by,
        config: config(account),
        prompt: "look here".into(),
    }
}

fn opens(out: &[Out]) -> Option<(&str, &str, Option<&str>, bool)> {
    out.iter().find_map(|o| match o {
        Out::Start(_, s) => Some((&*s.home, &*s.cwd, s.config.mode.as_deref(), s.opens)),
        _ => None,
    })
}

#[test]
fn one_works_beside_the_other_and_opens_none_itself() {
    let mut c = empty();
    let draft = Prompt::from("for my next thread");
    c.ok(Call::SaveDraft {
        place: Place::NewIn(P),
        was: Prompt::default(),
        prompt: draft.clone().into(),
    });
    let out = c.call_as(1, start());
    assert_eq!(opens(&out), Some(("/one", "/p", None, true)));
    let out = c.call_as(1, beside(2, T, B));
    assert_eq!(opens(&out), Some(("/two", "/p", None, false)));
    let Ok(Reply::Thread(other)) = reply(out, 1) else {
        panic!()
    };
    assert_ne!(other, T);
    // The next thread of the person is as if there had been none.
    let project = db::projects(&c.db, Some(P)).unwrap().remove(0);
    assert_eq!(project.config, Some(config(A)));
    let kept = c.ok(Call::Draft {
        place: Place::NewIn(P),
    });
    assert_eq!(kept, Reply::Draft(draft.into()));
    let refused = reply(c.call_as(1, beside(3, other, B)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
    let nobody = reply(c.call_as(1, beside(3, ThreadId(999), B)), 1).unwrap_err();
    assert_eq!(nobody.code, ErrorCode::NotFound);
}

#[test]
fn it_answers_where_it_opened_and_allows_nothing_past_the_mode() {
    let mut c = empty();
    c.ok(start());
    let Reply::Thread(other) = c.ok(beside(2, T, B)) else {
        panic!()
    };
    let ask = |c: &mut Core, key: &str| {
        c.apply(Input::Agent(other, begin()));
        c.apply(Input::Agent(other, asked(key)));
        c.active[&other].live.asks[0].id
    };
    let first = ask(&mut c, "one");
    let answer = |by, ask, answer| Call::AnswerFor {
        by,
        thread: other,
        ask,
        answer,
    };
    let refused = reply(c.call_as(1, answer(other, first, Answer::Allow)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
    assert_eq!(c.ok(answer(T, first, Answer::Allow)), Reply::Done);
    assert!(c.active[&other].live.asks.is_empty());

    c.active.get_mut(&other).unwrap().row.config.mode = Some("plan".into());
    let second = ask(&mut c, "two");
    let refused = reply(c.call_as(1, answer(T, second, Answer::Allow)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
    assert_eq!(c.ok(answer(T, second, Answer::Deny)), Reply::Done);
}

#[test]
fn no_agent_opens_one_when_the_person_turned_it_off() {
    let mut c = empty();
    c.ok(Call::Switch {
        feature: Feature::Agents,
        on: false,
        stop: false,
    });
    let out = c.call_as(1, start());
    assert_eq!(opens(&out), Some(("/one", "/p", None, false)));
    let refused = reply(c.call_as(1, beside(2, T, B)), 1).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Denied);
}

#[test]
fn a_restricted_thread_cannot_open_an_agent_without_its_mode() {
    let mut c = empty();
    c.ok(start());
    c.db.execute("UPDATE threads SET mode='plan'", []).unwrap();
    let out = c.call_as(1, beside(2, T, B));
    assert_eq!(opens(&out), Some(("/two", "/p", Some("plan"), false)));
    let mut other = db::account(&c.db, B).unwrap().unwrap();
    other.engine = "other".into();
    db::store_account(&c.db, &other).unwrap();
    assert_eq!(c.err(beside(3, T, B)), ErrorCode::Denied);
    c.db.execute("UPDATE threads SET mode=NULL", []).unwrap();
    let out = c.call_as(1, beside(4, T, B));
    assert_eq!(opens(&out), Some(("/two", "/p", None, false)));
}

#[test]
fn retrying_a_start_returns_the_same_thread_before_and_after_delivery() {
    let mut c = empty();
    c.ok(start());
    let Reply::Thread(other) = c.ok(beside(2, T, B)) else {
        panic!()
    };
    for delivered in [false, true] {
        if delivered {
            c.apply(Input::Agent(other, begin()));
            c.apply(Input::Agent(other, Event::Read(req(2))));
        }
        let retry = c.call_as(2, beside(2, T, B));
        assert!(
            !retry
                .iter()
                .any(|o| matches!(o, Out::Drop(_) | Out::Start(..)))
        );
        assert_eq!(reply(retry, 2), Ok(Reply::Thread(other)));
        assert_eq!(db::threads(&c.db).unwrap().len(), 2);
    }
    assert_eq!(c.err(beside(1, T, B)), ErrorCode::Denied);
}

#[test]
fn opened_thread_appears_and_syncs_as_a_subagent_of_its_parent() {
    let mut c = empty();
    c.ok(Call::Watch);
    c.ok(start());
    c.ok(Call::Open { thread: T });

    let out = c.call_as(1, beside(2, T, B));
    let Ok(Reply::Thread(child)) = reply(out, 1) else {
        panic!()
    };
    let child_row = db::thread(&c.db, child).unwrap().unwrap();
    assert_eq!(child_row.opened_by, Some(T));

    let parent = c.current();
    assert_eq!(parent.subagents.len(), 1);
    let entry = &parent.subagents[0];
    assert_eq!(entry.opened, Some(child));
    assert_eq!(entry.thread(), child);
    assert_eq!(entry.account, Some(B));
    assert_eq!(entry.engine.as_deref(), Some("test"));
    assert_eq!(entry.status, Status::Running);
    assert_eq!(entry.title, "look here");
    assert!(parent.page.items.iter().any(|i| i.id == entry.id));

    // Stopping the parent thread's agent leaves the delegated thread's entry running.
    c.exit();
    let entry = &c.current().subagents[0];
    assert_eq!(entry.status, Status::Running);
    assert_eq!(entry.ended, None);

    // Child runs a tool call, writes text, renames, completes, and is later closed by the parent.
    c.apply(Input::Agent(child, begin()));
    c.apply(Input::Agent(child, Event::Read(req(2))));
    let tool = Content::Tool(Tool {
        name: "Read".into(),
        kind: ToolKind::Read,
        label: "Read src/lib.rs".into(),
        detail: "src/lib.rs".into(),
        note: String::new(),
        changed: None,
        outside: None,
    });
    c.apply(Input::Agent(
        child,
        Event::Item {
            key: Key(10),
            parent: None,
            status: Status::Done,
            content: tool,
            parts: None,
        },
    ));
    let entry = &c.current().subagents[0];
    assert_eq!((entry.calls, entry.line.as_str()), (1, "Read src/lib.rs"));

    c.ok(Call::Rename {
        thread: child,
        title: "Codex review".into(),
    });
    let entry = &c.current().subagents[0];
    assert_eq!(entry.title, "Codex review");

    c.apply(Input::Agent(
        child,
        Event::Item {
            key: Key(11),
            parent: None,
            status: Status::Done,
            content: Content::Text("All checks passed.".into()),
            parts: None,
        },
    ));
    c.apply(Input::Agent(child, Event::TurnEnded(Outcome::Completed)));
    let entry = &c.current().subagents[0];
    assert_eq!(entry.status, Status::Done);
    assert!(entry.ended.is_some());
    assert_eq!(entry.line, "All checks passed.");

    // Closing an already-done delegated thread preserves its Done status.
    c.ok(Call::CloseThread {
        thread: child,
        stop: false,
    });
    let entry = &c.current().subagents[0];
    assert_eq!(entry.status, Status::Done);

    // Opening the subagent's thread id returns the delegated thread's full transcript.
    let Reply::Opened(child_t) = c.ok(Call::Open {
        thread: entry.thread(),
    }) else {
        panic!()
    };
    assert!(
        child_t
            .page
            .items
            .iter()
            .any(|i| { matches!(&i.content, Content::Text(text) if text == "All checks passed.") })
    );
}
