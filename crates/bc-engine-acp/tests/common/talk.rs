use crate::common;
use bc_engine::{Command, Cx, Event, Protocol};
use bc_proto::{Mode, RequestId};
use serde_json::{Value, json};

/// A conversation with an agent that says what the test wants.
pub struct Talk {
    wire: Box<dyn Protocol>,
    /// What the engine wrote since a test took it.
    pub lines: Vec<Value>,
    /// The number of the last request.
    pub id: Value,
    /// The conversation, once the engine named it.
    pub session: Option<String>,
    /// The last one that the engine told.
    pub mode: Option<Mode>,
}

impl Talk {
    /// Before the agent said anything.
    pub fn new(open: Value) -> Self {
        let mut talk = Self {
            wire: common::wire(&open),
            lines: Vec::new(),
            id: Value::Null,
            session: None,
            mode: None,
        };
        let mut cx = Cx::default();
        talk.wire.open(&mut cx);
        talk.keep(cx);
        talk
    }

    /// In the conversation `s`, before the first message.
    pub fn open(agent: &str) -> Self {
        let mut talk = Self::new(json!({"agent":agent}));
        talk.hello(json!({}));
        talk.answer(json!({"sessionId":"s"}));
        if talk.lines.last().unwrap()["method"] == "session/set_mode" {
            talk.answer(json!({}));
        }
        talk.lines.clear();
        talk
    }

    /// In its first turn.
    pub fn turn(agent: &str) -> Self {
        let mut talk = Self::open(agent);
        talk.message(1);
        talk.lines.clear();
        talk
    }

    fn keep(&mut self, cx: Cx) -> Vec<Event> {
        for line in cx.lines {
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["method"].is_string() && !line["id"].is_null() {
                self.id = line["id"].clone();
            }
            self.lines.push(line);
        }
        let mut events = cx.events;
        events.retain(|event| match event {
            Event::Session(id) => {
                assert_eq!(self.session.replace(id.clone()), None);
                false
            }
            Event::Mode(mode) => {
                self.mode = Some(mode.clone());
                false
            }
            _ => true,
        });
        events
    }

    pub fn raw(&mut self, line: &[u8]) -> Vec<Event> {
        let mut cx = Cx::default();
        self.wire.line(line, &mut cx);
        self.keep(cx)
    }

    pub fn says(&mut self, frame: Value) -> Vec<Event> {
        self.raw(frame.to_string().as_bytes())
    }

    pub fn answer(&mut self, result: Value) -> Vec<Event> {
        self.says(json!({"jsonrpc":"2.0","id":self.id,"result":result}))
    }

    pub fn hello(&mut self, can: Value) -> Vec<Event> {
        self.answer(json!({"protocolVersion":1,"agentCapabilities":can}))
    }

    pub fn update(&mut self, update: Value) -> Vec<Event> {
        self.says(json!({"method":"session/update","params":{"sessionId":"s","update":update}}))
    }

    pub fn told(&mut self, command: Command) -> Vec<Event> {
        let mut cx = Cx::default();
        self.wire.command(command, &mut cx);
        self.keep(cx)
    }

    /// A message with the number as its id and its text.
    pub fn message(&mut self, n: u128) -> Vec<Event> {
        self.told(Command::Message {
            request: RequestId::from_u128(n),
            history: None,
            text: n.to_string(),
            pictures: vec![],
        })
    }
}
