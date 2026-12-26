use super::*;

/// Every transcript that a client has open, as it folded it.
#[derive(Default)]
struct Walk {
    windows: BTreeMap<(Client, ThreadId), Transcript>,
    asked: HashMap<Token, Call>,
    number: u64,
    /// Of the running process: every item, and whether a subagent can be in it.
    items: BTreeMap<u64, Kind>,
    key: u64,
    process: Process,
    /// Subagents that wrote a text when their daemon was killed. Only its first words are left, in the entry.
    cut: HashSet<ItemId>,
    random: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Agent,
    Counted,
    Call,
    Writing,
    Written,
}

fn full(c: &Core, id: ThreadId, mut t: Transcript) -> Transcript {
    while let Some(before) = t.page.more {
        let older = c.older(id, before).unwrap().unwrap();
        assert!(older.more.is_none_or(|next| next < before));
        t.prepend(older);
    }
    t
}

impl Walk {
    fn random(&mut self, below: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 20) % below
    }

    fn receive(&mut self, out: Vec<Out>) {
        let (mut lists, mut albums) = (HashSet::new(), HashSet::new());
        for action in out {
            match action {
                Out::Start(..) => self.process = Process::Up,
                Out::Drop(client) => self.windows.retain(|(c, _), _| *c != client),
                Out::Send(clients, msg) => {
                    for client in clients {
                        let open = |id| (client, id);
                        match *msg.clone() {
                            ServerMsg::Reply { id, result } => {
                                match (self.asked.remove(&Token(client, id)), result) {
                                    (Some(Call::Open { thread }), Ok(Reply::Opened(t))) => {
                                        self.windows.insert(open(thread), t);
                                    }
                                    (Some(Call::Close { thread }), _) => {
                                        self.windows.remove(&open(thread));
                                    }
                                    _ => {}
                                }
                            }
                            // Nobody gets a push for what they do not have open.
                            ServerMsg::Change(change) => {
                                let t = self.windows.get_mut(&open(change.thread)).unwrap();
                                t.apply(change);
                            }
                            ServerMsg::Append(append) => {
                                let t = self.windows.get_mut(&open(append.thread)).unwrap();
                                t.append(&append).unwrap();
                            }
                            ServerMsg::Subagents(news) => {
                                assert!(lists.insert(client), "one push for each batch");
                                let t = self.windows.get_mut(&open(news.thread)).unwrap();
                                news.apply(&mut t.subagents);
                            }
                            ServerMsg::Albums(news) => {
                                assert!(albums.insert(client), "one push for each batch");
                                let t = self.windows.get_mut(&open(news.thread)).unwrap();
                                news.apply(&mut t.albums);
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn call(&mut self, client: Client, call: Call) -> Input {
        self.number += 1;
        let token = Token(client, self.number);
        self.asked.insert(token, call.clone());
        Input::Call(token, call)
    }

    fn any(&mut self, kinds: &[Kind]) -> Option<u64> {
        let found: Vec<_> = (self.items.iter())
            .filter(|(_, kind)| kinds.contains(kind))
            .map(|(key, _)| *key)
            .collect();
        self.recent(found)
    }

    /// One of them, rather a new one.
    fn recent<X>(&mut self, all: Vec<X>) -> Option<X> {
        let back = self.random(all.len().max(1) as u64);
        let back = self.random(back + 1) as usize;
        all.into_iter().rev().nth(back)
    }

    fn event(&mut self) -> Event {
        use Kind::*;
        // Few of them: an entry can become a different one with the same words.
        let words = format!("  \nwords {}\nmore", self.random(2));
        let part = |text: &str| NewPart {
            format: Format::Markdown,
            text: text.into(),
            total: None,
            file: None,
            picture: None,
        };
        let status = match self.random(5) {
            0 | 1 => Status::Running,
            2 | 3 => Status::Done,
            _ => Status::Failed,
        };
        match self.random(16) {
            0..=6 => {
                // More often than not deep inside of others.
                let parents = match self.random(20) {
                    0 => &[Call][..],
                    _ => &[Agent, Counted],
                };
                let parent = self.any(parents).filter(|_| self.random(5) > 0);
                self.key += 1;
                let kind = [Agent, Counted, Call, Call, Writing, Written][self.random(6) as usize];
                self.items.insert(self.key, kind);
                let words = if self.random(5) > 0 {
                    words
                } else {
                    String::new()
                };
                let parts = (self.random(4) > 0).then(|| vec![part("asked")]);
                item(self.key, parent, kind, status, &words, parts)
            }
            7 | 8 => match self.any(&[Agent, Counted, Call]) {
                Some(key) => {
                    let parts = match self.random(3) {
                        0 => None,
                        1 => Some(vec![part("asked")]),
                        _ => Some(vec![part("asked"), part("a report\n")]),
                    };
                    item(key, None, self.items[&key], status, &words, parts)
                }
                None => Event::Working,
            },
            9 | 10 => match self.any(&[Writing]) {
                Some(key) => Event::Append {
                    key: Key(key),
                    text: "á\n".into(),
                },
                None => Event::Working,
            },
            11 => match self.any(&[Writing, Written]) {
                Some(key) => {
                    let kind = if self.items[&key] == Writing {
                        Written
                    } else {
                        Writing
                    };
                    self.items.insert(key, kind);
                    item(key, None, kind, status, &words, None)
                }
                None => Event::Working,
            },
            12 => match self.any(&[Agent, Counted, Call, Writing, Written]) {
                // What was inside is unknown from now on, and events about it have to be harmless.
                Some(key) => Event::Removed(Key(key)),
                None => Event::Working,
            },
            13 => match self.any(&[Counted]) {
                Some(key) => Event::Progress {
                    key: Key(key),
                    calls: self.random(50) as u32,
                    line: words.trim().lines().next().unwrap().into(),
                },
                None => Event::Working,
            },
            14 => end(),
            _ => Event::TurnStarted { by_agent: true },
        }
    }

    fn input(&mut self, c: &Core) -> Input {
        let client = 1 + self.random(2);
        match self.random(40) {
            0 => self.call(client, Call::Open { thread: T }),
            1..=5 => {
                let one = self.recent(db::subagents(&c.db, T).unwrap());
                let thread = one.map_or(T, |one| one.thread());
                match self.random(4) {
                    0 => self.call(client, Call::Close { thread }),
                    _ => self.call(client, Call::Open { thread }),
                }
            }
            _ if self.process == Process::Leaving => self.exit(),
            6 if self.process == Process::Up => self.exit(),
            7 => self.call(client, stop(true)),
            8 if self.process == Process::Up => Input::Agent(T, text(9999, "poison", Status::Done)),
            _ if self.process == Process::Up => Input::Agent(T, self.event()),
            _ => {
                let n = u128::from(self.number) + 100;
                self.call(client, send(n, A))
            }
        }
    }

    fn exit(&mut self) -> Input {
        self.process = Process::None;
        self.items.clear();
        self.key = 0;
        Input::Exit(T, crashed())
    }

    fn check(&mut self, c: &Core) {
        let gone: Vec<_> = (self.windows.iter())
            .filter(|((_, id), _)| c.transcript(*id).unwrap().is_none())
            .map(|(key, _)| *key)
            .collect();
        for key in gone {
            self.windows.remove(&key);
        }
        for (&(client, id), window) in &self.windows {
            let fresh = full(c, id, c.transcript(id).unwrap().unwrap());
            let folded = full(c, id, window.clone());
            assert!(folded == fresh, "client {client}, {id:?}");
        }
        // What is wrong in an entry stays wrong for a while, and this is most of the work.
        if self.random(8) > 0 {
            return;
        }
        let all = c.current().subagents;
        for entry in &all {
            let call = db::item(&c.db, entry.id).unwrap().unwrap();
            assert!(entry.parent.is_none_or(|p| all.iter().any(|s| s.id == p)));
            assert_eq!(entry.status == Status::Running, entry.ended.is_none());
            assert!(self.process == Process::Up || entry.ended.is_some());
            let newest = c.transcript(entry.thread()).unwrap().unwrap();
            assert_eq!(newest.page.turns.len(), 1);
            let t = full(c, entry.thread(), newest);
            assert_eq!(t.page.turns.len(), 1);
            assert_eq!(t.page.turns[0].end.is_none(), entry.ended.is_none());
            // One that came back after its removal was never asked anything.
            let asked = t.page.items.iter().filter_map(|i| match &i.content {
                Content::User(prompt) => Some((i.id, prompt.text.as_str())),
                _ => None,
            });
            assert!(asked.eq((!call.parts.is_empty()).then_some((entry.id, "asked"))));
            assert!(
                t.page
                    .items
                    .iter()
                    .all(|i| i.turn == Some(t.page.turns[0].id))
            );
            assert!(t.subagents.is_empty());
            // Of the others the agent only says how far they are.
            if entry.sort != "counted" {
                let calls = |i: &&Item| matches!(i.content, Content::Tool(_));
                assert_eq!(
                    entry.calls as usize,
                    t.page.items.iter().filter(calls).count()
                );
                let line = t.page.items.iter().rev().find_map(|i| match &i.content {
                    Content::Tool(tool) if !tool.label.is_empty() => Some(tool.label.as_str()),
                    Content::Text(text) => text.trim().lines().next(),
                    _ => None,
                });
                let line = line.unwrap_or_default();
                assert!(entry.line == line || self.cut.contains(&entry.id));
            }
        }
    }
}

fn item(
    key: u64,
    parent: Option<u64>,
    kind: Kind,
    status: Status,
    words: &str,
    parts: Option<Vec<NewPart>>,
) -> Event {
    let (status, mut content) = match kind {
        Kind::Writing => (Status::Running, Content::Text(words.into())),
        Kind::Written => (Status::Done, Content::Text(words.into())),
        _ => {
            let agent = matches!(kind, Kind::Agent | Kind::Counted);
            let kind = if agent {
                ToolKind::Agent
            } else {
                ToolKind::Command
            };
            let label = words.trim().lines().next().unwrap_or_default();
            (status, call(kind, label))
        }
    };
    if kind == Kind::Counted
        && let Content::Tool(tool) = &mut content
    {
        tool.detail = "counted".into();
    }
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status,
        content,
        parts,
    }
}

fn simulate(seed: u64) {
    let mut c = started();
    c.page_size = 8;
    c.db.execute_batch(
        "CREATE TRIGGER poison BEFORE INSERT ON items WHEN NEW.content LIKE '%poison%'
         BEGIN SELECT RAISE(ABORT,'poison'); END;",
    )
    .unwrap();
    let mut w = Walk {
        random: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        process: Process::Up,
        ..Walk::default()
    };
    let open = w.call(1, Call::Open { thread: T });
    w.receive(c.apply(open));
    for _ in 0..300 {
        if w.random(100) == 0 {
            let writing = c
                .active
                .values()
                .flat_map(|r| r.streaming.keys().filter_map(|i| r.hidden.get(i)));
            w.cut.extend(writing);
            // Another daemon goes on with what this one stored.
            let db = std::mem::replace(&mut c.db, Connection::open_in_memory().unwrap());
            c = Core::new(db, "restart".into(), c.now).unwrap();
            c.page_size = 8;
            w = Walk {
                random: w.random,
                number: w.number,
                cut: w.cut,
                ..Walk::default()
            };
        }
        for client in 1..=2 {
            if !c.clients.contains_key(&client) {
                c.apply(Input::Hello(client, PROTO));
                let open = w.call(client, Call::Open { thread: T });
                w.receive(c.apply(open));
            }
        }
        let inputs = (0..=w.random(4)).map(|_| w.input(&c)).collect();
        let out = c.batch(c.now + 1, inputs).unwrap();
        w.receive(out);
        w.process = c.active.get(&T).map_or(Process::None, |r| r.process);
        if w.process != Process::Up {
            w.items.clear();
            w.key = 0;
        }
        w.check(&c);
    }
}

#[test]
fn folding_every_push_gives_what_a_fresh_open_does() {
    std::thread::scope(|scope| {
        for worker in 0..4 {
            scope.spawn(move || {
                for seed in (1 + worker..=24).step_by(4) {
                    let run = std::panic::AssertUnwindSafe(|| simulate(seed));
                    if let Err(error) = std::panic::catch_unwind(run) {
                        log!("Failed seed {seed}");
                        std::panic::resume_unwind(error);
                    }
                }
            });
        }
    });
}
