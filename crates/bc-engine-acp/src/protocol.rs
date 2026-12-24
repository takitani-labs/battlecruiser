use crate::{
    agents::Agent,
    calls::Calls,
    failure::{self, failure},
    list, nonempty,
    options::{Offer, Setting},
    string,
    words::{Kind, Words, notice},
};
use bc_engine::{Command, Cx, Event, Image, Protocol, rows::Paths};
use bc_proto::{Answer, Failure, Outcome, RequestId, Status};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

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
    Over,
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
            (Step::Hello, Ok(hello)) => self.hello(&hello["agentCapabilities"], cx),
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
                        self.refused(&setting, Some(failure::message(error)), cx);
                    }
                }
                self.settle(cx);
            }
            (Step::Turn, answer) => self.ended(answer, cx),
            (step @ (Step::Idle | Step::Over), _) => self.step = step,
        }
    }

    fn hello(&mut self, can: &Value, cx: &mut Cx) {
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
                Err(()) => self.refused(&setting, None, cx),
            }
        }
        self.step = Step::Idle;
        self.next(cx);
    }

    /// `why` when the agent said no, none when it does not offer that.
    fn refused(&mut self, setting: &Setting, why: Option<String>, cx: &mut Cx) {
        let title = self.agent.title;
        let text = match (setting, why) {
            (Setting::Mode(_), why) => format!(
                "{title} may ask before it acts. It did not take full access: {}",
                why.unwrap_or_default()
            ),
            (Setting::Model(id) | Setting::Effort(id), Some(why)) => {
                format!("{title} did not take \"{id}\": {why}")
            }
            (Setting::Model(id), None) => {
                format!("{title} has no model \"{id}\" here, so it runs on its own.")
            }
            (Setting::Effort(id), None) => {
                format!("{title} has no effort \"{id}\" for this model, so it runs on its own.")
            }
        };
        notice(true, text, &mut self.last, cx);
    }

    fn give_up(&mut self, failure: Failure, cx: &mut Cx) {
        self.step = Step::Over;
        cx.events.push(Event::TurnEnded(Outcome::Failed(failure)));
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
            self.stopping = false;
            self.words.close(Status::Done, cx);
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
        let sentence = |message: String| Failure::Agent { message };
        let reason = answer.map(|answer| string(answer, "stopReason"));
        let outcome = match (reason, self.failed.take()) {
            (Ok("cancelled"), _) => Outcome::Stopped,
            (Err(_), _) if self.stopping => Outcome::Stopped,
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
        self.calls.end_turn(cx);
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
            "tool_call" | "tool_call_update" if turn => {
                if self.calls.is_new(update) {
                    self.goes_on(cx);
                    self.words.close(Status::Done, cx);
                }
                self.calls
                    .update(update, self.stopping, &self.paths, &mut self.last, cx);
            }
            "plan" if turn => self.words.plan(&update["entries"], &mut self.last, cx),
            _ => {}
        }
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
            "protocolVersion":1,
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
                match self.step {
                    Step::Idle => self.next(cx),
                    Step::Over => self.forget(cx),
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
                    if answer != Answer::Allow {
                        self.calls.deny(&open.call);
                    }
                    open.answer(Some(answer), cx);
                }
            }
        }
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let Ok(frame) = serde_json::from_slice::<Value>(line)
            .or_else(|_| serde_json::from_slice(&whole_characters(line)))
        else {
            return;
        };
        let id = &frame["id"];
        let asks = id.is_string() || id.is_number();
        match frame["method"].as_str() {
            Some(method) if asks => self.request(id, method, &frame["params"], cx),
            Some("session/update") => self.update(&frame["params"], cx),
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

/// JavaScript cuts text between the two halves of an emoji and writes the half that is left, which serde_json refuses.
fn whole_characters(line: &[u8]) -> Vec<u8> {
    let unit = |at: usize| {
        let hex = line.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
    };
    let mut out = Vec::with_capacity(line.len());
    let mut at = 0;
    while let Some(byte) = line.get(at) {
        let length = match (unit(at), unit(at + 6)) {
            (Some(0xd800..=0xdbff), Some(0xdc00..=0xdfff)) => 12,
            (Some(0xd800..=0xdfff), _) => {
                out.extend_from_slice(b"\\ufffd");
                at += 6;
                continue;
            }
            _ if *byte == b'\\' => 2,
            _ => 1,
        };
        out.extend(line.iter().skip(at).take(length));
        at += length;
    }
    out
}
