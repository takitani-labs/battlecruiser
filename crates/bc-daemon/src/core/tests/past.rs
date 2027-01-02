use super::*;
use crate::core::past::{Found, News};

mod claude;
mod outputs;

const THREAD: ThreadId = ThreadId(1);

/// `A` and `B` can go on with it.
fn found(homes: &[&str]) -> News {
    News::Found(details(homes), oneshot::channel().0)
}

fn details(homes: &[&str]) -> Found {
    Found {
        copies: true,
        folder: ("/p".into(), "p".into()),
        worktree: None,
        title: "Fix the importer".into(),
        homes: homes.iter().map(Into::into).collect(),
    }
}

fn told(events: Vec<(Millis, Event)>) -> News {
    News::Told(events, oneshot::channel().0)
}

fn item(key: u64, parent: Option<u64>, status: Status, content: Content) -> Event {
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status,
        content,
        parts: None,
    }
}

fn call(kind: ToolKind) -> Content {
    Content::Tool(Tool {
        name: "Agent".into(),
        kind,
        label: "look".into(),
        detail: String::new(),
        note: String::new(),
        changed: None,
        outside: None,
    })
}

fn said(text: &str) -> Content {
    Content::Notice(Notice::Said {
        warning: false,
        text: text.into(),
    })
}

/// One turn of the person and one of the agent, long before now.
fn conversation() -> Vec<(Millis, Event)> {
    vec![
        (10, begin()),
        (10, item(1, None, Status::Done, Content::User("fix".into()))),
        (12, text(2, "", Status::Running)),
        (13, text(2, "fixed", Status::Done)),
        (14, end()),
        (20, Event::TurnStarted { by_agent: true }),
        (21, item(3, None, Status::Failed, call(ToolKind::Command))),
        (22, Event::TurnEnded(Outcome::Failed(crashed()))),
        (90, item(4, None, Status::Done, said("Continued here"))),
    ]
}

impl Core {
    fn hear(&mut self, session: &str, news: News) -> Vec<Out> {
        self.apply(Input::Past(("test".into(), session.into()), news))
    }

    /// Everything that is there of `session`, and the answer to who asked for it.
    fn all_of(&mut self, session: &str, homes: &[&str], events: Vec<(Millis, Event)>) -> Vec<Out> {
        let mut out = self.hear(session, found(homes));
        out.extend(self.hear(session, told(events)));
        out.extend(self.hear(session, News::Over(Ok(()))));
        out
    }

    fn continues(&mut self, session: &str) -> ThreadId {
        let session = session.to_owned();
        let out = self.call_as(
            1,
            Call::Continue {
                engine: "test".into(),
                session: session.clone(),
                folder: None,
                title: None,
            },
        );
        assert!(matches!(&out[..], [Out::Continue(asked, _, _, _)] if asked.1 == session));
        let out = self.all_of(&session, &["/one", "/two"], conversation());
        assert!(!out.iter().any(|o| matches!(o, Out::Brief(_))));
        let Reply::Thread(thread) = reply(out, 1).unwrap() else {
            panic!();
        };
        thread
    }

    fn taken(&mut self) -> Vec<String> {
        match &self.call_as(1, Call::Sessions)[..] {
            [Out::Sessions(_, _, taken, _, _)] => taken.iter().map(|s| s.1.clone()).collect(),
            _ => panic!(),
        }
    }

    fn agent(&mut self, thread: ThreadId, event: Event) -> Vec<Out> {
        self.apply(Input::Agent(thread, event))
    }

    fn rows(&self) -> [i64; 5] {
        ["threads", "turns", "items", "bodies", "sessions"].map(|table| {
            let count = format!("SELECT count(*) FROM {table}");
            self.db.query_row(&count, [], |r| r.get(0)).unwrap()
        })
    }

    fn shell(&mut self) -> Shell {
        let Reply::Shell(shell) = self.ok(Call::Watch) else {
            panic!();
        };
        shell
    }
}

fn message(thread: ThreadId, n: u128, account: AccountId) -> Call {
    let Call::Send {
        request,
        was,
        prompt,
        ..
    } = send(n, account)
    else {
        panic!();
    };
    Call::Send {
        by: None,
        thread,
        account,
        request,
        was,
        prompt,
    }
}

/// What the agent goes on with, and of what that is a copy.
fn resumes(out: &[Out]) -> (Option<&str>, Option<&str>) {
    let start = launches(out)[0];
    (start.resume.as_deref(), start.copy_of.as_deref())
}

#[test]
fn a_session_becomes_a_thread_with_the_times_that_it_had() {
    let mut c = empty();
    c.shell();
    c.now = 1000;
    let thread = c.continues("old");
    assert_eq!(thread, THREAD);
    let shell = c.shell();
    let row = Thread {
        id: thread,
        project: P,
        title: "Fix the importer".into(),
        config: config(A),
        state: State::Idle,
        since: 1004,
        returned: 1004,
        unseen: false,
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    };
    assert_eq!(shell.threads, [row]);
    assert_eq!(shell.projects[0].config, Some(config(A)));

    let Transcript { page, live, .. } = c.current();
    let turns: Vec<_> = (page.turns.iter())
        .map(|t| (t.account, t.by_agent, t.at, t.end.clone().unwrap()))
        .collect();
    let end = |at, outcome| End { at, outcome };
    assert_eq!(
        turns,
        [
            (None, false, 10, end(14, Outcome::Completed)),
            (None, true, 20, end(22, Outcome::Failed(crashed()))),
        ]
    );
    let items: Vec<_> = (page.items.iter())
        .map(|i| (i.turn, i.at, i.ended, i.content.clone()))
        .collect();
    let [first, second] = [0, 1].map(|n| Some(page.turns[n].id));
    assert_eq!(
        items,
        [
            (first, 10, Some(10), Content::User("fix".into())),
            (first, 12, Some(13), Content::Text("fixed".into())),
            (second, 21, Some(21), call(ToolKind::Command)),
            (None, 90, Some(90), said("Continued here")),
        ]
    );
    let rests = Live {
        sessions: vec![A],
        ..Live::default()
    };
    assert_eq!(live, rests);
    assert!(c.active.is_empty() && c.arriving.is_empty());
}

#[test]
fn the_first_message_takes_a_copy_and_the_later_ones_go_on_with_that() {
    let mut c = empty();
    let thread = c.continues("old");
    let out = c.call_as(1, message(thread, 1, A));
    assert_eq!(resumes(&out), (Some("old"), Some("old")));
    assert!(matches!(
        commands(&out).as_slice(),
        [Control::Message { history: None, .. }]
    ));
    // It ended before there was a copy.
    c.apply(Input::Exit(thread, crashed()));
    let out = c.call_as(1, message(thread, 2, A));
    assert_eq!(resumes(&out), (Some("old"), Some("old")));
    c.agent(thread, Event::Session("new".into()));
    c.agent(thread, begin());
    // Now there is one, and nobody knows how much is in it.
    c.apply(Input::Exit(thread, crashed()));
    let out = c.call_as(1, message(thread, 3, A));
    assert_eq!(resumes(&out), (Some("new"), Some("old")));
    c.agent(thread, begin());
    c.agent(thread, end());
    c.apply(Input::Exit(thread, crashed()));
    let out = c.call_as(1, message(thread, 4, A));
    assert_eq!(resumes(&out), (Some("new"), None));
    let page = c.current().page;
    assert!(page.turns[2..].iter().all(|turn| turn.account == Some(A)));
    let switched = |i: &Item| matches!(i.content, Content::Notice(Notice::Switched { .. }));
    assert!(!page.items.iter().any(switched));
}

#[test]
fn a_session_goes_into_one_thread_until_that_has_its_own_copy() {
    let mut c = empty();
    let session = || Call::Continue {
        engine: "test".into(),
        session: "old".into(),
        folder: None,
        title: None,
    };
    assert_eq!(c.call_as(1, session()).len(), 1);
    c.hear("old", found(&["/one"]));
    // Somebody else picks it while it is read.
    assert!(c.call_as(2, session()).is_empty());
    assert!(c.taken().is_empty());
    c.hear("old", told(conversation()));
    let out = c.hear("old", News::Over(Ok(())));
    for out in out {
        let Out::Send(_, message) = out else { panic!() };
        let ServerMsg::Reply { id, result } = &*message else {
            continue;
        };
        assert!(*id == 1 || *id == 2);
        assert_eq!(*result, Ok(Reply::Thread(THREAD)));
    }
    assert_eq!(c.ok(session()), Reply::Thread(THREAD));
    assert_eq!(c.taken(), ["old"]);
    c.ok(message(THREAD, 1, A));
    assert_eq!(c.taken(), ["old"]);
    c.agent(THREAD, Event::Session("new".into()));
    assert_eq!(c.taken(), ["new"]);
    let second = c.continues("old");
    assert_ne!(second, THREAD);
    assert_eq!(c.ok(session()), Reply::Thread(second));
    assert_eq!(c.shell().threads.len(), 2);
}

#[test]
fn a_session_can_be_continued_again_when_its_thread_went_to_another_agent() {
    let mut c = empty();
    let other = Account {
        engine: "other".into(),
        ..account("three")
    };
    let accounts = vec![account("one"), account("two"), other];
    c.apply(Input::Accounts(accounts));
    let other = AccountId(3);
    c.ok(Call::Choose {
        accounts: vec![(A, true), (B, true), (other, true)],
        search: true,
    });
    let thread = c.continues("old");
    c.ok(Call::Open { thread });
    c.ok(Call::Configure {
        thread,
        config: config(other),
    });
    assert_eq!(c.taken(), ["old"]);
    let out = c.call_as(1, message(thread, 1, other));
    assert_eq!(resumes(&out), (None, None));
    assert!(matches!(commands(&out).as_slice(),
        [Control::Message { history: Some(history), .. }] if history.contains("fixed")));
    c.agent(thread, Event::Session("elsewhere".into()));
    // The other agent opened a session but did not read its first message.
    c.apply(Input::Exit(thread, crashed()));
    let out = c.call_as(1, message(thread, 2, other));
    assert_eq!(resumes(&out), (Some("elsewhere"), None));
    assert!(matches!(commands(&out).as_slice(),
        [Control::Message { history: Some(history), .. }] if history.contains("fixed")));
    c.agent(thread, begin());
    c.agent(thread, Event::Read(req(2)));
    c.agent(thread, end());
    assert_eq!(c.taken(), ["elsewhere"]);
    assert_eq!(c.current().live.sessions, [other, A]);

    let session = || Call::Continue {
        engine: "test".into(),
        session: "old".into(),
        folder: None,
        title: None,
    };
    c.call_as(1, session());
    let out = c.all_of("old", &["/one"], conversation());
    assert_eq!(change(&out).live.as_ref().unwrap().sessions, [other]);
    let Ok(Reply::Thread(second)) = reply(out, 1) else {
        panic!();
    };
    assert_ne!(second, thread);
    assert_eq!(c.ok(session()), Reply::Thread(second));
    assert_eq!(c.current().live.sessions, [other]);
    let out = c.call_as(1, message(second, 3, A));
    assert_eq!(resumes(&out), (Some("old"), Some("old")));

    // Its own copy stays with a thread, wherever that goes.
    c.agent(second, Event::Session("copy".into()));
    c.agent(second, begin());
    c.agent(second, end());
    c.apply(Input::Exit(second, crashed()));
    c.ok(Call::Configure {
        thread: second,
        config: config(other),
    });
    c.ok(message(second, 4, other));
    c.agent(second, begin());
    let mut taken = c.taken();
    taken.sort();
    assert_eq!(taken, ["copy", "elsewhere"]);
}

#[test]
fn nobody_hears_of_half_a_thread_and_a_restart_leaves_nothing_of_it() {
    let mut c = started();
    c.ok(Call::Watch);
    let before = c.rows();
    let session = "old".to_owned();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    );
    let folder = ("/new".into(), "new".into());
    let (more, room) = oneshot::channel();
    let found = Found {
        folder,
        title: String::new(),
        ..details(&["/one"])
    };
    let mut out = c.hear("old", News::Found(found, more));
    let Some(Out::Room(more)) = out.pop() else {
        panic!()
    };
    more.send(()).unwrap();
    room.blocking_recv().unwrap();
    let part = Event::Item {
        key: Key(1),
        parent: None,
        status: Status::Running,
        content: call(ToolKind::Command),
        parts: Some(vec![NewPart {
            format: Format::Plain,
            text: "a body".into(),
            total: None,
            file: None,
            picture: None,
        }]),
    };
    let (more, mut room) = oneshot::channel();
    let news = News::Told(vec![(1, begin()), (2, part)], more);
    let mut stored = c.hear("old", news);
    let waits = |c: &Core| c.db.pragma_query_value(None, "synchronous", |r| r.get(0));
    assert_eq!(waits(&c), Ok(1), "nobody waits for the disk");
    let empty = oneshot::error::TryRecvError::Empty;
    assert_eq!(room.try_recv(), Err(empty), "it is stored first");
    assert!(matches!(stored.pop(), Some(Out::Room(_))));
    out.extend(stored);
    let project = Project {
        id: ProjectId(2),
        path: "/new".into(),
        name: "new".into(),
        config: None,
        in_worktree: None,
    };
    assert!(
        matches!(&out[..], [Out::Send(_, m)] if **m == ServerMsg::Project(project.clone())),
        "only the project is there"
    );
    let shell = c.shell();
    assert_eq!(waits(&c), Ok(2), "all else is on the disk when it is told");
    assert_eq!(shell.projects[1], project);
    assert_eq!(shell.threads.len(), 1);
    let half: i64 = (c.db)
        .query_row("SELECT max(id) FROM threads", [], |r| r.get(0))
        .unwrap();
    assert_ne!(half, T.0);
    let thread = ThreadId(half);
    assert_eq!(c.err(Call::Open { thread }), ErrorCode::NotFound);
    assert_eq!(c.err(message(thread, 7, A)), ErrorCode::NotFound);
    assert!(c.rows() != before);
    assert_eq!(c.running(), 1);

    let Core { db, .. } = c;
    let mut c = Core::new(db, "test".into(), 9).unwrap();
    assert_eq!(c.rows(), before);
    c.apply(Input::Hello(1, PROTO));
    assert_ne!(c.continues("old"), T);
}

#[test]
fn while_a_session_arrives_its_reader_brings_the_log_into_the_database() {
    let mut c = started();
    let pages = |c: &Core| -> i64 {
        (c.db)
            .pragma_query_value(None, "wal_autocheckpoint", |r| r.get(0))
            .unwrap()
    };
    let ends = [("old", Ok(())), ("other", Err(error(ErrorCode::Internal)))];
    for (id, over) in ends {
        assert_eq!(pages(&c), 1000);
        let session = id.to_owned();
        c.call_as(
            1,
            Call::Continue {
                engine: "test".into(),
                session,
                folder: None,
                title: None,
            },
        );
        c.hear(id, found(&["/one"]));
        c.hear(id, told(conversation()));
        assert_eq!(pages(&c), 0);
        c.ev(begin());
        assert_eq!(pages(&c), 0, "also when another thread writes");
        c.hear(id, News::Over(over));
        c.ev(end());
    }
    assert_eq!(pages(&c), 1000);
}

#[test]
fn half_a_thread_is_not_the_newest_one_of_its_project() {
    let mut c = done();
    c.exit();
    c.ok(Call::Watch);
    let session = "old".to_owned();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    );
    c.hear("old", found(&["/one"]));
    // The next thread starts with what the newest one has.
    let out = c.call_as(1, configure(B));
    let changed = out.iter().any(|out| {
        matches!(out, Out::Send(_, message) if matches!(&**message,
            ServerMsg::Project(project) if project.config == Some(config(B))))
    });
    assert!(changed);
}

#[test]
fn a_thread_has_a_title_also_when_its_session_has_none() {
    let mut c = empty();
    let session = "old".to_owned();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    );
    let found = details(&["/one"]);
    let title = "\n ".into();
    c.hear(
        "old",
        News::Found(Found { title, ..found }, oneshot::channel().0),
    );
    c.hear("old", told(conversation()));
    c.hear("old", News::Over(Ok(())));
    assert_eq!(c.shell().threads[0].title, "Continued session");
}

#[test]
fn whatever_was_running_or_open_is_not_any_more() {
    let mut c = empty();
    let session = "old".to_owned();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    );
    let events = vec![
        (10, begin()),
        (11, item(1, None, Status::Running, call(ToolKind::Agent))),
        (12, item(2, Some(1), Status::Running, call(ToolKind::Read))),
        (13, text(3, "half", Status::Running)),
        (14, asked("approval")),
        (15, Event::Background(vec!["server".into()])),
        (16, Event::Compacting),
        (17, Event::Session("other".into())),
        // The one before has no end.
        (18, begin()),
        (19, text(4, "more", Status::Running)),
    ];
    c.all_of("old", &["/one"], events);
    let t = c.current();
    let live = Live {
        sessions: vec![A],
        ..Live::default()
    };
    assert_eq!(t.live, live);
    let ends = t
        .page
        .turns
        .iter()
        .map(|t| &t.end.as_ref().unwrap().outcome);
    assert!(ends.eq([&Outcome::Stopped; 2]));
    assert_eq!(t.page.items.len(), 3);
    assert!(t.page.items.iter().all(|i| i.status == Status::Stopped));
    assert_eq!(t.subagents[0].status, Status::Stopped);
    assert_eq!(c.shell().threads[0].state, State::Idle);
    let running: i64 = (c.db)
        .query_row("SELECT count(*) FROM items WHERE ended IS NULL", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(running, 0);
}

#[test]
fn it_runs_on_the_account_of_the_project_if_that_can_open_it() {
    let config_of = |last: AccountId, homes: &[&str]| {
        let mut c = empty();
        let Call::Start {
            request,
            project,
            was,
            prompt,
            ..
        } = start()
        else {
            panic!();
        };
        c.ok(Call::Start {
            request,
            project,
            config: Config {
                mode: None,
                account: last,
                model: Some("large".into()),
                effort: Some("high".into()),
                teleport: None,
                ultracode: false,
            },
            was,
            prompt,
            worktree: false,
            approach: None,
        });
        let session = "old".to_owned();
        c.call_as(
            2,
            Call::Continue {
                engine: "test".into(),
                session,
                folder: None,
                title: None,
            },
        );
        let out = c.all_of("old", homes, conversation());
        let thread = match reply(out, 2) {
            Ok(Reply::Thread(thread)) => thread,
            other => return Err(other.unwrap_err()),
        };
        Ok(db::thread(&c.db, thread).unwrap().unwrap().config)
    };
    assert_eq!(config_of(B, &["/one", "/two"]), Ok(config(B)));
    assert_eq!(config_of(A, &["/two", "/one"]), Ok(config(A)));
    assert_eq!(config_of(A, &["/two"]), Ok(config(B)));
    assert_eq!(config_of(B, &["/gone", "/one"]), Ok(config(A)));
    let error = config_of(A, &["/gone"]).unwrap_err();
    assert_eq!(
        error.message,
        "None of your accounts can open this session."
    );
}

#[test]
fn an_account_without_the_session_says_so_and_the_first_one_still_has_it() {
    let mut c = empty();
    let thread = c.continues("old");
    let change = |account| Call::Configure {
        thread,
        config: config(account),
    };
    let ends = |c: &mut Core, failure| {
        c.agent(thread, Event::TurnEnded(Outcome::Failed(failure)));
        c.apply(Input::Exit(thread, crashed()));
        c.outcome()
    };
    c.ok(change(B));
    let out = c.call_as(1, message(thread, 1, B));
    assert_eq!(resumes(&out), (Some("old"), Some("old")));
    let refused = Outcome::Failed(Failure::NoSession);
    assert_eq!(ends(&mut c, Failure::NoSession), refused);
    c.ok(change(A));
    let out = c.call_as(1, message(thread, 2, A));
    assert_eq!(resumes(&out), (Some("old"), Some("old")));
    // Somebody deleted it.
    let lost = Outcome::Failed(Failure::SessionLost);
    assert_eq!(ends(&mut c, Failure::NoSession), lost);
    let out = c.call_as(1, message(thread, 3, A));
    assert_eq!(resumes(&out), (None, None));
}

#[test]
fn an_old_turn_says_nothing_about_an_account() {
    let mut c = empty();
    let session = "old".to_owned();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    );
    let limit = Failure::Limit {
        name: "5-hour limit".into(),
        until: Some(i64::MAX),
    };
    let events = vec![
        (10, begin()),
        (11, item(1, None, Status::Done, call(ToolKind::Agent))),
        (12, item(2, Some(1), Status::Done, said("not read"))),
        (13, Event::TurnEnded(Outcome::Failed(limit))),
    ];
    c.all_of("old", &["/one"], events);
    assert!(
        db::accounts(&c.db)
            .unwrap()
            .iter()
            .all(|a| a.limited_until.is_none())
    );
    assert_eq!(c.shell().threads[0].state, State::Idle);
    let thread = c.current().subagents[0].thread();
    let Reply::Opened(inside) = c.ok(Call::Open { thread }) else {
        panic!();
    };
    assert_eq!(inside.page.turns[0].account, None);
}

#[test]
fn a_session_that_cannot_be_read_leaves_no_thread() {
    let mut c = empty();
    let session = || Call::Continue {
        engine: "test".into(),
        session: "old".into(),
        folder: None,
        title: None,
    };
    let no = || CallError {
        code: ErrorCode::Internal,
        message: "Nobody said anything in this session.".into(),
    };
    c.call_as(1, session());
    let out = c.hear("old", News::Over(Err(no())));
    assert_eq!(reply(out, 1), Err(no()));
    // The reader failed after a part of it.
    c.call_as(1, session());
    c.hear("old", found(&["/one"]));
    c.hear("old", told(conversation()));
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session: "two".into(),
            folder: None,
            title: None,
        },
    );
    c.hear("two", found(&["/one"]));
    let out = c.hear("old", News::Over(Err(no())));
    assert_eq!(reply(out, 1), Err(no()));
    assert!(c.shell().threads.is_empty());
    assert_eq!(c.rows(), [1, 0, 0, 0, 0]);
    c.hear("two", News::Over(Err(no())));
    assert_eq!(c.rows(), [0; 5]);
    c.continues("old");
    assert_eq!(c.shell().threads.len(), 1);
}

#[test]
fn only_accounts_that_were_chosen_are_read_and_only_one_in_use_goes_on() {
    let names = |accounts: &[Account]| -> Vec<_> {
        let accounts = accounts.iter().map(|a| (a.name.clone(), a.present));
        accounts.collect()
    };
    let read = |c: &mut Core| {
        let session = "old".to_owned();
        let sessions = c.call_as(1, Call::Sessions);
        let pick = c.call_as(
            1,
            Call::Continue {
                engine: "test".into(),
                session,
                folder: None,
                title: None,
            },
        );
        let ([Out::Sessions(_, listed, _, _, _)], [Out::Continue(_, read, _, _)]) =
            (&sessions[..], &pick[..])
        else {
            panic!();
        };
        assert_eq!(names(listed), names(read));
        names(read)
    };
    let one = |present| ("one".to_owned(), present);
    let refused = |c: &mut Core, homes: &[&str]| {
        let (more, mut room) = oneshot::channel();
        let out = c.hear("old", News::Found(details(homes), more));
        assert_eq!(room.try_recv(), Err(oneshot::error::TryRecvError::Closed));
        let error = reply(out, 1).unwrap_err();
        let why = "None of your accounts can open this session.";
        assert_eq!((error.code, &*error.message), (ErrorCode::NotFound, why));
        assert_eq!(c.rows(), [0; 5]);
    };
    // Nobody chose yet.
    let mut c = fresh();
    assert_eq!(read(&mut c), []);
    refused(&mut c, &["/one", "/two"]);
    c.ok(Call::Choose {
        accounts: vec![(A, true), (B, false)],
        search: false,
    });
    assert_eq!(read(&mut c), [one(true)]);
    refused(&mut c, &["/two"]);
    // Somebody signed out there. What it has can still be seen.
    c.apply(Input::Accounts(vec![account("two")]));
    assert_eq!(read(&mut c), [one(false)]);
    refused(&mut c, &["/one", "/two"]);
}

/// Another daemon starts with what this one leaves.
fn next(mut c: Core) -> Core {
    let kept = c.kept().map(|(_, kept)| kept).unwrap_or_default();
    let kept = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
    let mut c = Core::take_over(c.db, "next".into(), c.now, kept).unwrap();
    c.apply(Input::Hello(1, PROTO));
    c
}

#[test]
fn a_session_that_is_read_comes_to_its_end_before_the_daemon_does() {
    let mut c = empty();
    let session = || Call::Continue {
        engine: "test".into(),
        session: "old".into(),
        folder: None,
        title: None,
    };
    c.call_as(1, session());
    c.hear("old", found(&["/one"]));
    c.apply(Input::HandOver(3, "/next".into()));
    assert!(!c.finished());
    let refused = reply(c.call_as(2, session()), 2).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Stopping);
    c.hear("old", told(conversation()));
    assert!(!c.finished());
    let out = c.hear("old", News::Over(Ok(())));
    assert_eq!(reply(out, 1), Ok(Reply::Thread(THREAD)));
    assert!(c.finished());
    let rows = c.rows();
    let mut c = next(c);
    assert_eq!(c.rows(), rows);
    assert_eq!(c.ok(session()), Reply::Thread(THREAD));
    let out = c.call_as(1, message(THREAD, 1, A));
    assert_eq!(resumes(&out), (Some("old"), Some("old")));
}

#[test]
fn a_daemon_that_waited_long_enough_says_so_and_the_next_one_has_no_half() {
    type End = fn() -> Input;
    let ends: [End; 2] = [|| Input::Deadline, || Input::Stop(Some(4), false)];
    for end in ends {
        let mut c = empty();
        let session = || Call::Continue {
            engine: "test".into(),
            session: "old".into(),
            folder: None,
            title: None,
        };
        c.call_as(1, session());
        c.call_as(2, session());
        c.hear("old", found(&["/one"]));
        c.apply(Input::HandOver(3, "/next".into()));
        let (more, mut room) = oneshot::channel();
        c.hear("old", News::Told(conversation(), more));
        let out = c.apply(end());
        let answers: Vec<_> = (out.iter())
            .filter_map(|out| match out {
                Out::Send(_, message) => match &**message {
                    ServerMsg::Reply { id, result } => {
                        Some((*id, result.as_ref().unwrap_err().code))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let stopping = ErrorCode::Stopping;
        assert_eq!(answers, [(1, stopping), (2, stopping)]);
        assert!(c.finished());
        // The reader may still have said something.
        assert!(c.hear("old", told(conversation())).is_empty());
        assert!(room.try_recv().is_err());
        assert_ne!(c.rows(), [0; 5]);
        let mut c = next(c);
        assert_eq!(c.rows(), [0; 5]);
        c.continues("old");
    }
}

#[test]
fn continue_with_custom_title_sets_manual_title() {
    let mut c = empty();
    c.call_as(
        1,
        Call::Continue {
            engine: "test".into(),
            session: "old".into(),
            folder: None,
            title: Some("  cornerstone  ".into()),
        },
    );
    let out = c.all_of("old", &["/one"], conversation());
    let Reply::Thread(thread) = reply(out, 1).unwrap() else {
        panic!();
    };
    let title: String =
        c.db.query_row("SELECT title FROM threads WHERE id=?", [thread.0], |r| {
            r.get(0)
        })
        .unwrap();
    let (manual, _): (bool, u8) = db::title_flags(&c.db, thread).unwrap();
    assert_eq!(title, "cornerstone");
    assert!(manual);
}
