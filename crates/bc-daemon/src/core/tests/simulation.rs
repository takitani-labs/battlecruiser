use super::*;

#[derive(Default, Clone)]
struct Agent {
    up: bool,
    leaving: bool,
    queue: Vec<RequestId>,
    active: bool,
    writing: Option<u64>,
}

#[derive(Default)]
struct Walk {
    agent: Agent,
    windows: BTreeMap<Client, Transcript>,
    handed: HashSet<RequestId>,
    stopped: HashSet<RequestId>,
    outstanding: HashMap<Token, Option<RequestId>>,
    messages: HashMap<RequestId, Prompt>,
    read: Vec<RequestId>,
    finished: BTreeMap<TurnId, End>,
    key: u64,
    number: u64,
}

fn full(c: &Core, mut t: Transcript) -> Transcript {
    while let Some(before) = t.page.more {
        let older = c.page(T, before).unwrap();
        assert!(older.more.is_none_or(|next| next < before));
        t.prepend(older);
    }
    t
}

pub fn left() -> agent::Left {
    let agent = serde_json::json!({
        "engine": "test", "pid": 0, "stdin": 0, "stdout": 0, "stderr": 0,
        "protocol": null, "read": "", "unsent": "", "tail": "",
    });
    serde_json::from_value(agent).unwrap()
}

impl Walk {
    fn receive(&mut self, out: Vec<Out>) {
        for action in out {
            match action {
                Out::Send(clients, msg) => {
                    for id in clients {
                        match *msg.clone() {
                            ServerMsg::Reply { id: n, result } => {
                                let back = self.outstanding.remove(&Token(id, n)).unwrap();
                                match result {
                                    Ok(Reply::Opened(t)) => {
                                        self.windows.insert(id, t);
                                    }
                                    Ok(Reply::Done) if back.is_some() => {
                                        assert!(self.messages.remove(&back.unwrap()).is_some());
                                    }
                                    _ => {}
                                }
                            }
                            ServerMsg::Change(change) => {
                                self.windows.get_mut(&id).unwrap().apply(change)
                            }
                            ServerMsg::Append(a) => {
                                self.windows.get_mut(&id).unwrap().append(&a).unwrap()
                            }
                            ServerMsg::Albums(news) => {
                                news.apply(&mut self.windows.get_mut(&id).unwrap().albums)
                            }
                            _ => {}
                        }
                    }
                }
                Out::Start(id, _) => {
                    assert_eq!(id, T);
                    assert!(!self.agent.up);
                    self.agent.up = true;
                }
                Out::Control(_, control) => {
                    assert!(self.agent.up);
                    match control {
                        Control::Message {
                            request, prompt, ..
                        } => {
                            assert_eq!(prompt, self.messages[&request]);
                            assert!(self.handed.insert(request));
                            assert!(self.agent.queue.iter().all(|earlier| *earlier < request));
                            assert!(!self.stopped.contains(&request) && !self.agent.leaving);
                            self.agent.queue.push(request);
                        }
                        Control::Retire { .. } | Control::Force => self.agent.leaving = true,
                        _ => {}
                    }
                }
                Out::Drop(_) => panic!("Unexpected constraint failure"),
                _ => {}
            }
        }
    }

    fn message(&mut self, c: &mut Core, client: Client, mut call: Call, random: u64) {
        let (Call::Start {
            request, prompt, ..
        }
        | Call::Send {
            request, prompt, ..
        }) = &mut call
        else {
            unreachable!()
        };
        let first = (random >> 24) as u8;
        let count = (random >> 32) as u8 % 4;
        prompt.pictures = (0..count).map(|i| picture(first.wrapping_sub(i))).collect();
        if count > 0 && random & 256 != 0 {
            prompt.text.clear();
        }
        assert!(self.messages.insert(*request, prompt.clone()).is_none());
        self.call(c, client, call);
    }

    fn call(&mut self, c: &mut Core, client: Client, call: Call) {
        self.number += 1;
        let token = Token(client, self.number);
        let mut back = None;
        match call {
            // Without a stop it does nothing to messages that wait.
            Call::Stop { .. } | Call::CloseThread { stop: true, .. } => {
                for p in &self.windows[&1].live.pending {
                    self.stopped.insert(p.request);
                }
            }
            Call::TakeBack { request, .. } => back = Some(request),
            _ => {}
        }
        self.outstanding.insert(token, back);
        self.receive(c.apply(Input::Call(token, call)));
    }

    fn event(&mut self, c: &mut Core, event: Event) {
        if !self.agent.leaving {
            if let Event::Read(id) = event {
                self.read.push(id);
            }
            match event {
                Event::Read(id) | Event::Unread(id) => self.agent.queue.retain(|r| *r != id),
                Event::TurnStarted { .. } => self.agent.active = true,
                Event::TurnEnded(_) => {
                    self.agent.active = false;
                    self.agent.writing = None;
                }
                _ => {}
            }
        }
        self.receive(c.ev(event));
    }

    fn die(&mut self, c: &mut Core) {
        self.agent = Agent::default();
        self.receive(c.exit());
    }

    fn restart(&mut self, c: &mut Core) {
        let mut old = full(c, self.windows[&1].clone());
        old.page.items.retain(|i| i.status != Status::Running);
        for p in &mut old.live.pending {
            if p.state == PendingState::Waiting {
                p.state = PendingState::Unsure;
            }
        }
        old.live = Live {
            pending: old.live.pending,
            sessions: old.live.sessions,
            ..Live::default()
        };
        if let Some(last) = old.page.turns.last_mut()
            && last.end.is_none()
        {
            last.end = Some(End {
                at: c.now,
                outcome: Outcome::Failed(Failure::DaemonStopped),
            });
        }
        let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
        *c = Core::new(db, "restart".into(), c.now).unwrap();
        c.page_size = 8;
        assert_eq!(full(c, c.current()), old);
        self.agent = Agent::default();
        self.come_back(c);
    }

    /// Another daemon goes on, and nobody sees a difference.
    fn hand_over(&mut self, c: &mut Core) {
        let out = c.apply(Input::HandOver(9, "/next".into()));
        self.leave(out);
        if self.agent.leaving {
            assert!(!c.finished());
            self.agent = Agent::default();
            let out = c.exit();
            self.leave(out);
        }
        if self.agent.up {
            assert!(!c.finished());
            c.apply(Input::Left(T, left()));
        }
        assert!(c.finished());
        let old = full(c, c.current());
        let (program, kept) = c.kept().unwrap();
        assert_eq!(program, std::path::Path::new("/next"));
        let kept = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
        let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
        *c = Core::take_over(db, "/next".into(), c.now, kept).unwrap();
        c.page_size = 8;
        let taken = c.out.drain(..).filter(|out| matches!(out, Out::Take(T, _)));
        assert_eq!(taken.count(), usize::from(self.agent.up));
        assert_eq!(full(c, c.current()), old);
        self.come_back(c);
    }

    fn leave(&mut self, out: Vec<Out>) {
        let leave = |out: &&Out| matches!(out, Out::Control(T, Control::Leave));
        let told = out.iter().filter(leave).count();
        self.receive(out);
        assert_eq!(told, usize::from(self.agent.up && !self.agent.leaving));
    }

    fn come_back(&mut self, c: &mut Core) {
        self.outstanding.clear();
        for client in 1..=2 {
            c.apply(Input::Hello(client, PROTO));
            self.call(c, client, Call::Open { thread: T });
        }
    }

    fn check(&mut self, c: &Core) {
        if c.row().closed.is_some() {
            let run = c.active.get(&T);
            assert!(run.is_none_or(|r| r.process == Process::Leaving && !r.busy()));
        }
        let fresh = c.current();
        let all = full(c, fresh.clone());
        for window in self.windows.values() {
            assert_eq!(window.live, fresh.live);
            let floor = window.page.more.max(fresh.page.more).unwrap_or(0);
            assert!(
                window
                    .page
                    .turns
                    .iter()
                    .filter(|t| t.id.0 >= floor)
                    .eq(fresh.page.turns.iter().filter(|t| t.id.0 >= floor))
            );
            assert!(
                window
                    .page
                    .items
                    .iter()
                    .filter(|i| i.id.0 >= floor)
                    .eq(fresh.page.items.iter().filter(|i| i.id.0 >= floor))
            );
            assert_eq!(full(c, window.clone()), all);
        }
        let mut places = HashSet::new();
        for p in &all.live.pending {
            assert!(places.insert(p.request));
            assert_eq!(p.prompt, self.messages[&p.request]);
            if p.state == PendingState::Waiting {
                assert!(all.page.turns.last().unwrap().end.is_none());
                assert!(self.agent.leaving || self.agent.queue.contains(&p.request));
            }
        }
        let mut read = self.read.iter();
        for i in &all.page.items {
            if let Content::User(said) = &i.content {
                let request = read.next().unwrap();
                assert!(places.insert(*request));
                assert_eq!(said, &self.messages[request]);
            }
        }
        assert_eq!(read.next(), None);
        assert_eq!(places.len(), self.messages.len());
        for turn in &all.page.turns {
            if let Some(end) = &turn.end {
                assert_eq!(
                    self.finished.entry(turn.id).or_insert_with(|| end.clone()),
                    end
                );
            } else {
                assert_eq!(turn, all.page.turns.last().unwrap());
            }
        }
    }

    // Fork the live state and use a rollback-only transaction for the database half of the copy.
    fn settle(&self, c: &mut Core) {
        if c.active.is_empty() {
            assert!(self.outstanding.is_empty());
            return;
        }
        let saved = c.active.clone();
        let mut calls = self.outstanding.clone();
        let mut agent = self.agent.clone();
        let (now, next, reserved) = (c.now, c.next, c.reserved);
        c.db.execute_batch("SAVEPOINT fork").unwrap();
        for _ in 0..100 {
            let Some(run) = c.active.get(&T) else { break };
            let input = if agent.leaving {
                agent = Agent::default();
                Input::Exit(T, crashed())
            } else if let Some(a) = run.live.asks.first() {
                Input::Call(
                    Token(1, 0),
                    Call::Answer {
                        thread: T,
                        ask: a.id,
                        answer: Answer::Deny,
                    },
                )
            } else if let Some(request) = agent.queue.pop() {
                Input::Agent(T, Event::Unread(request))
            } else if agent.active {
                agent.active = false;
                Input::Agent(T, end())
            } else if !run.live.background.is_empty() {
                Input::Agent(T, Event::Background(vec![]))
            } else {
                assert!(!run.busy());
                c.now += 600_001;
                Input::Tick
            };
            c.step(input).unwrap();
            for o in c.out.drain(..) {
                match o {
                    Out::Start(..) => {
                        assert!(!agent.up);
                        agent.up = true;
                    }
                    Out::Control(_, Control::Retire { .. }) => agent.leaving = true,
                    Out::Control(
                        _,
                        Control::Message {
                            request, prompt, ..
                        },
                    ) => {
                        assert_eq!(prompt, self.messages[&request]);
                        assert!(
                            !self.handed.contains(&request) && !self.stopped.contains(&request)
                        );
                        agent.queue.push(request);
                    }
                    Out::Send(clients, msg) => {
                        if let ServerMsg::Reply { id, .. } = *msg
                            && id != 0
                        {
                            assert!(calls.remove(&Token(clients[0], id)).is_some());
                        }
                    }
                    _ => {}
                }
            }
        }
        assert!(calls.is_empty() && c.active.is_empty() && !agent.up);
        let outstanding =
            c.db.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE ended IS NULL)
             OR EXISTS(SELECT 1 FROM pending WHERE state='\"waiting\"')",
            )
            .unwrap()
            .query_row([], |r| r.get::<_, bool>(0))
            .unwrap();
        assert!(!outstanding);
        c.db.execute_batch("ROLLBACK TO fork; RELEASE fork")
            .unwrap();
        c.active = saved;
        (c.now, c.next, c.reserved) = (now, next, reserved);
    }

    fn step(&mut self, c: &mut Core, x: u64, n: u128) {
        let client = 1 + (x >> 9) % 2;
        let live = &self.windows[&client].live;
        let account = c.row().config.account;
        let a = &self.agent;
        match x % 32 {
            0 if x & 1024 == 0 => self.restart(c),
            0 => self.hand_over(c),
            1 => self.call(c, client, Call::Open { thread: T }),
            2 | 3 => self.call(c, client, stop(x % 32 == 2)),
            4 => self.call(c, client, configure(if account == A { B } else { A })),
            5 | 6 if !live.pending.is_empty() => {
                let p = &live.pending[(x >> 12) as usize % live.pending.len()];
                self.call(c, client, take(p.request.as_u128()));
            }
            7 => {
                c.now += 700_000;
                self.receive(c.apply(Input::Tick));
            }
            8 if a.up => self.die(c),
            29 if x & 2048 == 0 => self.call(c, client, close(x & 1024 == 0)),
            30 if x & 2048 == 0 => self.call(c, client, Call::ReopenThread { thread: T }),
            9 if a.up => self.event(c, Event::TurnStarted { by_agent: true }),
            10 if a.up && !a.active => {
                self.event(c, Event::TurnEnded(Outcome::Failed(Failure::NoSession)))
            }
            11 if a.up => self.event(c, Event::Session("session".into())),
            12 if a.up => self.event(
                c,
                Event::Background(if live.background.is_empty() {
                    vec!["work".into()]
                } else {
                    vec![]
                }),
            ),
            13 if a.up => self.event(c, asked("question")),
            14 if !live.asks.is_empty() => self.call(
                c,
                client,
                Call::Answer {
                    thread: T,
                    ask: live.asks[0].id,
                    answer: Answer::Deny,
                },
            ),
            15..=18 if a.active => self.event(c, end()),
            19 | 20 if !a.queue.is_empty() => self.event(c, Event::Unread(a.queue[0])),
            21..=24 if !a.queue.is_empty() => {
                if !a.active {
                    self.event(c, begin())
                } else {
                    self.event(c, Event::Read(a.queue[0]))
                }
            }
            25..=28 if a.active => match a.writing {
                Some(key) if x.is_multiple_of(2) => self.event(
                    c,
                    Event::Append {
                        key: Key(key),
                        text: "á".into(),
                    },
                ),
                Some(key) => {
                    self.agent.writing = None;
                    if x % 32 == 25 {
                        self.event(c, Event::Removed(Key(key)));
                    } else {
                        if x & 32 != 0 {
                            self.event(c, text(key, "first", Status::Done));
                            self.event(c, text(key, "revised", Status::Running));
                            self.check(c);
                        }
                        self.event(c, text(key, "final", Status::Done));
                    }
                }
                None => {
                    self.key += 1;
                    self.agent.writing = Some(self.key);
                    self.event(c, text(self.key, "a", Status::Running));
                }
            },
            _ if a.leaving && x % 2 == 1 => self.die(c),
            _ if !a.queue.is_empty() && x.is_multiple_of(2) => {
                if !a.active {
                    self.event(c, begin())
                } else {
                    self.event(c, Event::Read(a.queue[0]))
                }
            }
            _ => self.message(c, client, send(n, account), x),
        }
    }
}

fn simulate(seed: u64) {
    let mut random = seed.wrapping_mul(0x9e3779b97f4a7c15);
    let mut trace = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut c = empty();
        c.db.execute_batch(
            "CREATE TRIGGER never_twice BEFORE UPDATE OF ended ON turns
         WHEN OLD.ended IS NOT NULL BEGIN SELECT RAISE(ABORT,'turn ended twice'); END;",
        )
        .unwrap();
        for _ in 0..20 {
            let mut w = Walk::default();
            c.page_size = 8;
            w.message(&mut c, 1, start(), random);
            for id in 1..=2 {
                w.call(&mut c, id, Call::Open { thread: T });
            }
            trace.clear();
            for i in 2..102 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                trace.push(random);
                w.step(&mut c, random, i);
                w.check(&c);
                w.settle(&mut c);
            }
            c.active.clear();
            c.db.execute_batch("DELETE FROM pending; DELETE FROM taken_back; DELETE FROM items; DELETE FROM turns; DELETE FROM sessions; DELETE FROM threads; UPDATE ids SET reserved=0").unwrap();
            c.next = 0;
            c.reserved = 0;
            for s in c.clients.values_mut() {
                s.open.clear();
            }
        }
    }));
    if let Err(err) = result {
        log!("Failed seed {seed}, steps {trace:?}");
        std::panic::resume_unwind(err)
    }
}

#[test]
fn three_hundred_seeds() {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    std::thread::scope(|scope| {
        for worker in 0..workers {
            scope.spawn(move || {
                for seed in (1 + worker..=300).step_by(workers) {
                    simulate(seed as u64);
                }
            });
        }
    });
}
