use super::*;
use bc_engine::NewPart;
use std::time::Duration;
mod accounts;
mod agents;
mod albums;
mod brief;
mod closed;
mod features;
mod files;
mod history;
mod links;
#[cfg(unix)]
mod machines;
mod outputs;
mod past;
mod persistence;
mod phones;
mod push;
mod resume;
mod scenarios;
mod sent;
mod shells;
mod simulation;
mod skills;
mod subagents;
mod terminals;
mod worktree;

const T: ThreadId = ThreadId(1);
const A: AccountId = AccountId(1);
const B: AccountId = AccountId(2);
const P: ProjectId = ProjectId(1);
fn account(name: &str) -> Account {
    Account {
        modes: vec![],
        id: AccountId(0),
        name: name.into(),
        engine: "test".into(),
        agent: "Test".into(),
        shares: true,
        signs_in: true,
        home: format!("/{name}"),
        present: true,
        used: None,
        models: vec![],
        model: None,
        effort: None,
        defaults: Defaults::default(),
        limited_until: None,
        mode: None,
        quota: None,
    }
}
fn req(n: u128) -> RequestId {
    RequestId::from_u128(n)
}
fn picture(n: u8) -> Picture {
    Picture {
        id: PictureId([n; 32]),
        width: 100 + u32::from(n),
        height: 200,
        bytes: 300 + u64::from(n),
    }
}
fn config(account: AccountId) -> Config {
    Config {
        mode: None,
        account,
        model: None,
        effort: None,
        teleport: None,
        ultracode: false,
    }
}
fn start() -> Call {
    Call::Start {
        request: req(1),
        project: P,
        config: config(A),
        was: Prompt::default(),
        prompt: "  \n  /test is a command\nmore".into(),
        worktree: false,
        approach: None,
    }
}
fn send(n: u128, account: AccountId) -> Call {
    Call::Send {
        by: None,
        thread: T,
        account,
        request: req(n),
        was: Prompt::default(),
        prompt: format!("m{n}").into(),
    }
}
fn configure(a: AccountId) -> Call {
    Call::Configure {
        thread: T,
        config: config(a),
    }
}
fn stop(force: bool) -> Call {
    Call::Stop { thread: T, force }
}
fn close(stop: bool) -> Call {
    Call::CloseThread { thread: T, stop }
}
fn take(n: u128) -> Call {
    Call::TakeBack {
        thread: T,
        request: req(n),
    }
}
fn begin() -> Event {
    Event::TurnStarted { by_agent: false }
}
fn end() -> Event {
    Event::TurnEnded(Outcome::Completed)
}
fn crashed() -> Failure {
    Failure::Exited {
        code: Some(3),
        signal: None,
        error: "reason".into(),
    }
}
fn text(key: u64, s: &str, status: Status) -> Event {
    Event::Item {
        key: Key(key),
        parent: None,
        status,
        content: Content::Text(s.into()),
        parts: None,
    }
}
fn asked(key: &str) -> Event {
    Event::Asked {
        ask: key.into(),
        what: if key == "question" {
            Ask::Questions(vec![])
        } else {
            Ask::Approval {
                title: "run".into(),
                subject: "cmd".into(),
                reason: "why".into(),
            }
        },
    }
}

/// The agent is ready for another daemon.
fn left() -> Input {
    let agent = serde_json::json!({
        "engine": "test", "pid": 0, "stdin": 0, "stdout": 0, "stderr": 0,
        "protocol": null, "read": "", "unsent": "", "tail": "",
    });
    Input::Left(T, serde_json::from_value(agent).unwrap())
}

fn empty() -> Core {
    let mut c = fresh();
    c.ok(Call::Choose {
        accounts: vec![(A, true), (B, true)],
        search: true,
    });
    c
}

fn fresh() -> Core {
    let mut db = Connection::open_in_memory().unwrap();
    db::migrate(&mut db, 0, db::VERSION).unwrap();
    let mut c = Core::new(db, "test".into(), 1).unwrap();
    c.batch(
        1,
        vec![
            Input::Hello(1, PROTO),
            Input::Hello(2, PROTO),
            Input::Accounts(vec![account("one"), account("two")]),
            Input::Project(Token(1, 1), Ok(("/p".into(), "p".into()))),
        ],
    )
    .unwrap();
    c
}
fn started() -> Core {
    let mut c = empty();
    c.ok(start());
    c.ok(Call::Open { thread: T });
    c
}
fn done() -> Core {
    let mut c = started();
    c.ev(begin());
    c.ev(Event::Read(req(1)));
    c.ev(end());
    c
}

impl Core {
    fn apply(&mut self, input: Input) -> Vec<Out> {
        self.batch(self.now + 1, vec![input]).unwrap()
    }
    fn ev(&mut self, event: Event) -> Vec<Out> {
        self.apply(Input::Agent(T, event))
    }
    fn call_as(&mut self, n: u64, call: Call) -> Vec<Out> {
        self.apply(Input::Call(Token(1, n), call))
    }
    fn ok(&mut self, call: Call) -> Reply {
        reply(self.call_as(1, call), 1).unwrap()
    }
    fn err(&mut self, call: Call) -> ErrorCode {
        reply(self.call_as(1, call), 1).unwrap_err().code
    }
    fn current(&self) -> Transcript {
        self.snapshot(T).unwrap()
    }
    fn row(&self) -> Thread {
        self.active
            .get(&T)
            .map(|r| r.row.clone())
            .unwrap_or_else(|| db::thread(&self.db, T).unwrap().unwrap())
    }
    fn outcome(&self) -> Outcome {
        self.current()
            .page
            .turns
            .last()
            .unwrap()
            .end
            .as_ref()
            .unwrap()
            .outcome
            .clone()
    }
    fn exit(&mut self) -> Vec<Out> {
        self.apply(Input::Exit(T, crashed()))
    }
}
fn reply(out: Vec<Out>, n: u64) -> Result<Reply, CallError> {
    out.into_iter()
        .find_map(|o| {
            if let Out::Send(_, m) = o
                && let ServerMsg::Reply { id, result } = *m
                && id == n
            {
                Some(result)
            } else {
                None
            }
        })
        .unwrap()
}
fn commands(out: &[Out]) -> Vec<&Control> {
    out.iter()
        .filter_map(|o| {
            if let Out::Control(_, cmd) = o {
                Some(cmd)
            } else {
                None
            }
        })
        .collect()
}
fn launches(out: &[Out]) -> Vec<&Start> {
    out.iter()
        .filter_map(|o| {
            if let Out::Start(_, s) = o {
                Some(s)
            } else {
                None
            }
        })
        .collect()
}
fn change(out: &[Out]) -> &Change {
    out.iter()
        .find_map(|o| {
            if let Out::Send(_, m) = o
                && let ServerMsg::Change(delta) = m.as_ref()
            {
                Some(delta)
            } else {
                None
            }
        })
        .unwrap()
}
