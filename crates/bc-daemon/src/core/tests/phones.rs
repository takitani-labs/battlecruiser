use super::subagents::{agent, ended, markdown};
use super::*;
use crate::core::phones::{AtDoor, Known, Paired, hash, hash_code};
use std::net::IpAddr;

const MINUTE: Millis = 60_000;

fn url() -> Access {
    Access::On {
        url: "https://desk.tail1234.ts.net:7447".into(),
    }
}

/// Switched on, and the port is open.
fn on() -> Core {
    let mut c = done();
    let out = c.ask(PhoneCall::Allow { on: true });
    assert!(out.iter().any(|o| matches!(o, Out::Phones(true))));
    c.apply(Input::Phone(AtDoor::Access(url())));
    c
}

impl Core {
    fn ask(&mut self, call: PhoneCall) -> Vec<Out> {
        self.call_as(1, Call::Phone { call })
    }
    fn state(&mut self) -> Phones {
        match reply(self.ask(PhoneCall::Watch { known: None }), 1) {
            Ok(Reply::Phones(phones)) => phones,
            other => panic!("{other:?}"),
        }
    }
    fn code(&mut self) -> PairingCode {
        match reply(self.ask(PhoneCall::Pair), 1) {
            Ok(Reply::PairingCode(code)) => code,
            other => panic!("{other:?}"),
        }
    }
    fn try_code(&mut self, code: &str) -> Paired {
        self.try_from(1, code)
    }
    fn try_from(&mut self, device: u8, code: &str) -> Paired {
        let (answer, _) = oneshot::channel();
        let pair = AtDoor::Pair {
            code: hash_code(code),
            name: "iPhone",
            from: IpAddr::from([100, 64, 0, device]),
            answer,
        };
        let out = self.apply(Input::Phone(pair)).into_iter();
        let mut paired = out.filter_map(|o| match o {
            Out::Paired(_, paired) => Some(paired),
            _ => None,
        });
        paired.next().unwrap()
    }
    fn who(&mut self, token: &str) -> Option<Known> {
        let (answer, _) = oneshot::channel();
        let out = self.apply(Input::Phone(AtDoor::Who(hash(token), answer)));
        let mut known = out.iter().filter_map(|o| match o {
            Out::Known(_, phone) => Some(*phone),
            _ => None,
        });
        known.next().unwrap()
    }
    /// Returns what it shows from now on.
    fn paired(&mut self) -> [String; 2] {
        let code = self.code().code;
        let Paired::In { token, secret } = self.try_code(&code) else {
            panic!()
        };
        [token, secret]
    }
    fn hello(&mut self, client: Client, phone: i64) -> bool {
        let out = self.apply(Input::Phone(AtDoor::Hello(client, PhoneId(phone))));
        !out.iter()
            .any(|o| matches!(o, Out::Drop(id) if *id == client))
    }
}

fn dropped(out: &[Out]) -> Vec<Client> {
    let dropped = out.iter().filter_map(|o| match o {
        Out::Drop(client) => Some(*client),
        _ => None,
    });
    dropped.collect()
}

/// Who is told of phones, for which call, and what.
fn replies(out: &[Out]) -> Vec<(Vec<Client>, u64, Phones)> {
    let all = out.iter().filter_map(|o| match o {
        Out::Send(to, m) => match m.as_ref() {
            ServerMsg::Reply {
                id,
                result: Ok(Reply::Phones(phones)),
            } => Some((to.clone(), *id, phones.clone())),
            _ => None,
        },
        _ => None,
    });
    all.collect()
}

#[test]
fn a_code_ends_after_five_minutes_or_five_guesses() {
    let mut c = on();
    let code = c.code();
    assert_eq!(code.until, c.now + 5 * MINUTE);
    assert_eq!(c.state().code, Some(code.until));
    c.batch(code.until - 2, vec![]).unwrap();
    assert!(matches!(c.try_code(&code.code), Paired::In { .. }));

    let code = c.code();
    c.batch(code.until - 1, vec![]).unwrap();
    assert!(matches!(c.try_code(&code.code), Paired::NoCode));
    assert_eq!(c.state().code, None);

    let code = c.code();
    for _ in 0..4 {
        assert!(matches!(c.try_code("2222-2222"), Paired::Wrong));
    }
    assert!(matches!(c.try_code(&code.code), Paired::In { .. }));
    let code = c.code();
    for _ in 0..5 {
        assert!(matches!(c.try_code("2222-2222"), Paired::Wrong));
    }
    assert!(matches!(c.try_code(&code.code), Paired::NoCode));
    assert_eq!(c.state().paired.len(), 2);
    // What one device guesses keeps nobody else out.
    assert_eq!(c.state().code, Some(code.until));
    assert!(matches!(c.try_from(2, &code.code), Paired::In { .. }));
    assert!(matches!(c.try_from(3, &code.code), Paired::NoCode));
    let code = c.code();
    assert!(matches!(c.try_code(&code.code), Paired::In { .. }));
}

#[test]
fn a_code_needs_an_open_door_and_ends_with_it() {
    let mut c = done();
    assert_eq!(c.state().access, Access::Off);
    let pair = || Call::Phone {
        call: PhoneCall::Pair,
    };
    assert_eq!(c.err(pair()), ErrorCode::Gone);
    let mut c = on();
    let code = c.code().code;
    let why = "Tailscale is not connected on this computer.".to_owned();
    let blocked = Access::Blocked { why };
    c.apply(Input::Phone(AtDoor::Access(blocked.clone())));
    let state = c.state();
    assert_eq!((state.access, state.code), (blocked, None));
    assert_eq!(c.err(pair()), ErrorCode::Gone);
    c.apply(Input::Phone(AtDoor::Access(url())));
    assert!(matches!(c.try_code(&code), Paired::NoCode));
    // A door that opens after somebody closed it is not open.
    c.ask(PhoneCall::Allow { on: false });
    c.apply(Input::Phone(AtDoor::Access(url())));
    assert_eq!(c.state().access, Access::Off);
}

#[test]
fn codes_and_tokens_differ_and_do_not_show() {
    let mut c = on();
    let mut seen = HashSet::new();
    for _ in 0..500 {
        let code = c.code();
        assert!(!format!("{:?}", Reply::PairingCode(code.clone())).contains(&code.code));
        assert_eq!(code.code.len(), 9);
        assert!(seen.insert(code.code));
    }
    let pairs: Vec<_> = (0..500).map(|_| c.paired()).collect();
    let all: HashSet<_> = pairs.iter().flatten().collect();
    assert_eq!(all.len(), 1000);
    assert!(all.iter().all(|secret| secret.len() == 64));
    let kept: Vec<Vec<u8>> = {
        let both = "SELECT token FROM phones UNION SELECT secret FROM phones";
        let mut all = c.db.prepare(both).unwrap();
        let rows = all.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Sql<_>>().unwrap()
    };
    assert_eq!(kept.len(), 1000);
    for [token, secret] in &pairs {
        assert!(!kept.iter().any(|kept| kept == token.as_bytes()));
        assert!(!kept.iter().any(|kept| kept == secret.as_bytes()));
        assert_eq!(c.who(token).unwrap().secret, hash(secret));
        assert_eq!(c.who(secret), None);
    }
    assert_eq!(c.who(""), None);
    assert_eq!(c.state().paired.len(), 500);
}

#[test]
fn a_window_hears_of_phones_when_something_is_different() {
    let mut c = on();
    let known = c.state();
    let watch = |known: &Phones| PhoneCall::Watch {
        known: Some(known.clone()),
    };
    assert!(c.ask(watch(&known)).is_empty(), "nothing is different yet");
    let out = c.ev(Event::Background(vec!["work".into()]));
    assert!(replies(&out).is_empty(), "this is not about phones");
    // Another window asks for a code.
    let pair = Call::Phone {
        call: PhoneCall::Pair,
    };
    let out = c.apply(Input::Call(Token(2, 5), pair));
    let [(to, id, now)] = &replies(&out)[..] else {
        panic!()
    };
    assert_eq!((&to[..], *id), (&[1][..], 1));
    assert!(now.code.is_some() && known.code.is_none());

    // The next call of a window answers the one before, so that none is forgotten.
    assert!(c.ask(watch(now)).is_empty());
    let call = watch(now);
    let out = c.call_as(2, Call::Phone { call });
    assert_eq!(replies(&out)[0].1, 1);
    // One that left is not waited for.
    c.apply(Input::Gone(1));
    let out = c.apply(Input::Call(
        Token(2, 6),
        Call::Phone {
            call: PhoneCall::Pair,
        },
    ));
    assert!(replies(&out).is_empty());
}

#[test]
fn a_phone_that_stays_is_no_news() {
    let mut c = on();
    c.paired();
    c.paired();
    let watch = |known: &Phones| PhoneCall::Watch {
        known: Some(known.clone()),
    };
    assert!(c.hello(100, 1) && c.phones_due());
    c.note_phones();
    let known = c.state();
    assert!(known.paired[0].here);
    assert!(c.ask(watch(&known)).is_empty());
    let told = |c: &mut Core, minutes, input| {
        let out = c.batch(c.now + minutes * MINUTE, vec![input]).unwrap();
        if c.phones_due() {
            c.note_phones();
        }
        replies(&out)
    };
    let seen = |client| Input::Call(Token(client, 1), Call::Open { thread: T });
    for hour in 0..48 {
        // Its page is open twice for a while, and the older one goes first.
        let (old, new) = (100 + hour, 101 + hour);
        assert_eq!(told(&mut c, 20, seen(old)), []);
        let hello = Input::Phone(AtDoor::Hello(new, PhoneId(1)));
        assert_eq!(told(&mut c, 20, hello), [], "hour {hour}");
        assert_eq!(told(&mut c, 20, Input::Gone(old)), [], "hour {hour}");
    }
    assert_eq!(c.state(), known);

    // Another one comes for the first time, and all that are here are written down.
    let hello = Input::Phone(AtDoor::Hello(200, PhoneId(2)));
    assert!(c.ask(watch(&known)).is_empty());
    let [(to, _, now)] = &told(&mut c, 1, hello)[..] else {
        panic!()
    };
    assert_eq!(to, &[1]);
    assert_eq!(now.paired[0], known.paired[0]);
    assert!(now.paired[1].here);
    assert!(c.ask(watch(now)).is_empty(), "there is nothing to add");

    let [(_, _, now)] = &told(&mut c, 1, Input::Gone(148))[..] else {
        panic!()
    };
    assert!(!now.paired[0].here);
    assert_eq!(now.paired[0].seen, c.now);
}

#[test]
fn nobody_is_here_unless_the_door_is_open() {
    let blocked = Access::Blocked { why: "why".into() };
    let phone = |access| Input::Phone(AtDoor::Access(access));
    let allow = |on| {
        let call = PhoneCall::Allow { on };
        Input::Call(Token(1, 1), Call::Phone { call })
    };
    for (closes, access) in [
        (vec![phone(blocked.clone())], blocked.clone()),
        (vec![allow(false)], Access::Off),
        (vec![allow(false), allow(true)], Access::Opening),
        (vec![phone(url())], url()),
    ] {
        let mut c = on();
        c.paired();
        assert!(c.hello(100, 1) && c.state().paired[0].here);
        let came = c.now;
        for input in closes {
            c.apply(input);
        }
        if access != url() {
            assert!(!c.hello(101, 1), "{access:?}");
        }
        let state = c.state();
        assert_eq!(state.access, access);
        assert!(!state.paired[0].here, "{access:?}");
        assert!(state.paired[0].seen > came, "{access:?}");
    }
}

#[test]
fn a_phone_is_here_until_it_is_forgotten_or_the_door_closes() {
    let mut c = on();
    let [[first, _], [second, _]] = [c.paired(), c.paired()];
    let [a, b] = [c.who(&first), c.who(&second)].map(|known| known.unwrap().phone.0);
    assert!(c.hello(100, a) && c.hello(101, a) && c.hello(102, b));
    assert!(!c.hello(103, 99), "there is no such phone");
    let here = |c: &mut Core| c.state().paired.iter().map(|p| p.here).collect::<Vec<_>>();
    assert_eq!(here(&mut c), [true, true]);
    c.batch(c.now + 10 * MINUTE, vec![Input::Gone(100)])
        .unwrap();
    assert_eq!(here(&mut c), [true, true], "it has another connection");
    let before = c.now;
    c.apply(Input::Gone(102));
    let state = c.state();
    assert_eq!(state.paired[1].seen, before + 1);
    assert!(!state.paired[1].here);

    c.apply(Input::Call(Token(101, 1), Call::Watch));
    for (place, heard) in [(Place::Thread(T), true), (Place::NewIn(P), false)] {
        let (was, prompt) = (Prompt::default(), "later".into());
        let out = c.call_as(1, Call::SaveDraft { place, was, prompt });
        let hears = out.iter().any(|o| match o {
            Out::Send(to, m) => to.contains(&101) && matches!(**m, ServerMsg::Draft { .. }),
            _ => false,
        });
        assert_eq!(hears, heard, "a phone starts no threads");
    }

    let forget = |id| PhoneCall::Forget { phone: PhoneId(id) };
    assert_eq!(dropped(&c.ask(forget(a))), [101]);
    assert_eq!(c.who(&first), None);
    assert!(!c.hello(104, a), "it was forgotten since it showed itself");
    assert_eq!(c.err(Call::Phone { call: forget(a) }), ErrorCode::NotFound);

    assert!(c.hello(105, b));
    let out = c.ask(PhoneCall::Allow { on: false });
    assert_eq!(dropped(&out), [105]);
    assert!(out.iter().any(|o| matches!(o, Out::Phones(false))));
    assert!(!c.hello(106, b), "the door closed since");
    let again = c.ask(PhoneCall::Allow { on: false });
    assert!(!again.iter().any(|o| matches!(o, Out::Phones(_))));
    assert_eq!(c.state().paired.len(), 1, "who is paired stays");
    // A new phone does not get the number of one that was forgotten.
    c.ask(PhoneCall::Allow { on: true });
    c.apply(Input::Phone(AtDoor::Access(url())));
    let [third, _] = c.paired();
    assert_eq!(c.who(&third).unwrap().phone, PhoneId(3));
}

#[test]
fn it_is_known_whether_anybody_got_through_to_the_door() {
    let mut c = on();
    c.paired();
    assert!(!c.state().reached);
    c.apply(Input::Phone(AtDoor::Reached));
    assert!(c.state().reached);
    c.apply(Input::Phone(AtDoor::Access(url())));
    assert!(!c.state().reached, "this may be another address");
    assert!(c.hello(100, 1));
    c.apply(Input::Phone(AtDoor::Access(url())));
    assert!(c.state().reached, "a phone was here before");
}

#[test]
fn a_phone_that_comes_and_goes_writes_nothing() {
    let mut c = on();
    c.paired();
    let changes = |c: &Core| -> i64 {
        c.db.query_row("SELECT total_changes()", [], |r| r.get(0))
            .unwrap()
    };
    let paired = c.state().paired[0].paired;
    assert_eq!(c.state().paired[0].seen, paired, "never");
    let before = changes(&c);
    for client in 100..150 {
        assert!(c.hello(client, 1));
        c.apply(Input::Gone(client));
    }
    assert_eq!(changes(&c), before);
    let seen = c.state().paired[0].seen;
    assert_eq!(seen, c.now - 1);

    // What became of it is written the first time, once a day after that, and at the end.
    let kept = |c: &Core| -> Millis {
        c.db.query_row("SELECT seen FROM phones", [], |r| r.get(0))
            .unwrap()
    };
    assert!(c.phones_due());
    c.note_phones();
    assert_eq!(kept(&c), seen);
    assert!(c.hello(200, 1) && !c.phones_due());
    let next = c.now + 24 * 60 * MINUTE;
    c.batch(next, vec![Input::Gone(200)]).unwrap();
    assert!(c.hello(201, 1) && c.phones_due());
    c.batch(next + MINUTE, vec![]).unwrap();
    c.note_phones();
    assert_eq!(kept(&c), next + MINUTE, "it is still here");
    let Core { db, now, .. } = c;
    let mut c = Core::new(db, "test".into(), now).unwrap();
    c.batch(now, vec![Input::Hello(1, PROTO)]).unwrap();
    assert_eq!(c.state().paired[0].seen, next + MINUTE);

    let forget = PhoneCall::Forget { phone: PhoneId(1) };
    c.ask(forget);
    c.note_phones();
    assert_eq!(c.state().paired.len(), 0);
}

#[test]
fn what_a_phone_took_back_goes_with_the_phone() {
    let mut c = on();
    c.paired();
    c.paired();
    assert!(c.hello(100, 1) && c.hello(101, 2));
    for (client, n) in [(100, 2), (101, 3), (1, 4), (100, 5)] {
        let out = c.apply(Input::Call(Token(client, 1), send(n, A)));
        assert!(reply(out, 1).is_ok());
    }
    let back = |c: &mut Core, n| {
        c.ev(Event::Unread(req(n)));
        c.ok(take(n));
    };
    let kept = |c: &Core| -> i64 {
        let count = "SELECT count(*) FROM taken_back";
        c.db.query_row(count, [], |r| r.get(0)).unwrap()
    };
    for n in [2, 3, 4] {
        back(&mut c, n);
    }
    assert_eq!(kept(&c), 3);
    c.ask(PhoneCall::Forget { phone: PhoneId(1) });
    assert_eq!(kept(&c), 2);
    back(&mut c, 5);
    assert_eq!(kept(&c), 2, "nor is one kept that it sent before");
    for n in [3, 4] {
        assert_eq!(c.err(send(n, A)), ErrorCode::Gone);
    }
}

#[test]
fn a_phone_sees_the_call_of_a_subagent_and_not_what_was_done_in_it() {
    const PHONE: Client = 50;
    let mut c = on();
    let [token, _] = c.paired();
    let phone = c.who(&token).unwrap().phone.0;
    assert!(c.hello(PHONE, phone));
    c.ok(send(2, A));
    c.ev(begin());
    c.ev(agent(1, None, "outer"));
    let ask = |c: &mut Core, call| reply(c.apply(Input::Call(Token(PHONE, 7), call)), 7);
    let Ok(Reply::Opened(mut seen)) = ask(&mut c, Call::Open { thread: T }) else {
        panic!()
    };
    assert_eq!(seen.subagents, []);
    let mut heard = vec![];
    for event in [
        agent(2, Some(1), "inner"),
        ended(1, Status::Done, vec![markdown("look"), markdown("report")]),
    ] {
        for out in c.ev(event) {
            let Out::Send(to, message) = out else {
                continue;
            };
            match *message {
                ServerMsg::Subagents(_) => heard.extend(to),
                ServerMsg::Change(change) if to.contains(&PHONE) => seen.apply(change),
                _ => {}
            }
        }
    }
    assert_eq!(heard, [1, 1], "the window has the list");
    let [outer, inner] = [0, 1].map(|i| c.current().subagents[i].id);
    let call = seen.page.items.iter().find(|item| item.id == outer);
    assert_eq!(call.unwrap().parts.len(), 2);
    let body = |item, part| Call::Body { item, part };
    let report = ask(&mut c, body(outer, 1));
    assert_eq!(report, Ok(Reply::Body("report".into())));

    let thread = ThreadId(outer.0);
    for call in [
        Call::Open { thread },
        Call::Older { thread, before: 1 },
        body(inner, 0),
    ] {
        let denied = ask(&mut c, call.clone()).unwrap_err();
        assert_eq!(denied.code, ErrorCode::Denied, "{call:?}");
        c.ok(call);
    }
    // The door lets only what a phone may ask for through. This is a call that somebody adds there without a thought.
    let session = "old".to_owned();
    for call in [
        Call::Changes { thread },
        Call::Tabs,
        Call::KeepTab { id: "tab".into() },
        Call::Sessions,
        Call::Continue {
            engine: "test".into(),
            session,
            folder: None,
            title: None,
        },
    ] {
        assert_eq!(ask(&mut c, call).unwrap_err().code, ErrorCode::Denied);
    }
}

#[test]
fn a_phone_is_not_told_the_models() {
    const PHONE: Client = 50;
    let mut c = on();
    let [token, _] = c.paired();
    let phone = c.who(&token).unwrap().phone.0;
    assert!(c.hello(PHONE, phone));
    let models = |c: &mut Core, client| {
        let out = c.apply(Input::Call(Token(client, 7), Call::Watch));
        let Ok(Reply::Shell(shell)) = reply(out, 7) else {
            panic!()
        };
        shell.accounts[0].models.len()
    };
    for client in [1, PHONE] {
        models(&mut c, client);
    }
    let mut model = Model {
        id: "m".into(),
        name: "m".into(),
        efforts: vec![],
        efforts_later: true,
        effort: None,
        ultracode: false,
    };
    c.ok(send(2, A));
    let mut heard = vec![];
    let news = [Event::Models(vec![model.clone()]), {
        model.efforts_later = false;
        Event::Model(model)
    }];
    for event in news {
        for out in c.ev(event) {
            if let Out::Send(to, message) = out
                && let ServerMsg::Account(account) = *message
            {
                heard.push((to.contains(&PHONE), account.models.len()));
            }
        }
    }
    assert_eq!(heard, [(false, 1), (true, 0), (false, 1), (true, 0)]);
    assert_eq!(models(&mut c, PHONE), 0);
    assert_eq!(models(&mut c, 1), 1);
}

#[test]
fn a_phone_is_not_told_what_runs_in_a_shell() {
    const PHONE: Client = 50;
    let mut c = on();
    let [token, _] = c.paired();
    let phone = c.who(&token).unwrap().phone.0;
    assert!(c.hello(PHONE, phone));
    let told = |out: Vec<Out>| -> Vec<Client> {
        let programs = out.into_iter().filter_map(|out| match out {
            Out::Send(to, message) if matches!(*message, ServerMsg::Program { .. }) => Some(to),
            _ => None,
        });
        programs.flatten().collect()
    };
    let watch = |client| Input::Call(Token(client, 7), Call::Watch);
    c.apply(Input::Program(T, true));
    assert!(told(c.apply(watch(PHONE))).is_empty());
    assert_eq!(told(c.apply(watch(1))), [1]);
    for runs in [false, true] {
        assert_eq!(told(c.apply(Input::Program(T, runs))), [1]);
    }
}

/// Every row of every table there was.
fn rows(db: &Connection) -> Vec<String> {
    let mut all = vec![];
    let tables = "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'phone%' \
                  AND name NOT IN ('sqlite_sequence','taken_back') ORDER BY name";
    let mut tables = db.prepare(tables).unwrap();
    let tables = tables.query_map([], |r| r.get::<_, String>(0)).unwrap();
    for table in tables.map(Result::unwrap) {
        let mut read = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let names = read.column_names().enumerate();
        let old: Vec<_> = names.filter(|(_, name)| *name != "phone").collect();
        let old: Vec<_> = old.into_iter().map(|(i, _)| i).collect();
        let read = read.query_map([], |r| {
            old.iter()
                .map(|i| r.get::<_, rusqlite::types::Value>(*i))
                .collect::<Sql<Vec<_>>>()
        });
        all.extend(
            read.unwrap()
                .map(|row| format!("{table} {:?}", row.unwrap())),
        );
    }
    all
}

#[test]
fn what_was_there_before_phones_stays_and_the_door_is_closed() {
    let mut c = started();
    c.ev(Event::Session("session".into()));
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(text(1, "olá", Status::Done));
    c.ev(asked("approval"));
    c.ok(send(2, A));
    c.ok(Call::SaveDraft {
        place: Place::Thread(T),
        was: Prompt::default(),
        prompt: "to be sent".into(),
    });
    let Core { mut db, now, .. } = c;
    db.execute_batch(
        "DROP TABLE taken_back; DROP TABLE phones; DROP TABLE phone_access;
         ALTER TABLE pending DROP COLUMN phone;",
    )
    .unwrap();
    db.pragma_update(None, "user_version", 3).unwrap();
    let before = rows(&db);
    assert!(before.len() > 8, "{before:?}");
    db::migrate(&mut db, 3, 4).unwrap();
    assert_eq!(rows(&db), before);
    let mut c = Core::new(db, "test".into(), now).unwrap();
    let out = c.batch(now, vec![Input::Hello(1, PROTO)]).unwrap();
    assert!(!out.iter().any(|o| matches!(o, Out::Phones(_))));
    let state = c.state();
    assert_eq!((state.access, state.paired.len()), (Access::Off, 0));
    assert_eq!(c.current().page.items.len(), 2);
}

#[test]
fn machines_are_unavailable_to_a_paired_phone() {
    use bc_proto::machines::{Agent, Transfer};

    let mut c = on();
    c.paired();
    assert!(c.hello(50, 1));
    let ask = |c: &mut Core, call| reply(c.apply(Input::Call(Token(50, 1), call)), 1);
    ask(&mut c, Call::Watch).unwrap();
    for call in [
        Call::MachineLoad,
        Call::CheckOn {
            thread: T,
            machine: "builder".into(),
        },
        Call::ExportThread { thread: T },
        Call::ImportThread {
            project: P,
            account: A,
            transfer: Box::new(Transfer {
                agent: Agent {
                    engine: "claude".into(),
                    default_mode: None,
                    mode: None,
                },
                base: String::new(),
                title: String::new(),
                messages: Vec::new(),
                changes: Default::default(),
            }),
        },
    ] {
        assert_eq!(ask(&mut c, call).unwrap_err().code, ErrorCode::Denied);
    }
}

#[test]
fn a_phone_cannot_see_or_change_the_switches() {
    let mut c = on();
    c.paired();
    assert!(c.hello(50, 1));
    c.ok(Call::Watch);
    let switch = Call::Switch {
        stop: false,
        feature: Feature::Pictures,
        on: false,
    };
    let ask = |c: &mut Core, call| reply(c.apply(Input::Call(Token(50, 1), call)), 1);
    ask(&mut c, Call::Watch).unwrap();
    for call in [
        Call::AgentHint,
        Call::SetAgentHint(AgentHint::default()),
        Call::SetSkill(Skill::Yamato.usual()),
        Call::SetApproach {
            thread: T,
            approach: Approach::Alone,
        },
    ] {
        assert_eq!(ask(&mut c, call).unwrap_err().code, ErrorCode::Denied);
    }
    assert_eq!(
        ask(&mut c, switch.clone()).unwrap_err().code,
        ErrorCode::Denied
    );
    let out = c.call_as(2, switch);
    assert!(
        matches!(&out[..], [Out::Send(to, msg), _] if to == &[1] && matches!(**msg, ServerMsg::Off(_)))
    );
    let Reply::Shell(shell) = ask(&mut c, Call::Watch).unwrap() else {
        panic!()
    };
    assert!(shell.off.is_empty());
    assert!(shell.skills.is_empty());
}

#[test]
fn only_the_listening_window_gets_sound_levels() {
    let mut c = on();
    c.paired();
    assert!(c.hello(50, 1));
    for client in [1, 2, 50] {
        c.apply(Input::Call(Token(client, 1), Call::Watch));
    }
    let level = |client, listen| Input::SoundLevel(Token(client, listen), 103);
    c.call_as(2, Call::Listen);
    assert!(matches!(
        &c.apply(level(1, 2))[..],
        [Out::Send(to, msg)] if to == &[1] && **msg == ServerMsg::SoundLevel { listen: 2, level: 103 }
    ));
    assert!(c.apply(level(50, 2)).is_empty());
    assert!(c.apply(level(2, 2)).is_empty());
    c.call_as(3, Call::StopListening { keep: true });
    assert!(c.apply(level(1, 2)).is_empty());
    c.call_as(4, Call::Listen);
    c.apply(Input::Answer(Token(1, 4), Err(error(ErrorCode::Busy))));
    assert!(c.apply(level(1, 4)).is_empty());
    c.call_as(5, Call::Listen);
    c.call_as(6, Call::Hear);
    c.apply(Input::Answer(Token(1, 6), Err(error(ErrorCode::Gone))));
    assert!(c.apply(level(1, 5)).is_empty());
    c.call_as(7, Call::Listen);
    c.apply(Input::Gone(1));
    assert!(c.apply(level(1, 7)).is_empty());
}

#[test]
fn a_duplicate_listen_and_late_levels_cannot_replace_the_current_recording() {
    let mut c = on();
    c.ok(Call::Watch);
    let level = |listen| Input::SoundLevel(Token(1, listen), 103);
    c.call_as(2, Call::Listen);
    c.apply(Input::Answer(Token(1, 2), Ok(Reply::Done)));
    c.call_as(3, Call::Hear);
    c.call_as(4, Call::Listen);
    assert!(c.apply(level(4)).is_empty());
    c.apply(Input::Answer(Token(1, 4), Err(error(ErrorCode::Busy))));
    assert!(matches!(
        &c.apply(level(2))[..],
        [Out::Send(to, msg)] if to == &[1] && **msg == ServerMsg::SoundLevel { listen: 2, level: 103 }
    ));

    c.call_as(5, Call::StopListening { keep: false });
    c.call_as(6, Call::Listen);
    c.apply(Input::Answer(Token(1, 3), Err(error(ErrorCode::Gone))));
    assert!(c.apply(level(2)).is_empty());
    assert!(matches!(
        &c.apply(level(6))[..],
        [Out::Send(to, msg)] if to == &[1] && **msg == ServerMsg::SoundLevel { listen: 6, level: 103 }
    ));
    c.call_as(7, Call::Hear);
    let heard = Reply::Heard {
        text: "Done.".into(),
        translated: None,
    };
    c.apply(Input::Answer(Token(1, 7), Ok(heard)));
    assert!(c.apply(level(6)).is_empty());
}

#[test]
fn a_phone_sends_what_was_said_and_hears_when_it_cannot() {
    let mut c = on();
    c.paired();
    assert!(c.hello(50, 1));
    c.ok(Call::Watch);
    let ask = |c: &mut Core, call| c.apply(Input::Call(Token(50, 1), call));
    let samples = String::new;
    let write = || Call::WriteDown { samples: samples() };
    let off = |c: &mut Core| match reply(ask(c, Call::Watch), 1) {
        Ok(Reply::Shell(shell)) => shell.off,
        other => panic!("{other:?}"),
    };
    assert!(off(&mut c).is_empty());
    assert!(matches!(
        &ask(&mut c, write())[..],
        [Out::Dictate(Token(50, 1), _)]
    ));
    for call in [
        Call::Listen,
        Call::Hear,
        Call::StopListening { keep: true },
        Call::Dictation,
        Call::DictateWith(Dictation::default()),
    ] {
        let denied = reply(ask(&mut c, call), 1).unwrap_err();
        assert_eq!(denied.code, ErrorCode::Denied);
    }
    let only = BTreeSet::from([Feature::Dictation]);
    for on in [false, true] {
        for feature in [Feature::Pictures, Feature::Dictation] {
            let out = c.call_as(
                2,
                Call::Switch {
                    feature,
                    on,
                    stop: false,
                },
            );
            let heard = out.iter().filter_map(|o| match o {
                Out::Send(to, msg) if to.contains(&50) => Some((**msg).clone()),
                _ => None,
            });
            let heard: Vec<_> = heard.collect();
            match feature {
                Feature::Dictation if on => {
                    assert_eq!(heard, [ServerMsg::Off(BTreeSet::new())]);
                }
                Feature::Dictation => assert_eq!(heard, [ServerMsg::Off(only.clone())]),
                _ => assert_eq!(heard, []),
            }
        }
        if !on {
            assert_eq!(off(&mut c), only);
            let denied = reply(ask(&mut c, write()), 1).unwrap_err();
            assert_eq!(denied.code, ErrorCode::Denied);
        }
    }
}

#[test]
fn turning_off_the_phone_closes_the_door_and_keeps_the_phones() {
    let mut c = on();
    let [token, _] = c.paired();
    c.paired();
    assert!(c.hello(50, 1) && c.hello(51, 2));
    let code = c.code().code;
    let known = Some(c.state());
    assert!(c.ask(PhoneCall::Watch { known }).is_empty());
    let switch = |on| Call::Switch {
        stop: false,
        feature: Feature::Phone,
        on,
    };
    let out = c.apply(Input::Call(Token(2, 7), switch(false)));
    assert!(out.iter().any(|o| matches!(o, Out::Phones(false))));
    let mut gone = dropped(&out);
    gone.sort();
    assert_eq!(gone, [50, 51]);
    let state = c.state();
    assert_eq!(replies(&out), [(vec![1], 1, state.clone())]);
    assert_eq!((state.access, state.code), (Access::Off, None));
    assert_eq!(state.paired.len(), 2);
    assert!(state.paired.iter().all(|p| !p.here));
    assert!(matches!(c.try_code(&code), Paired::NoCode));
    let allow = Call::Phone {
        call: PhoneCall::Allow { on: true },
    };
    assert_eq!(c.err(allow.clone()), ErrorCode::Denied);
    let mut c = Core::new(c.db, "next".into(), c.now).unwrap();
    let out = c.apply(Input::Hello(1, PROTO));
    assert!(!out.iter().any(|o| matches!(o, Out::Phones(_))));
    assert_eq!(c.err(allow.clone()), ErrorCode::Denied);
    c.ok(Call::Phone {
        call: PhoneCall::Forget { phone: PhoneId(2) },
    });
    assert_eq!(c.state().paired.len(), 1);
    let out = c.call_as(2, switch(true));
    assert!(!out.iter().any(|o| matches!(o, Out::Phones(_))));
    assert_eq!(c.state().access, Access::Off);
    assert_eq!(c.who(&token).unwrap().phone, PhoneId(1));
    assert_eq!(c.ok(allow), Reply::Done);
    assert_eq!(c.state().access, Access::Opening);
}

#[test]
fn only_windows_choose_accounts_or_hear_about_search() {
    let mut c = on();
    let [token, _] = c.paired();
    let phone = c.who(&token).unwrap().phone.0;
    assert!(c.hello(50, phone));
    c.ok(Call::Watch);
    let ask = |c: &mut Core, call| reply(c.apply(Input::Call(Token(50, 1), call)), 1);
    let Reply::Shell(snapshot) = ask(&mut c, Call::Watch).unwrap() else {
        panic!()
    };
    assert_eq!(snapshot.search, None);
    let choose = Call::Choose {
        accounts: vec![(A, false)],
        search: false,
    };
    let set = Call::SetDefault {
        account: A,
        choice: DefaultChoice::Model(Some("custom".into())),
    };
    for call in [choose.clone(), Call::LookForAccounts, set.clone()] {
        assert_eq!(ask(&mut c, call).unwrap_err().code, ErrorCode::Denied);
    }
    let out = c.call_as(1, set);
    let defaults = |client| {
        out.iter().find_map(|o| match o {
            Out::Send(to, msg) if to.contains(&client) => match msg.as_ref() {
                ServerMsg::Account(a) => Some(a.defaults.clone()),
                _ => None,
            },
            _ => None,
        })
    };
    assert_eq!(defaults(1).unwrap().model.as_deref(), Some("custom"));
    assert_eq!(defaults(50), Some(Defaults::default()));
    let Reply::Shell(snapshot) = ask(&mut c, Call::Watch).unwrap() else {
        panic!()
    };
    assert_eq!(snapshot.accounts[0].defaults, Defaults::default());
    let out = c.call_as(1, choose);
    let heard: Vec<_> = out
        .iter()
        .filter_map(|o| match o {
            Out::Send(to, msg) if matches!(**msg, ServerMsg::Search(false)) => Some(to.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(heard, [vec![1]]);
}

#[test]
fn a_phone_hears_of_the_pictures_in_a_row_and_not_of_the_list() {
    const PHONE: Client = 50;
    let mut c = on();
    let [token, _] = c.paired();
    let phone = c.who(&token).unwrap().phone.0;
    assert!(c.hello(PHONE, phone));
    c.ok(send(2, A));
    c.ev(begin());
    let shown = NewPart {
        picture: Some(bc_engine::NewPicture::Kept(picture(1).into())),
        ..markdown("")
    };
    let ask = |c: &mut Core, call| c.apply(Input::Call(Token(PHONE, 7), call));
    let mut heard = vec![];
    for _ in 0..2 {
        let Ok(Reply::Opened(seen)) = reply(ask(&mut c, Call::Open { thread: T }), 7) else {
            panic!()
        };
        assert_eq!(seen.albums, []);
        for out in c.ev(ended(1, Status::Done, vec![shown.clone()])) {
            if let Out::Send(to, message) = out
                && to.contains(&PHONE)
            {
                heard.push(*message);
            }
        }
    }
    let [ServerMsg::Change(change), ..] = &heard[..] else {
        panic!("{heard:?}")
    };
    assert_eq!(change.items[0].parts[0].picture, Some(picture(1).into()));
    assert!(!heard.iter().any(|m| matches!(m, ServerMsg::Albums(_))));
    // The store knows which ones a person sent.
    let (id, small) = (picture(1).id, true);
    for (client, only_sent) in [(PHONE, true), (1, false)] {
        let out = c.apply(Input::Call(Token(client, 8), Call::Picture { id, small }));
        assert!(matches!(out[..], [Out::Fetch { sent, .. }] if sent == only_sent));
    }
    let small = String::new();
    let denied = reply(ask(&mut c, Call::KeepSmall { id, small }), 7).unwrap_err();
    assert_eq!(denied.code, ErrorCode::Denied);
}

#[test]
fn phones_get_the_composer_switches_and_can_read_but_not_manage_replies() {
    let mut c = on();
    c.paired();
    assert!(c.hello(50, 1));
    c.ok(Call::Watch);
    c.apply(Input::Call(Token(50, 1), Call::Watch));
    let ask = |c: &mut Core, call| reply(c.apply(Input::Call(Token(50, 1), call)), 1);
    let list = Call::QuickReplies { project: Some(P) };
    let out = c.call_as(2, send(2, A));
    assert!(out.iter().any(|o| matches!(o, Out::Send(to, m) if to.contains(&50) && to.contains(&1) && **m == ServerMsg::QuickRepliesChanged)));
    assert_eq!(ask(&mut c, list.clone()), Ok(Reply::QuickReplies(vec![])));
    let change = Call::QuickReply {
        norm: "m2".into(),
        action: QuickReplyAction::Pin,
    };
    assert_eq!(ask(&mut c, change).unwrap_err().code, ErrorCode::Denied);
    let mut off = BTreeSet::new();
    for feature in [
        Feature::NextPrompt,
        Feature::Dictation,
        Feature::QuickReplies,
    ] {
        off.insert(feature);
        let out = c.call_as(
            3,
            Call::Switch {
                feature,
                on: false,
                stop: false,
            },
        );
        assert!(out.iter().any(
            |o| matches!(o,Out::Send(to,m) if to == &[50] && **m == ServerMsg::Off(off.clone()))
        ));
        let Reply::Shell(shell) = ask(&mut c, Call::Watch).unwrap() else {
            panic!()
        };
        assert_eq!(shell.off, off);
    }
    assert_eq!(ask(&mut c, list), Ok(Reply::QuickReplies(vec![])));
}

#[test]
fn only_watching_windows_hear_of_releases_and_only_on_change() {
    let mut c = on();
    c.paired();
    assert!(c.hello(50, 1));
    c.ok(Call::Watch);
    let watch = |c: &mut Core, client| {
        let out = c.apply(Input::Call(Token(client, 7), Call::Watch));
        let Ok(Reply::Shell(shell)) = reply(out, 7) else {
            panic!()
        };
        shell.releases
    };
    assert!(watch(&mut c, 50).is_empty());
    c.interrupted.insert(T);
    let resume = Call::Resume {
        thread: T,
        go_on: true,
    };
    let denied = reply(c.apply(Input::Call(Token(50, 1), resume)), 1).unwrap_err();
    assert_eq!(denied.code, ErrorCode::Denied);
    let Ok(Reply::Shell(shell)) = reply(c.apply(Input::Call(Token(50, 1), Call::Watch)), 1) else {
        panic!()
    };
    assert!(shell.interrupted.is_empty());
    let list = vec![Release {
        version: Version::OURS,
        notes: "notes".into(),
    }];
    let out = c.apply(Input::Releases(list.clone()));
    assert!(
        matches!(&out[..], [Out::Send(to, msg)] if to == &[1] && **msg == ServerMsg::Releases(list.clone()))
    );
    assert!(c.apply(Input::Releases(list.clone())).is_empty());
    assert_eq!(watch(&mut c, 2), list);
    assert!(watch(&mut c, 50).is_empty());
    let out = c.apply(Input::Releases(vec![]));
    assert!(
        matches!(&out[..], [Out::Send(to, msg)] if to.len() == 2 && to.contains(&1) && to.contains(&2) && **msg == ServerMsg::Releases(vec![]))
    );
}
