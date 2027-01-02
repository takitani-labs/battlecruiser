use crate::{
    asks::Asks,
    commands,
    failure::{self, Limits, failure},
    items::Items,
    list,
    messages::Messages,
    nonempty,
    rpc::{Rpc, Sent},
    string,
};
use bc_engine::{Command, Cx, Event, Image, Protocol, mode_in_words, rows::Paths};
use bc_proto::{Failure, Model, Notice, Outcome, RequestId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

/// The client's environment may contain credentials even when the server starts with a clean home.
pub fn exec_request(raw: &str) -> serde_json::Result<Vec<u8>> {
    let mut request: Value = serde_json::from_str(raw)?;
    if request["method"] == "process/start"
        && let Some(params) = request["params"].as_object_mut()
    {
        params.insert("env".into(), json!({
            "PATH":"/usr/bin:/bin", "HOME":"/home/worker", "SHELL":"/bin/bash", "LANG":"C.UTF-8",
            "CODEX_HOME":"/home/worker/.codex"
        }));
    }
    serde_json::to_vec(&request)
}

/// How it answers to "danger-full-access". The rules of an organization can put another one in its place.
pub(crate) const FULL: &str = "dangerFullAccess";

/// Long, and said again at the end of the item.
const UNHEARD: [&str; 4] = [
    "item/commandExecution/outputDelta",
    "item/fileChange/patchUpdated",
    "item/reasoning/textDelta",
    "turn/diff/updated",
];

/// The parameters of the first request.
pub(crate) fn hello() -> Value {
    let version = env!("CARGO_PKG_VERSION");
    json!({
        "clientInfo":{"name":"battlecruiser","title":"Battlecruiser","version":version},
        "capabilities":{
            "experimentalApi":true,"requestAttestation":false,"optOutNotificationMethods":UNHEARD
        }
    })
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) enum Access {
    Supervised,
    Edits,
    Auto,
}

impl Access {
    pub fn id(self) -> &'static str {
        match self {
            Self::Supervised => "codex:supervised",
            Self::Edits => "codex:edits",
            Self::Auto => "codex:auto",
        }
    }

    pub fn choice(self) -> bc_proto::ModeChoice {
        let (name, does) = match self {
            Self::Supervised => ("supervised", "asks before writes and untrusted commands"),
            Self::Edits => ("auto-accept edits", "asks to go beyond the workspace"),
            Self::Auto => ("auto", "Codex reviews requests for more access"),
        };
        bc_proto::ModeChoice {
            id: self.id().into(),
            name: name.into(),
            does: does.into(),
        }
    }

    pub const ALL: [Self; 3] = [Self::Supervised, Self::Edits, Self::Auto];

    fn settings(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Supervised => ("read-only", "readOnly", "untrusted", "user"),
            Self::Edits => ("workspace-write", "workspaceWrite", "on-request", "user"),
            Self::Auto => (
                "workspace-write",
                "workspaceWrite",
                "on-request",
                "auto_review",
            ),
        }
    }
}

/// What the conversation is opened with.
#[derive(Serialize, Deserialize)]
pub(crate) struct Start {
    pub resume: Option<String>,
    /// Of the conversation, when it is not in the home that Codex runs with.
    pub path: Option<String>,
    /// It is somebody else's, and this goes on in a copy.
    #[serde(default)]
    pub copy: bool,
    pub model: Option<String>,
    /// Of the account.
    pub provider: String,
    /// The account sets one effort for all models.
    #[serde(default)]
    pub sets_effort: bool,
    /// One-shot helper session: do not save to disk and keep read-only.
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(default)]
    pub teleport: bool,
    #[serde(default)]
    pub access: Option<Access>,
    pub config: Value,
}

pub(crate) fn shown<'a>(
    id: &Value,
    name: &Value,
    efforts: impl Iterator<Item = &'a Value>,
    own: Option<&Value>,
) -> Option<Model> {
    let id = nonempty(id)?;
    Some(Model {
        id: id.into(),
        name: nonempty(name).unwrap_or(id).into(),
        efforts: efforts.filter_map(nonempty).map(str::to_owned).collect(),
        efforts_later: false,
        effort: own.and_then(nonempty).map(str::to_owned),
        ultracode: false,
    })
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Wire {
    cwd: String,
    start: Start,
    // Only between the local launcher's first line and the initialize response.
    #[serde(skip)]
    relay: Option<(u16, String)>,
    #[serde(default)]
    restricted: bool,
    login: String,
    rpc: Rpc,
    /// Whether the conversation belongs to this account by now.
    ours: bool,
    models: Vec<Model>,
    items: Items,
    asks: Asks,
    messages: Messages,
    /// Written before there was a conversation to put them in, or before Codex said where their skills are.
    waiting: Vec<(RequestId, Value)>,
    #[serde(default)]
    looking: bool,
    /// Why there will be none.
    unopened: Option<Failure>,
    turn: Option<String>,
    stopping: bool,
    paused: bool,
    said: HashSet<String>,
    limits: Limits,
    /// In the conversation, as last counted.
    tokens: Option<u64>,
    before: Option<u64>,
}

impl Wire {
    pub fn new(paths: Paths, login: String, start: Start) -> Self {
        Self {
            cwd: paths.cwd.to_string_lossy().into_owned(),
            restricted: start.access.is_some() || start.ephemeral,
            start,
            login,
            relay: None,
            rpc: Rpc::default(),
            ours: false,
            models: vec![],
            items: Items::new(paths),
            asks: Asks::default(),
            messages: Messages::default(),
            waiting: vec![],
            looking: false,
            unopened: None,
            turn: None,
            stopping: false,
            paused: false,
            said: HashSet::new(),
            limits: Limits::default(),
            tokens: None,
            before: None,
        }
    }

    fn environments() -> Value {
        json!([{"environmentId":"teleport","cwd":"/work"}])
    }

    fn unavailable(&mut self, cx: &mut Cx) {
        // A failed registration may quote its bearer token.
        self.not_opened(&json!({"message":"Teleport could not connect. Check SSH, the mapped repository, Bubblewrap and Codex on the destination."}), cx);
    }

    fn open_thread(&mut self, cx: &mut Cx) {
        let mut params = if self.start.ephemeral {
            json!({
                "cwd":self.cwd,
                "approvalPolicy":"never",
                "sandbox":"read-only",
                "ephemeral":true,
                "config":self.start.config
            })
        } else if let Some(access) = self.start.access {
            let (sandbox, _, policy, reviewer) = access.settings();
            json!({"cwd":self.cwd,"approvalPolicy":policy,"approvalsReviewer":reviewer,"sandbox":sandbox,"config":self.start.config})
        } else {
            // Codex runs everything without asking, except what it takes for dangerous: that it would refuse under "never",
            // and with it every question from an MCP server.
            let approvals = json!({"granular":{
                "sandbox_approval":false,"rules":false,"skill_approval":false,"request_permissions":false,
                "mcp_elicitations":true
            }});
            json!({
                "cwd":self.cwd,"approvalPolicy":approvals,"sandbox":"danger-full-access","config":self.start.config
            })
        };
        if let Some(model) = &self.start.model {
            params["model"] = model.as_str().into();
        }
        let method = if let Some(id) = &self.start.resume {
            params["threadId"] = id.as_str().into();
            params["excludeTurns"] = true.into();
            // Told nothing about the model, Codex takes the one that the conversation had and not the account's.
            params["modelProvider"] = self.start.provider.as_str().into();
            if let Some(path) = &self.start.path {
                params["path"] = path.as_str().into();
            }
            if self.start.copy {
                "thread/fork"
            } else {
                "thread/resume"
            }
        } else {
            if self.start.teleport {
                params["environments"] = Self::environments();
            }
            if !self.start.ephemeral {
                // Another account can only go on with a conversation that is kept this way.
                params["historyMode"] = "legacy".into();
            }
            "thread/start"
        };
        self.rpc.ask(Sent::Thread, method, params, cx);
    }

    fn message(&mut self, thread: &str, request: Option<RequestId>, input: Value, cx: &mut Cx) {
        let mut params = json!({"threadId":thread});
        params["input"] = input;
        // Resume and fork only accept an environment on the turn.
        if self.start.teleport {
            params["environments"] = Self::environments();
        }
        if let Some(id) = request {
            params["clientUserMessageId"] = id.to_string().into();
        }
        // This joins a running turn as well. "turn/steer" would fail when the turn ends at the same moment.
        let call = self.rpc.ask(Sent::Message, "turn/start", params, cx);
        if thread == self.items.main {
            self.messages.sent(call, request);
        }
        // Before its first message, a new one is in no file and could not be opened again. Nobody needs a copy without one.
        if self.start.resume.is_none() || self.start.copy {
            self.keep(cx);
        }
    }

    fn deliver(&mut self, cx: &mut Cx) {
        if self.looking || self.items.main.is_empty() {
            return;
        }
        if self.waiting.iter().any(|(_, i)| commands::mentions(i)) {
            self.looking = true;
            let params = commands::of(&self.cwd);
            self.rpc.ask(Sent::Skills, "skills/list", params, cx);
        } else {
            self.hand_over(&Value::Null, cx);
        }
    }

    fn hand_over(&mut self, skills: &Value, cx: &mut Cx) {
        let main = self.items.main.clone();
        for (request, mut input) in std::mem::take(&mut self.waiting) {
            commands::attach(&mut input, skills);
            self.message(&main, Some(request), input, cx);
        }
    }

    fn keep(&mut self, cx: &mut Cx) {
        if !std::mem::replace(&mut self.ours, true) {
            cx.events.push(Event::Session(self.items.main.clone()));
        }
    }

    fn response(&mut self, id: u64, frame: &Value, cx: &mut Cx) {
        let Some(sent) = self.rpc.answered(id) else {
            return;
        };
        let (result, error) = (&frame["result"], &frame["error"]);
        match sent {
            Sent::Initialize if error.is_object() => self.not_opened(error, cx),
            Sent::Initialize => {
                cx.lines.push(json!({"method":"initialized"}).to_string());
                self.rpc.ask(Sent::Models, "model/list", json!({}), cx);
                if !self.start.teleport {
                    self.open_thread(cx);
                } else if let Some((port, token)) = self.relay.take() {
                    self.rpc.ask(Sent::AddEnvironment, "environment/add", json!({
                        "environmentId":"teleport", "execServerUrl":format!("ws://127.0.0.1:{port}"),
                        "authBearerToken":token, "connectTimeoutMs":15000
                    }), cx);
                } else {
                    self.unavailable(cx);
                }
            }
            Sent::AddEnvironment if result.is_object() && error.is_null() => {
                self.rpc.ask(
                    Sent::EnvironmentInfo,
                    "environment/info",
                    json!({"environmentId":"teleport"}),
                    cx,
                );
            }
            Sent::EnvironmentInfo if error.is_null() && result["cwd"] == "file:///work" => {
                self.open_thread(cx)
            }
            Sent::AddEnvironment | Sent::EnvironmentInfo => self.unavailable(cx),
            Sent::Models => self.list_models(result, cx),
            Sent::Thread => {
                let Some(id) = nonempty(&result["thread"]["id"]) else {
                    self.not_opened(error, cx);
                    return;
                };
                let mode = nonempty(&result["sandbox"]["type"]);
                if let Some(access) = self.start.access {
                    let (_, expected, policy, reviewer) = access.settings();
                    if mode != Some(expected)
                        || result["approvalPolicy"] != policy
                        || result["approvalsReviewer"] != reviewer
                    {
                        let name = access.choice().name;
                        let failure = Failure::Agent {
                            message: format!(
                                "Codex did not confirm {name}. The message was not sent."
                            ),
                        };
                        self.unopened = Some(failure.clone());
                        return self.give_up(failure, cx);
                    }
                } else if let Some(mode) = mode {
                    self.restricted |= mode != FULL;
                    cx.events.push(Event::Mode(mode_in_words(mode, FULL)));
                }
                self.items.main = id.into();
                self.deliver(cx);
            }
            Sent::Skills => {
                self.looking = false;
                self.hand_over(result, cx);
            }
            Sent::Message => {
                let turn = nonempty(&result["turn"]["id"]);
                // Before the message goes back, or nothing would say why.
                if turn.is_none() && self.turn.is_none() && self.messages.only(id) {
                    self.give_up(failure::not_opened(error), cx);
                }
                self.messages.accepted(id, turn, cx);
            }
            Sent::Commands(thread) => self.items.commands(&thread, result, &mut self.rpc, cx),
        }
    }

    fn not_opened(&mut self, error: &Value, cx: &mut Cx) {
        let failure = failure::not_opened(error);
        self.unopened = Some(failure.clone());
        self.give_up(failure, cx);
    }

    fn give_up(&mut self, failure: Failure, cx: &mut Cx) {
        cx.events.push(Event::TurnEnded(Outcome::Failed(failure)));
        self.give_back(cx);
    }

    fn give_back(&mut self, cx: &mut Cx) {
        let waiting = self.waiting.drain(..);
        cx.events.extend(waiting.map(|(id, _)| Event::Unread(id)));
    }

    fn list_models(&mut self, result: &Value, cx: &mut Cx) {
        let new = list(&result["data"]);
        for model in new.iter().filter(|m| m["hidden"] != true) {
            let efforts = list(&model["supportedReasoningEfforts"]).iter();
            let efforts = efforts.map(|e| &e["reasoningEffort"]);
            let own = (!self.start.sets_effort).then_some(&model["defaultReasoningEffort"]);
            let Some(shown) = shown(&model["model"], &model["displayName"], efforts, own) else {
                continue;
            };
            let at = if model["isDefault"] == true {
                0
            } else {
                self.models.len()
            };
            self.models.insert(at, shown);
        }
        if let Some(cursor) = nonempty(&result["nextCursor"]).filter(|_| !new.is_empty()) {
            let params = json!({"cursor":cursor});
            self.rpc.ask(Sent::Models, "model/list", params, cx);
        } else if !self.models.is_empty() {
            let models = std::mem::take(&mut self.models);
            cx.events.push(Event::Models(models));
        }
    }

    fn notification(&mut self, method: &str, params: &Value, cx: &mut Cx) {
        let thread = string(params, "threadId");
        let main = !thread.is_empty() && thread == self.items.main;
        match method {
            "turn/started" if main => {
                let Some(id) = nonempty(&params["turn"]["id"]) else {
                    return;
                };
                if self.turn.is_none() {
                    let by_agent = !self.messages.any();
                    cx.events.push(Event::TurnStarted { by_agent });
                    self.items.turn = self.items.turn.saturating_add(1);
                }
                self.turn = Some(id.into());
                self.items.open = true;
            }
            "turn/started" if nonempty(&params["turn"]["id"]).is_some() => {
                self.items.agent_turn(thread, cx);
            }
            "turn/completed" => {
                let turn = &params["turn"];
                if nonempty(&turn["id"]).is_none() || nonempty(&turn["status"]).is_none() {
                    return;
                }
                if main {
                    self.turn_ended(turn, cx);
                } else {
                    self.items.agent_ended(thread, turn, &mut self.rpc, cx);
                }
            }
            "item/started" | "item/completed" => {
                self.item(thread, &params["item"], method == "item/completed", cx);
            }
            "item/agentMessage/delta" | "item/reasoning/summaryTextDelta" => {
                let section = params["summaryIndex"].as_u64().unwrap_or_default();
                let (id, delta) = (string(params, "itemId"), string(params, "delta"));
                self.items.delta(thread, id, section, delta, cx);
            }
            "turn/plan/updated" => self.items.plan(thread, params, cx),
            "error" if params["willRetry"] == true => {
                self.items.forget_texts(thread, cx);
                if main {
                    self.paused = true;
                    cx.events.push(failure::retry(&params["error"]));
                }
            }
            "thread/status/changed" if params["status"]["type"] == "notLoaded" => {
                self.items.closed(thread, cx);
            }
            "serverRequest/resolved" => self.asks.resolved(&params["requestId"], cx),
            "account/rateLimits/updated" if params["rateLimits"].is_object() => {
                if let Some(quota) = self.limits.update(&params["rateLimits"]) {
                    cx.events.push(Event::Quota(quota));
                }
            }
            "thread/tokenUsage/updated" if main => {
                let count = params["tokenUsage"]["last"]["totalTokens"].as_u64();
                self.tokens = count.or(self.tokens);
            }
            "warning" => self.say(string(params, "message"), "", cx),
            "configWarning" | "deprecationNotice" => {
                // What is wrong inside a file is told with what stands there, and that can be a token.
                let start = &params["range"]["start"];
                let details = match (start["line"].as_u64(), nonempty(&params["path"])) {
                    (Some(line), Some(path)) => format!("{path}, line {line}"),
                    _ => string(params, "details").into(),
                };
                self.say(string(params, "summary"), &details, cx);
            }
            "model/rerouted" => {
                let (from, to) = (string(params, "fromModel"), string(params, "toModel"));
                if !from.is_empty() && !to.is_empty() {
                    self.say(&format!("{to} answers instead of {from}."), "", cx);
                }
            }
            _ => {}
        }
    }

    fn say(&mut self, text: &str, details: &str, cx: &mut Cx) {
        // What comes before the conversation is about the settings, and comes again with every process.
        let old = self.start.resume.is_some() && self.items.main.is_empty();
        let mut text = text.trim().to_owned();
        if !details.trim().is_empty() {
            text.push('\n');
            text.push_str(details.trim());
        }
        if !text.is_empty() && self.said.insert(text.clone()) && !old {
            let warning = true;
            self.items.notice(Notice::Said { warning, text }, cx);
        }
    }

    fn item(&mut self, thread: &str, item: &Value, done: bool, cx: &mut Cx) {
        let main = !thread.is_empty() && thread == self.items.main;
        let known = nonempty(&item["id"]).is_some();
        if !known {
            return;
        }
        match string(item, "type") {
            "contextCompaction" if main && !done => {
                self.paused = true;
                self.before = self.tokens.take();
                cx.events.push(Event::Compacting);
            }
            "contextCompaction" if main => {
                // Only this account can read the summary.
                self.keep(cx);
                cx.working(&mut self.paused);
                let (before, after) = (self.before.take(), self.tokens);
                let notice = Notice::Compacted { before, after };
                self.items.notice(notice, cx);
            }
            "agentMessage" if item["delivery"] == "async" => {
                if done && !list(&item["questions"]).is_empty() {
                    self.asks.later(thread, item, &mut self.items, cx);
                } else if done {
                    self.items.item(thread, item, done, cx);
                }
            }
            kind => {
                self.items.item(thread, item, done, cx);
                if !main || done {
                    return;
                }
                match kind {
                    "userMessage" => self.messages.read(&item["clientId"], cx),
                    "" | "hookPrompt" => {}
                    // Another account may have the conversation in its files and still be refused by the service.
                    // It belongs to the account that had it before until the service answers this one.
                    _ => self.keep(cx),
                }
                if !kind.is_empty() {
                    cx.working(&mut self.paused);
                }
            }
        }
    }

    fn turn_ended(&mut self, turn: &Value, cx: &mut Cx) {
        cx.working(&mut self.paused);
        let stopped = turn["status"] == "interrupted";
        let kill = std::mem::take(&mut self.stopping) && stopped;
        let main = self.items.main.clone();
        self.items.open = false;
        self.asks.end(&main, cx);
        self.items.end(&main, stopped, kill, &mut self.rpc, cx);
        self.messages.ended(string(turn, "id"), cx);
        let outcome = match string(turn, "status") {
            "interrupted" => Outcome::Stopped,
            "failed" => Outcome::Failed(failure(&turn["error"], &self.limits, &self.login)),
            _ => Outcome::Completed,
        };
        if outcome == Outcome::Completed {
            self.keep(cx);
        }
        // One that was stopped before it began is none.
        if self.turn.take().is_some() || matches!(outcome, Outcome::Failed(_)) {
            cx.events.push(Event::TurnEnded(outcome));
        }
    }
}

impl Protocol for Wire {
    fn open(&mut self, cx: &mut Cx) {
        self.rpc.ask(Sent::Initialize, "initialize", hello(), cx);
    }

    fn command(&mut self, command: Command, cx: &mut Cx) {
        match command {
            Command::Message {
                request,
                history,
                text,
                pictures,
            } => {
                let input = input(history, text, pictures);
                self.waiting.push((request, input));
                if let Some(failure) = self.unopened.clone() {
                    self.give_up(failure, cx);
                } else {
                    self.deliver(cx);
                }
            }
            // Codex gives nothing back. It reads what it has at once, also in the middle of an answer.
            Command::TakeBack(id) => {
                for (id, _) in self.waiting.extract_if(.., |(waiting, _)| *waiting == id) {
                    cx.events.push(Event::Unread(id));
                }
            }
            Command::Interrupt => {
                self.give_back(cx);
                if self.turn.is_none() && !self.messages.any() {
                    return;
                }
                self.stopping = true;
                // Without a name it is for whatever runs by then.
                let turn = self.turn.as_deref().filter(|_| !self.messages.unplaced());
                let params = json!({"threadId":self.items.main,"turnId":turn.unwrap_or_default()});
                self.rpc.call("turn/interrupt", params, cx);
            }
            Command::Answer { ask, answer } => {
                if let Some((thread, text)) = self.asks.answer(&ask, answer, cx) {
                    self.message(&thread, None, input(None, text, vec![]), cx);
                }
            }
        }
    }

    fn save(&self) -> serde_json::Result<Value> {
        serde_json::to_value(self)
    }

    fn line(&mut self, line: &[u8], cx: &mut Cx) {
        let Ok(frame) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if self.start.teleport
            && let Some(relay) = frame.get("battlecruiserTeleport")
        {
            self.relay = serde_json::from_value(relay.clone()).ok();
            return;
        }
        let id = frame.get("id").filter(|id| !id.is_null());
        match (nonempty(&frame["method"]), id) {
            (Some(method), None) => self.notification(method, &frame["params"], cx),
            (Some(method), Some(id)) => {
                let params = &frame["params"];
                let full = !self.restricted;
                self.asks
                    .request(method, id, params, full, &mut self.items, cx);
            }
            (None, Some(id)) => {
                if let Some(id) = id.as_u64() {
                    self.response(id, &frame, cx);
                }
            }
            (None, None) => {}
        }
    }
}

fn input(history: Option<String>, text: String, pictures: Vec<Image>) -> Value {
    bc_engine::prompt_blocks(history, text, pictures, |p| {
        let url = format!("data:{};base64,{}", p.media_type, p.base64);
        let mut block = json!({"type":"image"});
        block["url"] = url.into();
        block
    })
}
