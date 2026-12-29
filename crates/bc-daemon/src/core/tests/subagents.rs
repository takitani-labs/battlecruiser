use super::*;
pub mod claude;
mod history;

fn call(kind: ToolKind, label: &str) -> Content {
    Content::Tool(Tool {
        name: "test".into(),
        kind,
        label: label.into(),
        detail: if kind == ToolKind::Agent {
            "Explore"
        } else {
            ""
        }
        .into(),
        note: String::new(),
        changed: None,
        outside: None,
    })
}

pub(super) fn markdown(text: &str) -> NewPart {
    NewPart {
        format: Format::Markdown,
        text: text.into(),
        total: None,
        file: None,
        picture: None,
    }
}

fn inside(key: u64, parent: Option<u64>, status: Status, content: Content) -> Event {
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status,
        content,
        parts: None,
    }
}

pub(super) fn agent(key: u64, parent: Option<u64>, title: &str) -> Event {
    let Event::Item {
        key,
        parent,
        status,
        content,
        ..
    } = inside(
        key,
        parent,
        Status::Running,
        call(ToolKind::Agent, &format!("Agent: {title}")),
    )
    else {
        unreachable!()
    };
    Event::Item {
        key,
        parent,
        status,
        content,
        parts: Some(vec![markdown("look")]),
    }
}

pub(super) fn ended(key: u64, status: Status, parts: Vec<NewPart>) -> Event {
    Event::Item {
        key: Key(key),
        parent: None,
        status,
        content: call(ToolKind::Agent, "Agent: outer"),
        parts: Some(parts),
    }
}

fn run(key: u64, parent: u64, label: &str) -> Event {
    let content = call(ToolKind::Command, label);
    inside(key, Some(parent), Status::Running, content)
}

/// A turn with an agent (1), one that it started (2), and a call in the inner one (3).
fn nested() -> Core {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(1, None, "outer"));
    c.ev(agent(2, Some(1), "inner"));
    c.ev(run(3, 2, "Edit importer.rs"));
    c
}

fn pushes(out: &[Out]) -> Vec<&ServerMsg> {
    out.iter()
        .filter_map(|o| match o {
            Out::Send(_, msg) => Some(msg.as_ref()),
            _ => None,
        })
        .collect()
}

/// Folds what was pushed for `id`.
fn follow(t: &mut Transcript, id: ThreadId, out: &[Out]) {
    for msg in pushes(out) {
        if let ServerMsg::Change(change) = msg
            && change.thread == id
        {
            t.apply(change.clone());
        }
    }
}

fn opened(c: &mut Core, id: ThreadId) -> Transcript {
    let Reply::Opened(t) = c.ok(Call::Open { thread: id }) else {
        panic!()
    };
    t
}

fn words(t: &Transcript) -> Vec<&str> {
    t.page
        .items
        .iter()
        .map(|i| match &i.content {
            Content::User(prompt) => prompt.text.as_str(),
            Content::Text(text) | Content::Thinking(text) => text,
            Content::Tool(tool) => &tool.label,
            Content::Notice(_) => "notice",
        })
        .collect()
}

#[test]
fn an_entry_says_who_started_it_and_how_far_it_is() {
    let mut c = nested();
    let all = c.current().subagents;
    let [outer, inner] = &all[..] else { panic!() };
    assert_eq!(
        *outer,
        Subagent {
            id: outer.id,
            work: None,
            parent: None,
            account: Some(A),
            engine: None,
            opened: None,
            title: "outer".into(),
            sort: "Explore".into(),
            status: Status::Running,
            at: outer.at,
            ended: None,
            calls: 1,
            line: "Agent: inner".into(),
        }
    );
    assert_eq!(inner.parent, Some(outer.id));
    assert_eq!((inner.calls, inner.line.as_str()), (1, "Edit importer.rs"));

    // The end of an older call does not bring its words back.
    c.ev(run(4, 2, "Run the tests"));
    let late = call(ToolKind::Command, "Edit importer.rs");
    c.ev(inside(3, None, Status::Done, late));
    let inner = c.current().subagents.pop().unwrap();
    assert_eq!((inner.calls, inner.line.as_str()), (2, "Run the tests"));

    let long = format!("\n  {}\nmore", "é".repeat(300));
    c.ev(inside(5, Some(2), Status::Done, Content::Text(long)));
    let thought = Content::Thinking("hm".into());
    c.ev(inside(6, Some(2), Status::Done, thought));
    let line = c.current().subagents.pop().unwrap().line;
    assert_eq!(line, format!("{}…", "é".repeat(200)));

    // What was given up is not what it did last.
    c.ev(Event::Removed(Key(5)));
    c.ev(Event::Removed(Key(4)));
    let inner = c.current().subagents.pop().unwrap();
    assert_eq!((inner.calls, inner.line.as_str()), (1, "Edit importer.rs"));
}

#[test]
fn a_thread_hears_only_the_entries_and_one_for_each_batch() {
    let mut c = nested();
    let ids: Vec<_> = c.current().subagents.iter().map(|s| s.id).collect();
    let batch = |c: &mut Core, events: Vec<Event>| {
        let inputs = events.into_iter().map(|e| Input::Agent(T, e)).collect();
        c.batch(c.now + 1, inputs).unwrap()
    };
    let mut events = vec![];
    for key in 10..510 {
        events.push(run(key, 2, &format!("Step {key}")));
        let done = call(ToolKind::Command, &format!("Step {key}"));
        events.push(inside(key, None, Status::Done, done));
    }
    assert_eq!(events.len(), 1000);
    let out = batch(&mut c, events);
    let [ServerMsg::Subagents(news)] = &pushes(&out)[..] else {
        panic!("{} pushes", out.len())
    };
    assert_eq!(news.changed.len(), 1);
    assert_eq!(news.changed[0].id, ids[1]);
    assert_eq!(news.changed[0].calls, 501);
    assert_eq!(news.changed[0].line, "Step 509");

    // Only the first line of a text is in the entry, so the rest of it is nothing new.
    let writing = Content::Text("One line\n".into());
    c.ev(inside(600, Some(2), Status::Running, writing));
    let more = Event::Append {
        key: Key(600),
        text: "and more".into(),
    };
    assert!(batch(&mut c, vec![more.clone(); 1000]).is_empty());

    // Who has the subagent open gets the text, and nobody else.
    let id = ThreadId(ids[1].0);
    c.apply(Input::Call(Token(2, 1), Call::Open { thread: id }));
    let out = c.ev(more);
    assert!(matches!(&out[..], [Out::Send(to, msg)] if to == &[2]
            && matches!(&**msg, ServerMsg::Append(a) if a.thread == id && a.item > ids[1])),);
}

#[test]
fn an_entry_follows_a_text_while_it_is_written() {
    let mut c = nested();
    let text = Content::Text("## **One".into());
    c.ev(inside(4, Some(2), Status::Running, text));
    let out = c.ev(Event::Append {
        key: Key(4),
        text: "** `line`\nand more".into(),
    });
    let [ServerMsg::Subagents(news)] = &pushes(&out)[..] else {
        panic!()
    };
    assert_eq!(news.changed[0].line, "One line");
}

#[test]
fn what_a_subagent_was_asked_can_come_after_it_was_opened() {
    let mut c = started();
    c.ev(begin());
    let content = call(ToolKind::Agent, "Agent: outer");
    c.ev(inside(1, None, Status::Running, content));
    let id = c.current().subagents[0].thread();
    let mut t = opened(&mut c, id);
    assert_eq!(words(&t), [""; 0]);
    follow(&mut t, id, &c.ev(agent(1, None, "outer")));
    assert_eq!(words(&t), ["look"]);
}

#[test]
fn a_subagent_has_the_account_of_the_turn_that_started_it() {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(1, None, "first"));
    c.ev(end());
    c.exit();
    c.ok(configure(B));
    c.ok(send(2, B));
    c.ev(begin());
    c.ev(agent(2, None, "second"));
    c.ev(agent(3, Some(2), "inside the second"));
    let accounts = c.current().subagents.into_iter().map(|entry| {
        let t = opened(&mut c, entry.thread());
        assert_eq!(t.page.turns[0].account, entry.account);
        entry.account
    });
    assert!(accounts.eq([Some(A), Some(B), Some(B)]));
}

#[test]
fn a_report_that_was_said_before_the_last_call_is_not_there_twice() {
    for (report, end) in [
        ("All is well", vec![]),
        ("Something else", vec!["Something else"]),
    ] {
        let mut c = started();
        c.ev(begin());
        c.ev(agent(1, None, "outer"));
        let said = Content::Text("All is well".into());
        c.ev(inside(2, Some(1), Status::Done, said));
        c.ev(run(3, 1, "Clean up"));
        let parts = vec![markdown("look"), markdown(report)];
        c.ev(ended(1, Status::Done, parts));
        let id = c.current().subagents[0].thread();
        let all = [vec!["look", "All is well", "Clean up"], end].concat();
        assert_eq!(words(&opened(&mut c, id)), all);
    }
}

#[test]
fn a_report_that_is_still_being_written_is_not_there_twice() {
    let mut c = nested();
    let text = |s: &str| Content::Text(s.into());
    c.ev(inside(4, Some(1), Status::Running, text("All is")));
    let parts = vec![markdown("look"), markdown("All is well")];
    c.ev(ended(1, Status::Done, parts));
    c.ev(inside(4, Some(1), Status::Done, text("All is well")));
    let id = c.current().subagents[0].thread();
    let all = ["look", "Agent: inner", "All is well"];
    assert_eq!(words(&opened(&mut c, id)), all);
}

#[test]
fn a_call_that_something_happens_in_is_a_subagent() {
    let mut c = started();
    c.ev(begin());
    c.ev(inside(
        1,
        None,
        Status::Running,
        call(ToolKind::Other, "Skill"),
    ));
    assert_eq!(c.current().subagents, []);
    let out = c.ev(agent(2, Some(1), "inner"));
    let [ServerMsg::Subagents(news)] = &pushes(&out)[..] else {
        panic!()
    };
    assert_eq!(news.changed.len(), 2);
    assert_eq!(news.changed[1].parent, Some(news.changed[0].id));
    let id = news.changed[0].thread();
    assert_eq!(words(&opened(&mut c, id)), ["Agent: inner"]);
    let out = c.ev(inside(
        1,
        None,
        Status::Done,
        call(ToolKind::Other, "Skill"),
    ));
    let news = pushes(&out).pop().unwrap();
    assert!(
        matches!(news, ServerMsg::Subagents(s) if s.changed[0].title == "Skill" && s.changed[0].ended.is_some())
    );
}

#[test]
fn a_subagent_opens_like_a_thread_and_can_only_be_read() {
    let mut c = nested();
    let ids: Vec<_> = (c.current().subagents.iter())
        .map(Subagent::thread)
        .collect();
    let mut inner = opened(&mut c, ids[1]);
    assert_eq!(words(&inner), ["look", "Edit importer.rs"]);
    assert_eq!(inner.page.turns[0].end, None);
    assert_eq!(inner.live.activity, Activity::Working);
    let mut outer = opened(&mut c, ids[0]);
    assert_eq!(words(&outer), ["look", "Agent: inner"]);

    let failed = NewPart {
        format: Format::Plain,
        ..markdown("The service is down")
    };
    let mut out = c.ev(ended(2, Status::Failed, vec![markdown("look"), failed]));
    out.extend(c.ev(ended(
        1,
        Status::Done,
        vec![markdown("look"), markdown("All is well\n")],
    )));
    for msg in pushes(&out) {
        if let ServerMsg::Change(change) = msg {
            match change.thread {
                id if id == ids[0] => outer.apply(change.clone()),
                id if id == ids[1] => inner.apply(change.clone()),
                id => assert_eq!(id, T),
            }
        }
    }
    let outcome = |t: &Transcript| t.page.turns[0].end.clone().unwrap().outcome;
    assert_eq!(
        outcome(&inner),
        Outcome::Failed(Failure::Agent {
            message: "The service is down".into()
        })
    );
    assert_eq!(inner.live, Live::default());
    // The agent sent its report only with the call.
    assert_eq!(words(&outer), ["look", "Agent: outer", "All is well\n"]);
    assert_eq!(outcome(&outer), Outcome::Completed);
    assert_eq!(outer, opened(&mut c, ids[0]));
    assert_eq!(inner, opened(&mut c, ids[1]));
    let asked = Call::Body {
        item: ItemId(ids[1].0),
        part: 0,
    };
    assert_eq!(c.ok(asked), Reply::Body("look".into()));

    let thread = ids[0];
    for call in [
        Call::Stop {
            thread,
            force: true,
        },
        Call::Rename {
            thread,
            title: "x".into(),
        },
        Call::Open {
            thread: ThreadId(ids[1].0 + 1),
        },
        Call::Older {
            thread: ThreadId(9999),
            before: 10_000,
        },
    ] {
        assert_eq!(c.err(call), ErrorCode::NotFound);
    }
}

#[test]
fn a_long_subagent_comes_in_pages_of_items() {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(1, None, "outer"));
    for key in 2..1000 {
        c.ev(run(key, 1, "Step"));
    }
    // One text can be larger than a page.
    let text = Content::Text("x".repeat(2 * 1024 * 1024));
    c.ev(inside(1000, Some(1), Status::Done, text));
    let id = c.current().subagents[0].thread();
    let mut t = opened(&mut c, id);
    assert_eq!(t.page.items.len(), 1);
    // It works, and why it failed is there without the older pages.
    assert_eq!(t.page.turns[0].end, None);
    let reason = NewPart {
        format: Format::Plain,
        ..markdown("The service is down")
    };
    follow(
        &mut t,
        id,
        &c.ev(ended(1, Status::Failed, vec![markdown("look"), reason])),
    );
    assert_eq!(t, opened(&mut c, id));
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Failed(Failure::Agent {
            message: "The service is down".into()
        })
    );
    let mut sizes = vec![];
    while let Some(before) = t.page.more {
        let Reply::Older(older) = c.ok(Call::Older { thread: id, before }) else {
            panic!()
        };
        sizes.push(older.items.len());
        t.prepend(older);
    }
    assert_eq!(sizes, [200, 200, 200, 200, 199]);
    assert_eq!(t.page.turns.len(), 1);
    assert_eq!(words(&t)[..2], ["look", "Step"]);
    assert!(t.page.items.is_sorted_by_key(|i| i.id));
    let last = Call::Older {
        thread: id,
        before: id.0,
    };
    assert_eq!(c.ok(last), Reply::Older(Page::default()));
}

#[test]
fn a_text_that_is_being_written_is_only_on_the_newest_page() {
    let mut c = nested();
    c.page_size = 3;
    c.ev(run(4, 1, "Read"));
    c.ev(run(5, 1, "Write"));
    let text = Content::Text("Next".into());
    c.ev(inside(6, Some(1), Status::Running, text));
    let id = c.current().subagents[0].thread();
    let page = opened(&mut c, id).page;
    assert_eq!(page.items.len(), 3);
    let before = page.more.unwrap();
    let Reply::Older(older) = c.ok(Call::Older { thread: id, before }) else {
        panic!()
    };
    let t = Transcript {
        page: older,
        ..opened(&mut c, id)
    };
    assert_eq!(words(&t), ["look", "Agent: inner"]);
}

/// The list of subagents counts all that work, and so does what says that something runs on.
#[test]
fn what_runs_on_after_a_turn_has_the_subagents_of_subagents_too() {
    let mut c = nested();
    c.ev(Event::Read(req(1)));
    c.ev(agent(4, None, "inner"));
    let work = ["outer", "npm run dev", "inner"].map(String::from).to_vec();
    c.ev(Event::Background(work.clone()));
    assert_eq!(c.current().live.background, work);
    let mut t = opened(&mut c, T);
    let mut ev = |c: &mut Core, event| {
        follow(&mut t, T, &c.ev(event));
        assert_eq!(t.live, c.current().live);
        t.live.background.clone()
    };
    // The agent started one of the same name itself.
    let all = ["outer", "npm run dev", "inner", "inner"];
    assert_eq!(ev(&mut c, end()), all);
    let working = |c: &Core| {
        let all = c.current().subagents;
        all.iter().filter(|s| s.status == Status::Running).count()
    };
    assert_eq!(working(&c), 3);
    let deep = ev(&mut c, agent(5, Some(2), "deep"));
    assert_eq!((deep.len(), &*deep[4]), (5, "deep"));
    // An agent can name one that another one started.
    let named = ["outer", "npm run dev", "inner", "deep\nand more"];
    let named = ev(&mut c, Event::Background(named.map(String::from).to_vec()));
    assert_eq!(named.len(), 5);
    let ended = |key, parent, title: &str| {
        let content = call(ToolKind::Agent, &format!("Agent: {title}"));
        inside(key, Some(parent), Status::Done, content)
    };
    ev(&mut c, ended(5, 2, "deep"));
    let rest = ev(&mut c, Event::Background(work));
    assert_eq!(rest, all);
    assert_eq!(ev(&mut c, ended(2, 1, "inner")), all[..3]);
    assert_eq!(c.row().state, State::Background);
    assert!(ev(&mut c, Event::Background(vec![])).is_empty());
    assert_eq!(c.row().state, State::Idle);
}

#[test]
fn nothing_runs_when_its_process_is_gone() {
    let gone: [fn(&mut Core) -> Vec<Out>; 4] = [
        |c| c.exit(),
        |c| c.call_as(1, stop(true)),
        |c| {
            c.apply(Input::Stop(None, false));
            c.apply(Input::Deadline)
        },
        |c| {
            let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
            *c = Core::new(db, "restart".into(), c.now).unwrap();
            vec![]
        },
    ];
    for leave in gone {
        let mut c = nested();
        c.ev(inside(
            4,
            Some(2),
            Status::Running,
            Content::Text("a".into()),
        ));
        // The turn can be over long before them.
        c.ev(Event::Background(vec!["outer".into()]));
        c.ev(end());
        assert_eq!(c.current().subagents[1].ended, None);
        leave(&mut c);
        let all = c.current().subagents;
        assert_eq!(all.len(), 2);
        for entry in all {
            assert_eq!(entry.status, Status::Stopped);
            assert!(entry.ended.is_some());
            let t = c.transcript(entry.thread()).unwrap().unwrap();
            assert!(t.page.items.iter().all(|i| i.status != Status::Running));
            assert_eq!(
                t.page.turns[0].end.as_ref().unwrap().outcome,
                Outcome::Stopped
            );
            assert_eq!(t.live, Live::default());
        }
    }
}

#[test]
fn a_failed_step_leaves_the_list_as_it_was() {
    let mut c = nested();
    let before = c.current().subagents;
    c.db.execute_batch(
        "CREATE TRIGGER refuse BEFORE INSERT ON items WHEN NEW.content LIKE '%refused%'
         BEGIN SELECT RAISE(ABORT,'refused'); END;",
    )
    .unwrap();
    // The call is counted before the row is refused.
    c.ev(run(4, 2, "refused"));
    let after = c.current().subagents;
    assert_eq!(after.len(), 2);
    for (before, after) in before.into_iter().zip(after) {
        let stopped = Subagent {
            status: Status::Stopped,
            ended: after.ended,
            ..before
        };
        assert_eq!(after, stopped);
    }
}

#[test]
fn a_batch_is_stored_with_its_list_or_not_at_all() {
    let mut c = nested();
    let items = |c: &Core| {
        c.db.query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = items(&c);
    c.db.execute_batch(
        "CREATE TRIGGER full BEFORE UPDATE OF line ON items WHEN NEW.line='Run the tests'
         BEGIN SELECT RAISE(ABORT,'full'); END;",
    )
    .unwrap();
    let event = Input::Agent(T, run(4, 2, "Run the tests"));
    assert!(c.batch(c.now + 1, vec![event]).is_err());
    c.db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(items(&c), before);
}

#[test]
fn a_removed_subagent_takes_everything_in_it_along() {
    let mut c = nested();
    c.ev(inside(
        4,
        Some(2),
        Status::Running,
        Content::Text("a".into()),
    ));
    let ids: Vec<_> = c.current().subagents.iter().map(|s| s.id).collect();
    let out = c.ev(Event::Removed(Key(1)));
    assert_eq!(change(&out).removed, ids[..1]);
    let news = pushes(&out).pop().unwrap();
    assert!(matches!(news, ServerMsg::Subagents(s) if s.changed.is_empty() && s.removed == ids));
    // What still comes for them goes nowhere.
    c.ev(run(5, 2, "late"));
    c.ev(run(6, 1, "late"));
    c.ev(Event::Append {
        key: Key(4),
        text: "late".into(),
    });
    assert_eq!(c.current().subagents, []);
    assert_eq!(c.current().page.items, []);
    let left =
        c.db.query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0));
    assert_eq!(left.unwrap(), 0);
}

#[test]
fn an_agent_that_only_counts_can_say_how_far_it_is() {
    let mut c = started();
    c.ev(begin());
    c.ev(agent(1, None, "outer"));
    let progress = |calls, line: &str| Event::Progress {
        key: Key(1),
        calls,
        line: line.into(),
    };
    let out = c.ev(progress(3, "Read notes.md"));
    let [ServerMsg::Subagents(news)] = &pushes(&out)[..] else {
        panic!()
    };
    assert_eq!(news.changed[0].calls, 3);
    assert_eq!(news.changed[0].line, "Read notes.md");
    assert!(c.ev(progress(3, "Read notes.md")).is_empty());
    let text = Content::Text("Not a subagent".into());
    c.ev(inside(2, None, Status::Done, text));
    let other = Event::Progress {
        key: Key(2),
        calls: 1,
        line: "x".into(),
    };
    assert!(c.ev(other).is_empty());
    c.ev(progress(u32::MAX, "x"));
    c.ev(run(3, 1, "One more"));
    assert_eq!(c.current().subagents[0].calls, u32::MAX);
}

#[test]
fn a_lost_conversation_keeps_its_subagents_and_the_next_one_adds_to_them() {
    let mut c = nested();
    c.ev(Event::Session("session".into()));
    c.ev(Event::TurnEnded(Outcome::Failed(Failure::NoSession)));
    assert_eq!(c.outcome(), Outcome::Failed(Failure::SessionLost));
    let left = c.current().subagents;
    let titles = |all: &[Subagent]| all.iter().map(|s| s.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&left), ["outer", "inner"]);
    assert!(left.iter().all(|s| s.status == Status::Stopped));
    c.exit();
    let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
    let mut c = Core::new(db, "restart".into(), c.now).unwrap();
    assert_eq!(c.current().subagents, left);
    c.apply(Input::Hello(1, PROTO));
    c.apply(Input::Accounts(vec![account("one"), account("two")]));
    // The next process numbers its items from the start again.
    c.ok(send(2, A));
    c.ev(begin());
    c.ev(agent(1, None, "later"));
    let all = c.current().subagents;
    assert_eq!(all[..2], left);
    assert_eq!(titles(&all), ["outer", "inner", "later"]);
}
