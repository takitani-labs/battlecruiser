use super::*;
use bc_proto::{
    Access, Content, Defaults, ErrorCode, Item, ItemId, Phone, PhoneId, Printed, Status,
};
use gpui::TestAppContext;
use smol::channel::Receiver;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ONE: ThreadId = ThreadId(1);

fn setup(cx: &mut TestAppContext) -> (Entity<Store>, Receiver<Vec<u8>>) {
    let mut sent = None;
    let store = cx.new(|cx| {
        let (store, calls) = Store::fake(Shell::default(), cx);
        sent = Some(calls);
        store
    });
    (store, sent.unwrap())
}

fn text(id: i64, text: &str) -> Item {
    Item {
        id: ItemId(id),
        turn: None,
        at: 0,
        ended: None,
        status: Status::Running,
        content: Content::Text(text.into()),
        parts: vec![],
    }
}

fn transcript(items: Vec<Item>, more: bool) -> Reply {
    let page = Page {
        more: more.then(|| items[0].id.0),
        items,
        ..Page::default()
    };
    Reply::Opened(Transcript {
        page,
        ..Default::default()
    })
}

fn append(item: i64, at: u64, text: &str) -> ServerMsg {
    ServerMsg::Append(Append {
        thread: ONE,
        item: ItemId(item),
        at,
        text: text.into(),
    })
}

fn texts(open: &Entity<Conversation>, cx: &mut TestAppContext) -> Vec<String> {
    open.read_with(cx, |open, _| {
        let items = &open.transcript().unwrap().page.items;
        items
            .iter()
            .map(|i| match &i.content {
                Content::Text(text) => text.clone(),
                other => panic!("{other:?}"),
            })
            .collect()
    })
}

#[gpui::test]
fn a_conversation_follows_its_thread_until_nobody_holds_it(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let open = store.update(cx, |store, cx| store.conversation(ONE, cx));
    let same = store.update(cx, |store, cx| store.conversation(ONE, cx));
    assert_eq!(open, same);
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Open { thread: ONE });
    // The snapshot and what follows it can come in one batch.
    store.update(cx, |store, cx| {
        let opened = ServerMsg::Reply {
            id,
            result: Ok(transcript(vec![text(5, "a")], false)),
        };
        let batch = [opened, append(5, 1, "b"), append(5, 2, "c")];
        store.receive(batch.map(|msg| Event::Message(Box::new(msg))).into(), cx);
    });
    assert_eq!(texts(&open, cx), ["abc"]);
    assert!(sent.is_empty());

    drop((open, same));
    cx.run_until_parked();
    cx.update(|_| {});
    assert_eq!(next_call(&sent).1, Call::Close { thread: ONE });
}

#[gpui::test]
fn text_that_does_not_fit_opens_the_thread_again(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let open = store.update(cx, |store, cx| store.conversation(ONE, cx));
    let (id, _) = next_call(&sent);
    store.update(cx, |store, cx| {
        store.reply(id, Ok(transcript(vec![text(5, "a")], false)), cx);
        store.push(append(5, 9, "z"), cx);
        // Still from before the new snapshot.
        store.push(append(5, 10, "z"), cx);
    });
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Open { thread: ONE });
    assert!(sent.is_empty());
    store.update(cx, |store, cx| {
        store.reply(id, Ok(transcript(vec![text(5, "all of it")], false)), cx)
    });
    assert_eq!(texts(&open, cx), ["all of it"]);
}

#[gpui::test]
fn older_turns_are_asked_for_once(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let open = store.update(cx, |store, cx| store.conversation(ONE, cx));
    let (id, _) = next_call(&sent);
    store.update(cx, |store, cx| {
        store.reply(id, Ok(transcript(vec![text(50, "new")], true)), cx)
    });
    open.update(cx, |open, cx| {
        open.load_older(cx);
        open.load_older(cx);
    });
    let (id, call) = next_call(&sent);
    assert_eq!(
        call,
        Call::Older {
            thread: ONE,
            before: 50
        }
    );
    assert!(sent.is_empty());
    let page = Page {
        items: vec![text(5, "old")],
        ..Page::default()
    };
    store.update(cx, |store, cx| store.reply(id, Ok(Reply::Older(page)), cx));
    assert_eq!(texts(&open, cx), ["old", "new"]);
    open.update(cx, |open, cx| open.load_older(cx));
    assert!(sent.is_empty());
}

#[gpui::test]
fn a_new_connection_asks_for_everything_that_is_open(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let _open = store.update(cx, |store, cx| store.conversation(ONE, cx));
    next_call(&sent);
    let draft = Call::Draft {
        place: bc_proto::Place::Thread(ONE),
    };
    let answer = store.update(cx, |store, _| store.call(draft.clone()));
    store.update(cx, |store, cx| {
        store.receive(vec![Event::Down(Down::Lost("gone".into()))], cx);
    });
    assert_eq!(smol::block_on(answer), Err(CallFailed::Unanswered));
    let offline = store.update(cx, |store, _| store.call(draft));
    assert_eq!(smol::block_on(offline), Err(CallFailed::Offline));

    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |store, cx| store.receive(vec![Event::Up { send }], cx));
    assert_eq!(next_call(&sent).1, Call::Watch);
    assert_eq!(next_call(&sent).1, Call::Open { thread: ONE });
    assert!(sent.is_empty());
}

#[gpui::test]
fn a_feature_is_there_once_the_daemon_says_so(cx: &mut TestAppContext) {
    let store = cx.new(|_| Store::fake_connecting().0);
    let heard = Rc::new(Cell::new(0));
    let _listening = cx.update(|cx| {
        let heard = heard.clone();
        cx.subscribe(&store, move |_, event, _| {
            heard.set(heard.get() + usize::from(*event == StoreEvent::Features));
        })
    });
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |s, cx| {
        s.receive(vec![Event::Up { send }], cx);
        assert!(Feature::ALL.iter().all(|&feature| !s.has(feature)));
        let (id, call) = next_call(&sent);
        assert_eq!(call, Call::Watch);
        let shell = Shell {
            off: BTreeSet::from([Feature::Phone]),
            ..Shell::default()
        };
        s.reply(id, Ok(Reply::Shell(shell)), cx);
        assert!(s.has(Feature::Pictures) && !s.has(Feature::Phone));
    });
    assert_eq!(heard.get(), 1);
    store.update(cx, |s, cx| {
        s.push(ServerMsg::Off(BTreeSet::from([Feature::Pictures])), cx);
        assert!(s.has(Feature::Phone) && !s.has(Feature::Pictures));
        s.receive(vec![Event::Down(Down::Lost("gone".into()))], cx);
        assert!(s.has(Feature::Phone) && !s.has(Feature::Pictures));
    });
    assert_eq!(heard.get(), 2);
}

#[gpui::test]
fn it_watches_phones_once_and_nobody_is_here_without_a_connection(cx: &mut TestAppContext) {
    let (store, mut sent) = setup(cx);
    let phones = |here| Phones {
        access: Access::On { url: "u".into() },
        code: None,
        paired: vec![Phone {
            id: PhoneId(1),
            name: "iPhone".into(),
            paired: 1,
            seen: 2,
            here,
        }],
        reached: true,
    };
    let heard = Rc::new(Cell::new(0));
    let _listening = cx.update(|cx| {
        let heard = heard.clone();
        cx.subscribe(&store, move |_, event, _| {
            heard.set(heard.get() + usize::from(*event == StoreEvent::Phones));
        })
    });
    let known = |cx: &mut TestAppContext| store.read_with(cx, |s, _| s.phones().cloned());
    assert_eq!(known(cx), None);
    for here in [false, true] {
        store.update(cx, |s, cx| s.say_phones(phones(here), cx));
        assert_eq!(known(cx), Some(phones(here)));
        assert_eq!(next_watch(&sent), Some(phones(here)));
        assert!(sent.is_empty());
    }
    assert_eq!(heard.get(), 2);

    let down = || Event::Down(Down::Lost("gone".into()));
    for apart in [true, false] {
        store.update(cx, |s, cx| s.say_phones(phones(true), cx));
        let before = heard.get();
        let (send, now) = smol::channel::unbounded();
        let mut batch = vec![down()];
        if apart {
            store.update(cx, |s, cx| s.receive(std::mem::take(&mut batch), cx));
            assert_eq!(known(cx), None);
            // It is still away.
            store.update(cx, |s, cx| s.receive(vec![down()], cx));
        }
        batch.push(Event::Up { send });
        store.update(cx, |s, cx| s.receive(batch, cx));
        sent = now;
        assert_eq!(next_call(&sent).1, Call::Watch);
        // The daemon answers this at once.
        assert_eq!(next_watch(&sent), None);
        assert!(sent.is_empty());
        assert_eq!(known(cx), None);
        assert_eq!(heard.get(), before);
    }

    // On its way down the daemon refuses it. The next one is asked.
    let refusal = CallError {
        code: ErrorCode::Stopping,
        message: "It stops.".into(),
    };
    let id = store.read_with(cx, |s, _| s.last_call);
    store.update(cx, |s, cx| s.reply(id, Err(refusal), cx));
    assert!(sent.is_empty());
}

#[gpui::test]
fn older_turns_wait_for_the_snapshot_of_a_new_connection(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let open = store.update(cx, |store, cx| store.conversation(ONE, cx));
    let (id, _) = next_call(&sent);
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |store, cx| {
        store.reply(id, Ok(transcript(vec![text(50, "a")], true)), cx);
        let down = Event::Down(Down::Lost("gone".into()));
        store.receive(vec![down, Event::Up { send }], cx);
    });
    assert_eq!(next_call(&sent).1, Call::Watch);
    let (id, call) = next_call(&sent);
    assert_eq!(call, Call::Open { thread: ONE });
    open.update(cx, |open, cx| open.load_older(cx));
    assert!(sent.is_empty());
    store.update(cx, |store, cx| {
        store.reply(id, Ok(transcript(vec![text(90, "c")], true)), cx)
    });
    open.update(cx, |open, cx| open.load_older(cx));
    let older = Call::Older {
        thread: ONE,
        before: 90,
    };
    assert_eq!(next_call(&sent).1, older);
}

#[gpui::test]
fn a_refusal_reaches_the_caller(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let answer = store.update(cx, |store, _| {
        store.call(Call::ListFolder { path: "/x".into() })
    });
    let (id, _) = next_call(&sent);
    let error = CallError {
        code: ErrorCode::NotFound,
        message: "no /x".into(),
    };
    store.update(cx, |store, cx| store.reply(id, Err(error.clone()), cx));
    assert_eq!(smol::block_on(answer), Err(CallFailed::Refused(error)));
}

fn account(id: i64, agent: &str) -> Account {
    Account {
        modes: vec![],
        id: AccountId(id),
        name: "personal".into(),
        home: String::new(),
        engine: agent.to_lowercase(),
        agent: agent.into(),
        shares: true,
        signs_in: true,
        used: Some(true),
        present: true,
        models: vec![],
        model: None,
        effort: None,
        defaults: Defaults::default(),
        limited_until: None,
        mode: None,
        quota: None,
    }
}

#[gpui::test]
fn labels_name_the_agent_once_there_is_another(cx: &mut TestAppContext) {
    let (store, _sent) = setup(cx);
    let claude = account(1, "Claude");
    for (new, label) in [
        (claude.clone(), "personal"),
        (account(2, "Claude"), "personal"),
        (account(3, "Codex"), "Claude personal"),
    ] {
        store.update(cx, |store, cx| store.push(ServerMsg::Account(new), cx));
        assert_eq!(store.read_with(cx, |s, _| s.label(&claude)), label);
    }
}

#[gpui::test]
fn a_subagent_that_goes_on_is_an_event_and_only_the_counts_wake_all(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let open = store.update(cx, |store, cx| store.conversation(ONE, cx));
    let (id, _) = next_call(&sent);
    store.update(cx, |store, cx| {
        store.reply(id, Ok(transcript(vec![], false)), cx)
    });
    let (heard, woken) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let _listening = cx.update(|cx| {
        let (heard, woken) = (heard.clone(), woken.clone());
        [
            cx.subscribe(&open, move |_, event, _| {
                assert!(matches!(event, ConversationEvent::Subagents(_)));
                heard.set(heard.get() + 1);
            }),
            cx.observe(&open, move |_, _| woken.set(woken.get() + 1)),
        ]
    });
    let one = |line: &str, status| Subagent {
        id: ItemId(5),
        work: None,
        parent: None,
        account: None,
        engine: None,
        opened: None,
        title: String::new(),
        sort: String::new(),
        status,
        at: 0,
        ended: None,
        calls: 0,
        line: line.into(),
    };
    let runs = Status::Running;
    let steps = [
        (vec![one("", runs)], vec![], 1),
        (vec![one("Read a page", runs)], vec![], 1),
        (vec![one("Read a page", Status::Done)], vec![], 2),
        (vec![], vec![ItemId(5)], 3),
    ];
    for (n, (changed, removed, wakes)) in steps.into_iter().enumerate() {
        let news = Subagents {
            thread: ONE,
            changed: changed.clone(),
            removed,
        };
        let news = Event::Message(Box::new(ServerMsg::Subagents(news)));
        store.update(cx, |store, cx| store.receive(vec![news], cx));
        cx.run_until_parked();
        assert_eq!((heard.get(), woken.get()), (n + 1, wakes));
        let all = open.read_with(cx, |open, _| open.transcript().unwrap().subagents.clone());
        assert_eq!(all, changed);
    }
}

#[gpui::test]
fn suggestions_wait_for_permission_and_ignore_a_late_reply(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let found = Recent {
        path: "/work".into(),
        last: 1,
        repo: true,
    };
    let changes = Rc::new(Cell::new(0));
    let count = changes.clone();
    let _events = cx.update(|cx| {
        cx.subscribe(&store, move |_, event, _| {
            if *event == StoreEvent::Recent {
                count.set(count.get() + 1);
            }
        })
    });
    store.update(cx, |s, cx| {
        assert_eq!(s.search, None);
        assert_eq!(s.recent(), Some([].as_slice()));
        s.look_for_projects();
        assert!(sent.is_empty());
        s.push(ServerMsg::Search(true), cx);
        assert_eq!(s.recent(), None);
        let (id, Call::Recent) = next_call(&sent) else {
            panic!()
        };
        s.push(ServerMsg::Search(false), cx);
        s.look_for_projects();
        assert_eq!(s.recent(), Some([].as_slice()));
        assert!(sent.is_empty());
        s.push(ServerMsg::Search(true), cx);
        s.reply(id, Ok(Reply::Recent(vec![found.clone()])), cx);
        assert_eq!(s.recent(), None);
        let (id, Call::Recent) = next_call(&sent) else {
            panic!()
        };
        s.reply(id, Ok(Reply::Recent(vec![found.clone()])), cx);
        assert_eq!(s.recent(), Some([found].as_slice()));
    });
    assert_eq!(changes.get(), 4);
}

#[gpui::test]
fn a_reconnect_refreshes_suggestions_only_when_the_choice_changed(cx: &mut TestAppContext) {
    let (store, _) = setup(cx);
    let mut shell = Shell {
        search: Some(true),
        accounts: vec![account(1, "Claude"), account(2, "Codex")],
        ..Shell::default()
    };
    let reconnect = |shell: &Shell, refresh, cx: &mut TestAppContext| {
        let (send, sent) = smol::channel::unbounded();
        store.update(cx, |s, cx| {
            let down = Event::Down(Down::Lost("gone".into()));
            s.receive(vec![down, Event::Up { send }], cx);
            let (id, Call::Watch) = next_call(&sent) else {
                panic!()
            };
            next_watch(&sent);
            s.reply(id, Ok(Reply::Shell(shell.clone())), cx);
            if refresh {
                assert!(s.recent().is_none());
                let (id, Call::Recent) = next_call(&sent) else {
                    panic!()
                };
                s.reply(id, Ok(Reply::Recent(vec![])), cx);
            }
            assert_eq!(s.recent(), Some([].as_slice()));
            assert!(sent.is_empty());
        });
    };
    reconnect(&shell, true, cx);
    shell.accounts.reverse();
    shell.accounts[0].present = false;
    reconnect(&shell, false, cx);
    shell.accounts[0].used = Some(false);
    reconnect(&shell, true, cx);
    shell.search = Some(false);
    reconnect(&shell, false, cx);
}

#[gpui::test]
fn an_output_is_followed_once_for_as_long_as_somebody_holds_it(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let of = Follow {
        item: ItemId(5),
        whole: true,
    };
    let last = Follow { whole: false, ..of };
    let output = |of, cx: &mut TestAppContext| store.update(cx, |store, cx| store.output(of, cx));
    let news = |keep, text: &str| {
        Event::Message(Box::new(ServerMsg::Printed(Printed {
            of,
            before: 7,
            keep,
            text: text.into(),
            gone: false,
        })))
    };
    let one = output(of, cx);
    let other = output(of, cx);
    let line = output(last, cx);
    assert_eq!(next_call(&sent).1, Call::Follow(of));
    assert_eq!(next_call(&sent).1, Call::Follow(last));
    let events = vec![news(0, "one\n"), news(4, "two"), news(90, "lost")];
    store.update(cx, |store, cx| store.receive(events, cx));
    let has = |cx: &TestAppContext| other.read_with(cx, |o, _| (o.printed.clone(), o.before));
    assert_eq!(has(cx), (Some("one\ntwo".into()), 7));
    assert_eq!(line.read_with(cx, |o, _| o.printed.clone()), None);
    cx.update(|_| drop((one, line)));
    assert_eq!(next_call(&sent).1, Call::Unfollow(last));
    assert!(sent.is_empty());
    // A new connection has all of it again.
    let (send, sent) = smol::channel::unbounded();
    store.update(cx, |store, cx| {
        let down = Event::Down(Down::Lost("gone".into()));
        store.receive(vec![down, Event::Up { send }], cx);
    });
    assert_eq!(next_call(&sent).1, Call::Watch);
    assert_eq!(next_call(&sent).1, Call::Follow(of));
    store.update(cx, |store, cx| store.receive(vec![news(0, "three")], cx));
    assert_eq!(has(cx), (Some("three".into()), 7));
    // It goes and comes back in one step.
    let again = store.update(cx, |store, cx| {
        drop(other);
        store.output(of, cx)
    });
    assert_eq!(next_call(&sent).1, Call::Follow(of));
    cx.update(|_| drop(again));
    assert_eq!(next_call(&sent).1, Call::Unfollow(of));
    assert!(sent.is_empty());
}

type Lookouts = Rc<RefCell<Vec<Sender<Option<Millis>>>>>;

/// One for each time that the store began to look.
fn lookouts(store: &Entity<Store>, cx: &mut TestAppContext) -> Lookouts {
    let all = Lookouts::default();
    let kept = all.clone();
    let lookout = move || {
        let (tell, heard) = smol::channel::unbounded();
        kept.borrow_mut().push(tell);
        heard
    };
    store.update(cx, |s, cx| s.watch_away(Box::new(lookout), cx));
    all
}

fn say_access(store: &Entity<Store>, access: Access, cx: &mut TestAppContext) {
    let phones = Phones {
        access,
        code: None,
        paired: vec![],
        reached: false,
    };
    store.update(cx, |s, cx| s.say_phones(phones, cx));
}

fn on() -> Access {
    Access::On { url: "u".into() }
}

/// What it says to a new daemon after it asked for the lists and the phones.
fn reconnect(store: &Entity<Store>, cx: &mut TestAppContext) -> Receiver<Vec<u8>> {
    let (send, sent) = smol::channel::unbounded();
    let down = Event::Down(Down::Lost("gone".into()));
    store.update(cx, |s, cx| s.receive(vec![down, Event::Up { send }], cx));
    assert_eq!(next_call(&sent).1, Call::Watch);
    assert_eq!(next_watch(&sent), None);
    sent
}

#[gpui::test]
fn it_says_when_the_person_comes_or_goes_and_tells_a_new_daemon(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    // The daemon can be faster than the first frame.
    say_access(&store, on(), cx);
    let all = lookouts(&store, cx);
    assert_eq!(next_watch(&sent).unwrap().access, on());
    let tell = |since, cx: &mut TestAppContext| {
        all.borrow()[0].send_blocking(since).unwrap();
        cx.run_until_parked();
    };
    let heard = Rc::new(Cell::new(0));
    let _listening = cx.update(|cx| {
        let (events, draws) = (heard.clone(), heard.clone());
        [
            cx.subscribe(&store, move |_, _, _| events.set(events.get() + 1)),
            cx.observe(&store, move |_, _| draws.set(draws.get() + 1)),
        ]
    });
    for since in [None, Some(42_000)] {
        tell(since, cx);
        assert_eq!(next_call(&sent).1, Call::Away { since });
        tell(since, cx);
        assert!(sent.is_empty());
    }
    assert_eq!(heard.get(), 0);

    let since = Some(42_000);
    let sent = reconnect(&store, cx);
    assert_eq!(next_call(&sent).1, Call::Away { since });
    say_access(&store, on(), cx);
    assert_eq!(all.borrow().len(), 1);
    tell(None, cx);
    assert_eq!(next_call(&sent).1, Call::Away { since: None });

    // Without it nobody would hear of the end of a turn again.
    let before = now();
    all.borrow_mut().clear();
    cx.run_until_parked();
    let (_, gone) = next_call(&sent);
    assert!(
        matches!(gone, Call::Away { since: Some(at) } if (before..=now()).contains(&at)),
        "{gone:?}"
    );
    assert_eq!(next_call(&reconnect(&store, cx)).1, gone);
}

#[gpui::test]
fn a_desktop_that_cannot_tell_is_asked_once(cx: &mut TestAppContext) {
    let (store, sent) = setup(cx);
    let all = lookouts(&store, cx);
    say_access(&store, on(), cx);
    assert_eq!(all.borrow_mut().drain(..).count(), 1);
    cx.run_until_parked();
    next_watch(&sent);
    assert!(sent.is_empty());
    let sent = reconnect(&store, cx);
    say_access(&store, on(), cx);
    next_watch(&sent);
    assert!(sent.is_empty() && all.borrow().is_empty());
}

#[gpui::test]
fn nobody_looks_for_the_person_while_phones_may_not_come_in(cx: &mut TestAppContext) {
    let (store, _) = setup(cx);
    let all = lookouts(&store, cx);
    let sent = reconnect(&store, cx);
    assert!(all.borrow().is_empty());
    say_access(&store, Access::Off, cx);
    assert!(all.borrow().is_empty());
    let blocked = Access::Blocked { why: "w".into() };
    for time in 0..2 {
        for access in [Access::Opening, on(), blocked.clone()] {
            say_access(&store, access, cx);
            assert_eq!(all.borrow().len(), time + 1);
        }
        let tell = all.borrow()[time].clone();
        tell.send_blocking(None).unwrap();
        cx.run_until_parked();
        assert_eq!(next_call(&sent).1, Call::Away { since: None });
        say_access(&store, Access::Off, cx);
        cx.run_until_parked();
        assert!(tell.is_closed());
        while !sent.is_empty() {
            next_watch(&sent);
        }
    }
    let sent = reconnect(&store, cx);
    assert!(sent.is_empty());
}
