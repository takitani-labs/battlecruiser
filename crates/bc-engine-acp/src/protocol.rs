use crate::{
    agents::{self, Agent},
    calls::Calls,
    failure::{self, failure},
    list, nonempty,
    options::{KnownEfforts, Offer, Setting},
    permission::Permission,
    tools::is_diff,
    words::{Words, notice},
};
use bc_engine::{Command, Cx, Event, Image, Protocol, frame, rows::Paths};
use bc_proto::{Answer, Failure, Outcome, RequestId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

mod replay;
mod turn;
pub(crate) use replay::Replay;

pub(crate) const VERSION: u64 = 1;

/// The number of the request that follows an empty prompt.
const AFTER: &str = "after";

#[derive(Serialize, Deserialize)]
pub(crate) struct Wire {
    #[serde(with = "agents::by_name")]
    agent: &'static Agent,
    paths: Paths,
    login: String,
    /// The conversation. Until it is open, the one to open.
    session: Option<String>,
    /// The folder of the session to copy. None when the thread goes on in the session itself.
    #[serde(default)]
    source: Option<std::path::PathBuf>,
    named: bool,
    settings: Vec<Setting>,
    /// Those that are still to be made.
    unset: VecDeque<Setting>,
    offer: Offer,
    /// Per-model efforts read from a local catalog for agents that take effort via CLI config.
    #[serde(default)]
    catalog_efforts: BTreeMap<String, KnownEfforts>,
    step: Step,
    /// The number of our last request. Each waits for the answer to the one before.
    sent: u64,
    pictures: bool,
    load: bool,
    close: bool,
    waiting: VecDeque<Message>,
    /// A turn is open that the agent began by itself.
    alone: bool,
    stopping: bool,
    /// What the agent wrote instead of failing the turn.
    failed: Option<String>,
    asks: BTreeMap<String, Permission>,
    /// The number of the last item.
    last: u64,
    words: Words,
    calls: Calls,
}

/// What the last request was for.
#[derive(Serialize, Deserialize)]
enum Step {
    Hello,
    Fork,
    Open,
    Setting(Setting),
    /// The message is there for an agent that may not take it at once.
    Turn(Option<Held>),
    /// To end what the agent does by itself. The conversation is opened again after that.
    Close,
    /// An empty prompt to the same end. It is cancelled once the agent has read it.
    Empty,
    /// Nothing. It is there for the next message.
    Idle,
    /// It could not open the conversation.
    Over(Failure),
}

#[derive(Serialize, Deserialize)]
struct Message {
    request: RequestId,
    pictures: bool,
    /// The blocks of the prompt.
    prompt: Value,
}

#[derive(Serialize, Deserialize)]
struct Held {
    message: Message,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Stage {
    /// The agent does something by itself first.
    Behind,
    /// That seems to be over, but a call that comes now still belongs to it.
    Next,
    /// All that comes now is about the message.
    Sent,
    Read,
}

impl Message {
    fn new(
        request: RequestId,
        history: Option<String>,
        text: String,
        pictures: Vec<Image>,
    ) -> Self {
        let any = !pictures.is_empty();
        let prompt = bc_engine::prompt_blocks(history, text, pictures, |picture| {
            let mut block = json!({"type":"image","mimeType":picture.media_type});
            // Inside json! it would be copied.
            block["data"] = Value::String(picture.base64);
            block
        });
        Self {
            request,
            pictures: any,
            prompt,
        }
    }
}

impl Wire {
    pub fn new(
        agent: &'static Agent,
        paths: Paths,
        login: String,
        session: Option<String>,
        settings: Vec<Setting>,
        source: Option<std::path::PathBuf>,
        catalog_efforts: BTreeMap<String, KnownEfforts>,
    ) -> Self {
        Self {
            agent,
            paths,
            login,
            session,
            source,
            named: false,
            settings,
            unset: VecDeque::new(),
            offer: Offer::default(),
            catalog_efforts,
            step: Step::Hello,
            sent: 0,
            pictures: false,
            load: false,
            close: false,
            waiting: VecDeque::new(),
            alone: false,
            stopping: false,
            failed: None,
            asks: BTreeMap::new(),
            last: 0,
            words: Words::default(),
            calls: Calls::new(agent),
        }
    }

    fn send(&mut self, step: Step, method: &str, params: &Value, cx: &mut Cx) {
        self.step = step;
        self.sent += 1;
        let id = self.sent;
        // Inside json! it would copy every picture again.
        cx.lines.push(format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#
        ));
    }

    fn answered(&mut self, answer: Result<&Value, &Value>, cx: &mut Cx) {
        match (std::mem::replace(&mut self.step, Step::Idle), answer) {
            (Step::Hello, Ok(hello)) => self.hello(hello, cx),
            (Step::Fork, Ok(answer)) => {
                let grok = self.agent.copy == agents::CopySession::Grok;
                let field = if grok { "newSessionId" } else { "sessionId" };
                let Some(id) =
                    nonempty(&answer[field]).filter(|id| Some(*id) != self.session.as_deref())
                else {
                    return self.cannot_copy("did not give the copy a new session id", cx);
                };
                self.session = Some(id.into());
                self.name(cx);
                if grok {
                    self.reopen("session/resume", cx);
                } else {
                    self.opened(answer, cx);
                }
            }
            (Step::Fork, Err(error)) => {
                let why = if failure::no_session(self.agent, error) {
                    Failure::NoSession
                } else {
                    failure(self.agent, &self.login, error)
                };
                self.give_up(why, cx);
            }
            (Step::Open, Ok(session)) => self.opened(session, cx),
            (Step::Hello, Err(error)) => {
                self.give_up(failure(self.agent, &self.login, error), cx);
            }
            (Step::Open, Err(error)) => {
                let failure = if self.session.is_none() {
                    failure(self.agent, &self.login, error)
                } else if std::mem::take(&mut self.load) {
                    // Antigravity says no more than that when it cannot resume.
                    return self.reopen("session/load", cx);
                } else if failure::no_session(self.agent, error) {
                    Failure::NoSession
                } else {
                    failure(self.agent, &self.login, error)
                };
                self.give_up(failure, cx);
            }
            (Step::Setting(setting), answer) => {
                if let Setting::Mode(id) = &setting {
                    if self.agent.mode == Some(id.as_str()) {
                        cx.events
                            .push(Event::Mode(self.agent.runs_in(answer.is_ok())));
                    } else if let Err(error) = answer {
                        let message = format!(
                            "{} refused mode {id}. {}",
                            self.agent.title,
                            failure::message(error)
                        );
                        return self.give_up(Failure::Agent { message }, cx);
                    }
                }
                match answer {
                    Ok(answer) => {
                        let model = self.offer.answered(answer, &setting, &self.catalog_efforts);
                        cx.events.extend(model.map(Event::Model));
                    }
                    Err(error) => {
                        let title = self.agent.title;
                        let why = failure::message(error);
                        let text = match setting {
                            Setting::Mode(_) => format!(
                                "{title} may ask before it acts. It did not take full access: {why}"
                            ),
                            Setting::Model(id)
                            | Setting::DefaultModel(id)
                            | Setting::Effort(id) => {
                                format!("{title} did not take \"{id}\": {why}")
                            }
                            Setting::DefaultEffort | Setting::OwnEffort(_) => {
                                format!("{title} did not go back to its default effort: {why}")
                            }
                        };
                        notice(true, text, &mut self.last, cx);
                    }
                }
                self.settle(cx);
            }
            (Step::Turn(held), answer) => self.answer(held, answer, cx),
            (Step::Close, _) => self.reopen("session/resume", cx),
            (Step::Empty, _) => self.next(cx),
            (step @ (Step::Idle | Step::Over(_)), _) => self.step = step,
        }
    }

    fn cannot_copy(&mut self, why: &str, cx: &mut Cx) {
        let message = format!(
            "{} {why}. The original session was left as it was.",
            self.agent.title
        );
        self.give_up(Failure::Agent { message }, cx);
    }

    fn hello(&mut self, hello: &Value, cx: &mut Cx) {
        if hello["protocolVersion"] != VERSION {
            let title = self.agent.title;
            let message =
                format!("{title} speaks another version of its protocol than Battlecruiser.");
            return self.give_up(Failure::Agent { message }, cx);
        }
        let can = &hello["agentCapabilities"];
        self.pictures = can["promptCapabilities"]["image"] == true;
        self.load = can["loadSession"] == true;
        let sessions = &can["sessionCapabilities"];
        self.close = sessions["close"].is_object();
        if self.session.is_none() {
            let params = json!({"cwd":self.paths.cwd.to_string_lossy(),"mcpServers":[]});
            self.send(Step::Open, "session/new", &params, cx);
        } else if let Some(source) = &self.source {
            let cwd = self.paths.cwd.to_string_lossy();
            if self.agent.copy == agents::CopySession::Grok {
                let params = json!({"sourceSessionId":self.session,"sourceCwd":source.to_string_lossy(),"newCwd":cwd});
                self.send(Step::Fork, "_x.ai/session/fork", &params, cx);
            } else if sessions["fork"].is_object() {
                let params = json!({"sessionId":self.session,"cwd":cwd,"mcpServers":[]});
                self.send(Step::Fork, "session/fork", &params, cx);
            } else {
                self.cannot_copy("did not offer to copy a session", cx);
            }
        } else if sessions["resume"].is_object() {
            self.reopen("session/resume", cx);
        } else if std::mem::take(&mut self.load) {
            self.reopen("session/load", cx);
        } else {
            self.give_up(Failure::NoSession, cx);
        }
    }

    fn reopen(&mut self, method: &str, cx: &mut Cx) {
        let params = json!({
            "sessionId":self.session,"cwd":self.paths.cwd.to_string_lossy(),"mcpServers":[]
        });
        self.send(Step::Open, method, &params, cx);
    }

    fn opened(&mut self, answer: &Value, cx: &mut Cx) {
        self.offer = Offer::read(answer);
        self.offer.with_known_efforts(&self.catalog_efforts);
        let models = if self.session.is_none() {
            let Some(id) = nonempty(&answer["sessionId"]) else {
                let message = format!("{} did not open a conversation.", self.agent.title);
                return self.give_up(Failure::Agent { message }, cx);
            };
            self.session = Some(id.into());
            self.offer.is_new();
            let models = self
                .offer
                .models(self.agent.efforts, self.agent.effort_config);
            (!models.is_empty()).then_some(Event::Models(models))
        } else {
            // It runs on what it was set to, so nothing says which model comes first.
            self.offer.model().map(Event::Model)
        };
        cx.events.extend(models);
        self.unset = self.settings.iter().cloned().collect();
        self.settle(cx);
    }

    fn is_open(&self) -> bool {
        matches!(self.step, Step::Turn(_) | Step::Idle | Step::Setting(_))
    }

    fn settle(&mut self, cx: &mut Cx) {
        while let Some(setting) = self.unset.pop_front() {
            match self.offer.request(&setting) {
                Ok(None) => {}
                Ok(Some((method, mut params))) => {
                    params["sessionId"] = json!(self.session);
                    return self.send(Step::Setting(setting), method, &params, cx);
                }
                Err(missing) => {
                    let title = self.agent.title;
                    let text = format!("{title} has {missing}, so it runs on its own.");
                    notice(true, text, &mut self.last, cx);
                }
            }
        }
        self.next(cx);
    }

    fn give_up(&mut self, failure: Failure, cx: &mut Cx) {
        let outcome = Outcome::Failed(failure.clone());
        self.step = Step::Over(failure);
        cx.events.push(Event::TurnEnded(outcome));
        self.forget(cx);
    }

    fn forget(&mut self, cx: &mut Cx) {
        let unread = self.waiting.drain(..).map(|m| Event::Unread(m.request));
        cx.events.extend(unread);
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value, cx: &mut Cx) {
        let error = if method != "session/request_permission" {
            json!({"code":-32601,"message":"Method not found"})
        } else if let Some(permission) = Permission::read(id, params) {
            return self.asked(id.to_string(), permission, &params["toolCall"], cx);
        } else {
            json!({"code":-32602,"message":"Invalid params"})
        };
        cx.lines
            .push(json!({"jsonrpc":"2.0","id":id,"error":error}).to_string());
    }

    fn asked(&mut self, ask: String, permission: Permission, call: &Value, cx: &mut Cx) {
        if self.stopping || !self.is_open() {
            return permission.answer(None, cx);
        }
        if self.asks.contains_key(&ask) {
            return;
        }
        self.acts(true, cx);
        if call.is_object() {
            // It says what the call is, and in its text only why it asks.
            let mut word = call.clone();
            let mut diffs = list(&call["content"])
                .iter()
                .filter(|b| is_diff(b))
                .peekable();
            word["content"] = match diffs.peek() {
                Some(_) => diffs.cloned().collect(),
                None => Value::Null,
            };
            self.call(&word, cx);
        }
        cx.events.push(Event::Asked {
            ask: ask.clone(),
            what: self.calls.ask(call, &self.paths),
        });
        self.asks.insert(ask, permission);
    }

    fn withdraw(&mut self, cx: &mut Cx) {
        for (ask, permission) in std::mem::take(&mut self.asks) {
            permission.answer(None, cx);
            cx.events.push(Event::AskWithdrawn(ask));
        }
    }
}

pub(crate) fn initialize() -> Value {
    json!({
        "protocolVersion":VERSION,
        "clientCapabilities":{
            "fs":{"readTextFile":false,"writeTextFile":false},"terminal":false
        },
        "clientInfo":{
            "name":"battlecruiser","title":"Battlecruiser","version":env!("CARGO_PKG_VERSION")
        }
    })
}

impl Protocol for Wire {
    fn open(&mut self, cx: &mut Cx) {
        let params = initialize();
        self.send(Step::Hello, "initialize", &params, cx);
    }

    fn command(&mut self, command: Command, cx: &mut Cx) {
        match command {
            Command::Message {
                request,
                history,
                text,
                pictures,
            } => {
                self.waiting
                    .push_back(Message::new(request, history, text, pictures));
                match &self.step {
                    Step::Over(failure) => self.give_up(failure.clone(), cx),
                    _ => self.next(cx),
                }
            }
            Command::TakeBack(id) => {
                let before = self.waiting.len();
                self.waiting.retain(|message| message.request != id);
                if self.waiting.len() < before {
                    cx.events.push(Event::Unread(id));
                }
            }
            Command::Interrupt => self.interrupt(cx),
            Command::Answer { ask, answer } => {
                if let Some(permission) = self.asks.remove(&ask) {
                    self.calls
                        .answered(&permission.call, answer != Answer::Allow);
                    permission.answer(Some(answer), cx);
                }
            }
        }
    }

    fn save(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let Some(frame) = frame(line) else {
            let asks = |words| String::from_utf8_lossy(line).contains(words);
            if matches!(self.step, Step::Hello | Step::Open) && self.agent.asks.is_some_and(asks) {
                let command = self.login.clone();
                self.give_up(Failure::SignedOut { command }, cx);
            }
            return;
        };
        let id = &frame["id"];
        let asks = id.is_string() || id.is_number();
        match frame["method"].as_str() {
            Some(method) if asks => self.request(id, method, &frame["params"], cx),
            Some("session/update") => {
                let params = &frame["params"];
                if self.is_open()
                    && params["sessionId"].as_str() == self.session.as_deref()
                    && let Some(commands) = crate::commands::advertised(&params["update"])
                {
                    cx.events.push(Event::Commands(commands));
                    return;
                }
                self.update(params, cx);
                self.rests(params, cx);
            }
            Some("$/cancel_request") => {
                let ask = frame["params"]["requestId"].to_string();
                if let Some(permission) = self.asks.remove(&ask) {
                    permission.answer(None, cx);
                    cx.events.push(Event::AskWithdrawn(ask));
                }
            }
            Some(_) => self.rests(&frame["params"], cx),
            None if *id == AFTER => {
                if matches!(self.step, Step::Empty) {
                    self.cancel(cx);
                }
            }
            None if *id == self.sent => {
                if frame["error"].is_object() {
                    self.answered(Err(&frame["error"]), cx);
                } else if frame.get("result").is_some() {
                    self.answered(Ok(&frame["result"]), cx);
                }
            }
            None => {}
        }
    }
}
