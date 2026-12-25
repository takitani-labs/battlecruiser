use crate::{
    agents::Agent,
    calls::Calls,
    failure::{self, failure},
    line::frame,
    list, nonempty,
    options::{Offer, Setting},
    string,
    tools::is_diff,
    words::{Kind, Words, notice},
};
use bc_engine::{Command, Cx, Event, Image, Protocol, rows::Paths};
use bc_proto::{Answer, Failure, Outcome, RequestId, Status};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

const VERSION: u64 = 1;

pub(crate) struct Wire {
    agent: &'static Agent,
    paths: Paths,
    login: String,
    /// The conversation. Until it is open, the one to open.
    session: Option<String>,
    settings: VecDeque<Setting>,
    offer: Offer,
    step: Step,
    /// The number of our last request. Each waits for the answer to the one before.
    sent: u64,
    pictures: bool,
    load: bool,
    waiting: VecDeque<Message>,
    stopping: bool,
    /// What the agent wrote instead of failing the turn.
    failed: Option<String>,
    asks: BTreeMap<String, Open>,
    /// The number of the last item.
    last: u64,
    words: Words,
    calls: Calls,
}

/// What the last request was for.
enum Step {
    Hello,
    Open,
    Setting(Setting),
    Turn,
    /// Nothing. It is there for the next message.
    Idle,
    /// It could not open the conversation.
    Over(Failure),
}

struct Message {
    request: RequestId,
    text: String,
    pictures: Vec<Image>,
}

struct Open {
    id: Value,
    options: Vec<(String, Value)>,
    call: String,
}

impl Wire {
    pub fn new(
        agent: &'static Agent,
        paths: Paths,
        login: String,
        session: Option<String>,
        model: Option<String>,
        effort: Option<String>,
    ) -> Self {
        let settings = (agent.mode.map(Setting::Mode).into_iter())
            .chain(model.map(Setting::Model))
            .chain(effort.map(Setting::Effort));
        Self {
            agent,
            paths,
            login,
            session,
            settings: settings.collect(),
            offer: Offer::default(),
            step: Step::Hello,
            sent: 0,
            pictures: false,
            load: false,
            waiting: VecDeque::new(),
            stopping: false,
            failed: None,
            asks: BTreeMap::new(),
            last: 0,
            words: Words::default(),
            calls: Calls::new(agent.names_first),
        }
    }

    fn send(&mut self, step: Step, method: &str, params: Value, cx: &mut Cx) {
        self.step = step;
        self.sent += 1;
        let mut line = json!({"jsonrpc":"2.0","id":self.sent,"method":method});
        // Inside json! it would copy every picture again.
        line["params"] = params;
        cx.lines.push(line.to_string());
    }

    fn answered(&mut self, answer: Result<&Value, &Value>, cx: &mut Cx) {
        match (std::mem::replace(&mut self.step, Step::Idle), answer) {
            (Step::Hello, Ok(hello)) => self.hello(hello, cx),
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
                match answer {
                    Ok(answer) => self.offer.answered(answer),
                    Err(error) => {
                        let title = self.agent.title;
                        let why = failure::message(error);
                        let text = match setting {
                            Setting::Mode(_) => format!(
                                "{title} may ask before it acts. It did not take full access: {why}"
                            ),
                            Setting::Model(id) | Setting::Effort(id) => {
                                format!("{title} did not take \"{id}\": {why}")
                            }
                        };
                        notice(true, text, &mut self.last, cx);
                    }
                }
                self.settle(cx);
            }
            (Step::Turn, answer) => self.ended(answer, cx),
            (step @ (Step::Idle | Step::Over(_)), _) => self.step = step,
        }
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
        if self.session.is_none() {
            let params = json!({"cwd":self.paths.cwd.to_string_lossy(),"mcpServers":[]});
            self.send(Step::Open, "session/new", params, cx);
        } else if can["sessionCapabilities"]["resume"].is_object() {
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
        self.send(Step::Open, method, params, cx);
    }

    fn opened(&mut self, answer: &Value, cx: &mut Cx) {
        self.offer = Offer::read(answer);
        // An old conversation runs on what it was set to, which says nothing about the account.
        let models = if self.session.is_none() {
            self.offer.models()
        } else {
            Vec::new()
        };
        if let Some(id) = nonempty(&answer["sessionId"]) {
            self.session = Some(id.into());
        }
        let Some(id) = &self.session else {
            let message = format!("{} did not open a conversation.", self.agent.title);
            return self.give_up(Failure::Agent { message }, cx);
        };
        cx.events.push(Event::Session(id.clone()));
        if !models.is_empty() {
            cx.events.push(Event::Models(models));
        }
        self.settle(cx);
    }

    fn settle(&mut self, cx: &mut Cx) {
        while let Some(setting) = self.settings.pop_front() {
            match self.offer.request(&setting) {
                Ok(None) => {}
                Ok(Some((method, mut params))) => {
                    params["sessionId"] = json!(self.session);
                    return self.send(Step::Setting(setting), method, params, cx);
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

    /// The next turn, when a message waits for one.
    fn next(&mut self, cx: &mut Cx) {
        while let Some(message) = self.waiting.pop_front() {
            if !message.pictures.is_empty() && !self.pictures {
                let text = format!("{} does not take pictures.", self.agent.title);
                notice(true, text, &mut self.last, cx);
                cx.events.push(Event::Unread(message.request));
                continue;
            }
            cx.events.push(Event::TurnStarted { by_agent: false });
            cx.events.push(Event::Read(message.request));
            let mut prompt = Vec::with_capacity(message.pictures.len() + 1);
            for picture in message.pictures {
                let mut block = json!({"type":"image","mimeType":picture.media_type});
                block["data"] = Value::String(picture.base64);
                prompt.push(block);
            }
            if prompt.is_empty() || !message.text.trim().is_empty() {
                let mut block = json!({"type":"text"});
                block["text"] = Value::String(message.text);
                prompt.push(block);
            }
            let mut params = json!({"sessionId":self.session});
            params["prompt"] = Value::Array(prompt);
            return self.send(Step::Turn, "session/prompt", params, cx);
        }
    }

    fn ended(&mut self, answer: Result<&Value, &Value>, cx: &mut Cx) {
        let title = self.agent.title;
        let stopping = std::mem::take(&mut self.stopping);
        let sentence = |message: String| Failure::Agent { message };
        let reason = answer.map(|answer| string(answer, "stopReason"));
        let outcome = match (reason, self.failed.take()) {
            (Ok("cancelled"), _) => Outcome::Stopped,
            (Err(_), _) if stopping => Outcome::Stopped,
            (Err(error), _) => Outcome::Failed(failure(self.agent, &self.login, error)),
            (Ok(_), Some(text)) => {
                Outcome::Failed(failure(self.agent, &self.login, &json!({"message":text})))
            }
            (Ok("refusal"), _) => {
                Outcome::Failed(sentence(format!("{title} declined to answer this.")))
            }
            (Ok("max_tokens"), _) => Outcome::Failed(sentence(format!(
                "{title} reached the longest answer that its model can give."
            ))),
            (Ok("max_turn_requests"), _) => Outcome::Failed(sentence(format!(
                "{title} reached its limit of steps in one turn."
            ))),
            (Ok(_), None) => Outcome::Completed,
        };
        let status = if outcome == Outcome::Stopped {
            Status::Stopped
        } else {
            Status::Done
        };
        self.words.end_turn(status, cx);
        self.calls.end_turn(&self.paths, &mut self.last, cx);
        self.withdraw(cx);
        cx.events.push(Event::TurnEnded(outcome));
        self.next(cx);
    }

    fn update(&mut self, params: &Value, cx: &mut Cx) {
        let update = &params["update"];
        let child = |name| !update["_meta"][name].is_null();
        if !matches!(self.step, Step::Turn | Step::Idle | Step::Setting(_))
            || params["sessionId"].as_str() != self.session.as_deref()
            || self.agent.child.is_some_and(child)
        {
            return;
        }
        let turn = matches!(self.step, Step::Turn);
        let text = string(&update["content"], "text");
        let message = string(update, "messageId");
        match string(update, "sessionUpdate") {
            "agent_message_chunk" if !text.is_empty() => {
                self.goes_on(cx);
                let failed = self.agent.failed.filter(|_| turn);
                if let Some(text) = failed.and_then(|start| text.trim().strip_prefix(start)) {
                    self.failed = Some(text.into());
                    return;
                }
                let kind = if turn { Kind::Text } else { Kind::Notice };
                self.words.chunk(kind, message, text, &mut self.last, cx);
            }
            "agent_thought_chunk" if turn => {
                let kind = Kind::Thinking;
                self.words.chunk(kind, message, text, &mut self.last, cx);
            }
            "tool_call" if turn => self.call(update, cx),
            "tool_call_update" if turn => {
                self.calls
                    .update(update, self.stopping, &self.paths, &mut self.last, cx);
            }
            "plan" if turn => self.words.plan(&update["entries"], &mut self.last, cx),
            _ => {}
        }
    }

    fn call(&mut self, word: &Value, cx: &mut Cx) {
        if self.calls.begin(word) {
            self.goes_on(cx);
            self.words.close(Status::Done, cx);
        }
        self.calls
            .update(word, self.stopping, &self.paths, &mut self.last, cx);
    }

    /// What it called a failure did not end the turn.
    fn goes_on(&mut self, cx: &mut Cx) {
        if let Some(text) = self.failed.take() {
            notice(true, text, &mut self.last, cx);
        }
    }

    fn request(&mut self, id: &Value, method: &str, params: &Value, cx: &mut Cx) {
        let options: Vec<_> = list(&params["options"])
            .iter()
            .filter(|option| nonempty(&option["optionId"]).is_some())
            .map(|option| (string(option, "kind").into(), option["optionId"].clone()))
            .collect();
        let error = if method != "session/request_permission" {
            json!({"code":-32601,"message":"Method not found"})
        } else if options.is_empty() {
            json!({"code":-32602,"message":"Invalid params"})
        } else {
            let call = &params["toolCall"];
            let open = Open {
                id: id.clone(),
                options,
                call: string(call, "toolCallId").into(),
            };
            let ask = id.to_string();
            if self.stopping {
                open.answer(None, cx);
            } else if !self.asks.contains_key(&ask) {
                if matches!(self.step, Step::Turn) && call.is_object() {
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
                self.asks.insert(ask, open);
            }
            return;
        };
        cx.lines
            .push(json!({"jsonrpc":"2.0","id":id,"error":error}).to_string());
    }

    fn interrupt(&mut self, cx: &mut Cx) {
        self.forget(cx);
        if !matches!(self.step, Step::Turn) || self.stopping {
            return;
        }
        self.stopping = true;
        let params = json!({"sessionId":self.session});
        cx.lines
            .push(json!({"jsonrpc":"2.0","method":"session/cancel","params":params}).to_string());
        self.withdraw(cx);
    }

    fn withdraw(&mut self, cx: &mut Cx) {
        for (ask, open) in std::mem::take(&mut self.asks) {
            open.answer(None, cx);
            cx.events.push(Event::AskWithdrawn(ask));
        }
    }
}

impl Open {
    /// Without an answer the turn was stopped.
    fn answer(self, answer: Option<Answer>, cx: &mut Cx) {
        let kinds = match answer {
            Some(Answer::Allow) => ["allow_once", "allow_always"],
            Some(_) => ["reject_once", "reject_always"],
            None => ["", ""],
        };
        let option = kinds
            .iter()
            .find_map(|kind| self.options.iter().find(|(k, _)| k == kind));
        let outcome = match option {
            Some((_, id)) => json!({"outcome":"selected","optionId":id}),
            None => json!({"outcome":"cancelled"}),
        };
        cx.lines
            .push(json!({"jsonrpc":"2.0","id":self.id,"result":{"outcome":outcome}}).to_string());
    }
}

impl Protocol for Wire {
    fn open(&mut self, cx: &mut Cx) {
        let params = json!({
            "protocolVersion":VERSION,
            "clientCapabilities":{
                "fs":{"readTextFile":false,"writeTextFile":false},"terminal":false
            },
            "clientInfo":{
                "name":"battlecruiser","title":"Battlecruiser","version":env!("CARGO_PKG_VERSION")
            }
        });
        self.send(Step::Hello, "initialize", params, cx);
    }

    fn command(&mut self, command: Command, cx: &mut Cx) {
        match command {
            Command::Message {
                request,
                text,
                pictures,
            } => {
                self.waiting.push_back(Message {
                    request,
                    text,
                    pictures,
                });
                match &self.step {
                    Step::Idle => self.next(cx),
                    Step::Over(failure) => self.give_up(failure.clone(), cx),
                    _ => {}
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
                if let Some(open) = self.asks.remove(&ask) {
                    self.calls.answered(&open.call, answer != Answer::Allow);
                    open.answer(Some(answer), cx);
                }
            }
        }
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let Some(frame) = frame(line) else {
            return;
        };
        let id = &frame["id"];
        let asks = id.is_string() || id.is_number();
        match frame["method"].as_str() {
            Some(method) if asks => self.request(id, method, &frame["params"], cx),
            Some("session/update") => self.update(&frame["params"], cx),
            Some("$/cancel_request") => {
                let ask = frame["params"]["requestId"].to_string();
                if let Some(open) = self.asks.remove(&ask) {
                    open.answer(None, cx);
                    cx.events.push(Event::AskWithdrawn(ask));
                }
            }
            Some(_) => {}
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
