use super::{AFTER, Held, Stage, Step, Wire};
use crate::{
    agents::{Meanwhile, Rest},
    calls::marked,
    failure::{failure, says},
    string,
    words::{Kind, notice},
};
use bc_engine::{Cx, Event};
use bc_proto::{Failure, Outcome, Status};
use serde_json::{Value, json};

impl Wire {
    /// The next turn, when a message waits for one.
    pub(super) fn next(&mut self, cx: &mut Cx) {
        // An agent that may not say when it rests takes a message in between.
        let waits = self.alone && matches!(self.agent.rests, Rest::Said(_));
        if !matches!(self.step, Step::Idle) || waits {
            return;
        }
        while let Some(mut message) = self.waiting.pop_front() {
            if message.pictures && !self.pictures {
                let text = format!("{} does not take pictures.", self.agent.title);
                notice(true, text, &mut self.last, cx);
                cx.events.push(Event::Unread(message.request));
                continue;
            }
            if !self.agent.forgets {
                self.name(cx);
            }
            let stage = match self.agent.meanwhile {
                Meanwhile::Refuses(_) if self.calls.runs_on() => Stage::Sent,
                Meanwhile::Queues if self.alone || self.calls.told => Stage::Behind,
                _ => Stage::Read,
            };
            if stage == Stage::Read {
                if std::mem::take(&mut self.alone) {
                    self.calls.woke(cx);
                } else {
                    cx.events.push(Event::TurnStarted { by_agent: false });
                }
                cx.events.push(Event::Read(message.request));
            }
            let mut params = json!({"sessionId":self.session});
            params["prompt"] = message.prompt;
            self.send(Step::Turn(None), "session/prompt", &params, cx);
            if !matches!(self.agent.meanwhile, Meanwhile::Takes) {
                message.prompt = params["prompt"].take();
                self.step = Step::Turn(Some(Held { message, stage }));
            }
            return;
        }
    }

    pub(super) fn answer(
        &mut self,
        held: Option<Held>,
        answer: Result<&Value, &Value>,
        cx: &mut Cx,
    ) {
        if let Some(held) = held {
            if let (Meanwhile::Refuses(word), Err(error)) = (&self.agent.meanwhile, answer)
                && says(error, &[word])
            {
                // The message waits until the agent is done with what it does by itself.
                self.waiting.push_front(held.message);
                if held.stage != Stage::Read {
                    cx.events.push(Event::TurnStarted { by_agent: true });
                }
                self.alone = true;
                if std::mem::take(&mut self.stopping) {
                    self.interrupt(cx);
                }
                return;
            }
            if held.stage != Stage::Read {
                if std::mem::take(&mut self.alone) {
                    self.end(Outcome::Completed, cx);
                }
                cx.events.push(Event::TurnStarted { by_agent: false });
                cx.events.push(Event::Read(held.message.request));
            }
        }
        self.ended(answer, cx);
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
        self.end(outcome, cx);
        self.next(cx);
    }

    fn end(&mut self, outcome: Outcome, cx: &mut Cx) {
        let status = if outcome == Outcome::Stopped {
            Status::Stopped
        } else {
            Status::Done
        };
        self.words.end_turn(status, cx);
        self.calls.end_turn(&self.paths, &mut self.last, cx);
        self.withdraw(cx);
        cx.events.push(Event::TurnEnded(outcome));
    }

    pub(super) fn update(&mut self, params: &Value, cx: &mut Cx) {
        let update = &params["update"];
        if !self.is_open()
            || params["sessionId"].as_str() != self.session.as_deref()
            || marked(update, self.agent.skips)
        {
            return;
        }
        let text = string(&update["content"], "text");
        let message = string(update, "messageId");
        let kind = string(update, "sessionUpdate");
        let before = cx.events.len();
        // Whether it goes on with something that is there already.
        let mut old = false;
        match kind {
            "agent_message_chunk" if !text.is_empty() => {
                let kind = Kind::Text;
                old = self.words.late(kind, message);
                self.goes_on(cx);
                if let Some(text) = (self.agent.failed)
                    .filter(|_| matches!(self.step, Step::Turn(_)))
                    .and_then(|start| text.trim().strip_prefix(start))
                {
                    self.failed = Some(text.into());
                    return;
                }
                self.words.chunk(kind, message, text, &mut self.last, cx);
            }
            "agent_thought_chunk" => {
                let kind = Kind::Thinking;
                old = self.words.late(kind, message);
                self.words.chunk(kind, message, text, &mut self.last, cx);
            }
            "tool_call" => self.call(update, cx),
            "tool_call_update" => {
                old = true;
                self.calls
                    .update(update, self.stopping, &self.paths, &mut self.last, cx);
            }
            "plan" if self.alone || matches!(self.step, Step::Turn(_)) => {
                self.words.plan(&update["entries"], &mut self.last, cx)
            }
            _ => {}
        }
        if !old && cx.events.len() > before {
            let shown = cx.events.split_off(before);
            self.acts(kind == "tool_call", cx);
            cx.events.extend(shown);
        }
    }

    /// Says once which conversation this is. An agent can forget one in which nobody wrote.
    pub(super) fn name(&mut self, cx: &mut Cx) {
        if !std::mem::replace(&mut self.named, true) {
            cx.events.extend(self.session.clone().map(Event::Session));
        }
    }

    /// The agent does something new. Without a prompt it does that by itself.
    pub(super) fn acts(&mut self, call: bool, cx: &mut Cx) {
        self.name(cx);
        if let Step::Turn(held) = &mut self.step {
            let Some(held) = held.as_mut().filter(|held| held.stage != Stage::Read) else {
                return;
            };
            if held.stage == Stage::Next && call {
                held.stage = Stage::Behind;
            }
            if held.stage != Stage::Behind {
                held.stage = Stage::Read;
                cx.events.push(Event::TurnStarted { by_agent: false });
                cx.events.push(Event::Read(held.message.request));
                return;
            }
        }
        if !std::mem::replace(&mut self.alone, true) {
            cx.events.push(Event::TurnStarted { by_agent: true });
        }
    }

    /// Ends what the agent did by itself when this says that it is done.
    pub(super) fn rests(&mut self, params: &Value, cx: &mut Cx) {
        let update = &params["update"];
        let kind = string(update, "sessionUpdate");
        if params["sessionId"].as_str() != self.session.as_deref() {
            return;
        }
        let over = self.agent.over.iter().find(|(over, _)| *over == kind);
        if let Some(name) = over.and_then(|(_, place)| update.pointer(place)?.as_str()) {
            self.calls
                .over(name, update, &self.paths, &mut self.last, cx);
        }
        let wrote = self.words.writes() && !self.calls.any();
        let done = match self.agent.rests {
            Rest::Said(end) => end == kind,
            Rest::Step(end) => end == kind && wrote,
            Rest::Silent => wrote,
        };
        if matches!(self.agent.rests, Rest::Step(end) if end == kind) {
            self.step_over(wrote);
        }
        let error = Some(&update["error"]).filter(|error| done && error.is_object());
        if error.is_some() && matches!(self.step, Step::Idle) {
            self.acts(false, cx);
        }
        if self.alone && done {
            self.alone = false;
            self.calls.woke(cx);
            self.end(
                match error {
                    Some(error) => Outcome::Failed(failure(self.agent, &self.login, error)),
                    None => Outcome::Completed,
                },
                cx,
            );
            self.next(cx);
        }
    }

    fn step_over(&mut self, wrote: bool) {
        if !wrote {
            // The next one is about the calls that are over as well.
            self.calls.told = false;
        }
        if let Step::Turn(Some(held)) = &mut self.step {
            held.stage = match held.stage {
                Stage::Behind if self.alone && wrote => Stage::Next,
                Stage::Next => Stage::Sent,
                stage => stage,
            };
        }
    }

    pub(super) fn call(&mut self, word: &Value, cx: &mut Cx) {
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

    pub(super) fn interrupt(&mut self, cx: &mut Cx) {
        let queued = matches!(self.agent.meanwhile, Meanwhile::Queues)
            && matches!(&self.step, Step::Turn(Some(held)) if held.stage != Stage::Read);
        if queued && let Step::Turn(Some(held)) = std::mem::replace(&mut self.step, Step::Idle) {
            cx.events.push(Event::Unread(held.message.request));
        }
        self.forget(cx);
        let alone = std::mem::take(&mut self.alone);
        if alone || queued {
            self.calls.told = false;
        }
        if alone {
            self.halt(cx);
        } else if queued {
            self.cancel(cx);
        } else if matches!(self.step, Step::Turn(_)) && !self.stopping {
            self.stopping = true;
            self.cancel(cx);
            self.withdraw(cx);
        }
    }

    /// Ends what the agent does by itself. A cancel is about a prompt, so most do not hear it then.
    fn halt(&mut self, cx: &mut Cx) {
        self.end(Outcome::Stopped, cx);
        if self.agent.joins {
            self.calls.woke(cx);
            let params = json!({"sessionId":self.session,"prompt":[]});
            self.send(Step::Empty, "session/prompt", &params, cx);
            // OpenCode forgets a prompt that is cancelled at once, and goes on. It has read it when it answers this.
            let params = json!({"cwd":self.paths.cwd.to_string_lossy()});
            let list = json!({"jsonrpc":"2.0","id":AFTER,"method":"session/list","params":params});
            cx.lines.push(list.to_string());
        } else if self.close {
            self.calls.stop(cx);
            let params = json!({"sessionId":self.session});
            self.send(Step::Close, "session/close", &params, cx);
        } else {
            self.cancel(cx);
        }
    }

    pub(super) fn cancel(&self, cx: &mut Cx) {
        let params = json!({"sessionId":self.session});
        cx.lines
            .push(json!({"jsonrpc":"2.0","method":"session/cancel","params":params}).to_string());
    }
}
