use crate::{list, nonempty, result, string, tasks::Tasks, tools, workflow::Workflow};
use bc_engine::{
    Cx, Event, Key, NewPart,
    rows::{self, Paths},
};
use bc_proto::{Content, Format, Sort, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Calls {
    // A child can arrive long after its parent's result.
    ids: HashMap<String, Key>,
    calls: BTreeMap<Key, Call>,
    /// Subagents that came back, by task: a message can wake them.
    resting: HashMap<String, (Key, Call)>,
    pub tasks: HashSet<String>,
    /// What Claude said when a task began that no call started and that it does not list yet.
    #[serde(default)]
    begun: Vec<Value>,
    descriptions: Vec<String>,
    #[serde(default)]
    pub files: Tasks,
}

#[derive(Serialize, Deserialize)]
struct Call {
    parent: Option<Key>,
    tool: Tool,
    parts: Vec<NewPart>,
    /// Where it writes while it runs.
    #[serde(default)]
    file: Option<String>,
    task: Option<String>,
    /// Claude's word for what the task is.
    #[serde(default)]
    kind: String,
    /// Claude has sent only that it started. The call comes later, or never.
    announced: bool,
    /// Which one a subagent runs on.
    #[serde(default)]
    model: String,
    /// `Event::LeftRunning` has been sent.
    #[serde(default)]
    left: bool,
    phase: Phase,
    /// What it says to a subagent.
    message: String,
    /// What it reads.
    #[serde(default)]
    reads: String,
    workflow: Workflow,
}

#[derive(PartialEq, Serialize, Deserialize)]
enum Phase {
    Foreground,
    Background,
    // Disappearance stops the row, but a later notification can still correct it.
    Missing,
}

impl Calls {
    pub fn new(files: Tasks) -> Self {
        Self {
            files,
            ..Self::default()
        }
    }

    pub fn key(&self, id: &Value) -> Option<Key> {
        self.ids.get(id.as_str()?).copied()
    }

    pub fn question(&self) -> Option<Key> {
        self.calls.iter().find_map(|(&key, call)| {
            (call.parent.is_none()
                && call.phase == Phase::Foreground
                && call.tool.kind == ToolKind::Question)
                .then_some(key)
        })
    }

    pub fn start(
        &mut self,
        id: String,
        key: Key,
        parent: Option<Key>,
        block: &Value,
        paths: &Paths,
        cx: &mut Cx,
    ) {
        let input = &block["input"];
        let mut call = Call::new(parent, tools::row(string(block, "name"), input, paths));
        call.parts = tools::input_parts(&call.tool, input);
        if call.tool.name == "SendMessage" {
            call.message = string(input, "message").into();
        } else if call.tool.kind == ToolKind::Read {
            call.reads = tools::file_path(input).into();
        }
        call.show(key, Status::Running, Some(call.parts.clone()), cx);
        self.files.used |= matches!(&*call.tool.name, "Bash" | "Read" | "Edit");
        self.ids.insert(id, key);
        self.calls.insert(key, call);
    }

    /// Claude says it with what the subagent says, and with the result of the call.
    pub fn runs_on(&mut self, key: Key, model: &str, cx: &mut Cx) {
        let Some(call) = self.calls.get_mut(&key) else {
            return;
        };
        if model.is_empty() || call.model == model {
            return;
        }
        call.model = model.into();
        if call.tool.kind == ToolKind::Agent && call.phase != Phase::Missing {
            call.show(key, Status::Running, None, cx);
        }
    }

    pub fn results(&mut self, frame: &Value, content: &[Value], next: &mut u64, cx: &mut Cx) {
        let results = content
            .iter()
            .filter(|block| block["type"] == "tool_result");
        let data = if results.clone().count() == 1 {
            &frame["tool_use_result"]
        } else {
            &Value::Null
        };
        for block in results {
            let id = &block["tool_use_id"];
            let Some(key) = self.key(id) else { continue };
            let Some(call) = self.calls.get_mut(&key) else {
                continue;
            };
            if call.phase != Phase::Foreground {
                let file = nonempty(&data["backgroundOutputPath"]);
                if call.phase == Phase::Background && call.writes(file) {
                    call.show(key, Status::Running, Some(call.running()), cx);
                }
                continue;
            }
            let meta = list(&frame["tool_result_meta"])
                .iter()
                .find(|m| m["id"] == *id)
                .unwrap_or(&Value::Null);
            if call.tool.name == "EnterWorktree"
                && let Some(folder) = nonempty(&data["worktreePath"])
            {
                self.files.works_in(folder, None);
            }
            if let Some(model) = nonempty(&data["resolvedModel"]) {
                call.model = model.into();
            }
            let input = call.parts.len();
            let (tool, parts, file) = (&mut call.tool, &mut call.parts, &call.reads);
            let status = result::finish(tool, parts, block, data, meta, file);
            let message = std::mem::take(&mut call.message);
            if status == Status::Done
                && call.task.as_ref().is_some_and(|id| self.tasks.contains(id))
            {
                call.phase = Phase::Background;
                let parts = if call.tool.kind == ToolKind::Agent {
                    // Claude is told how to wait for it. The report comes with the notification.
                    call.parts.truncate(input);
                    None
                } else {
                    call.tool.note = "background".into();
                    Some(call.parts.clone())
                };
                call.show(key, Status::Running, parts, cx);
            } else {
                call.workflow.end(key, cx);
                let failed = status == Status::Failed;
                let kept = if failed { input } else { call.parts.len() };
                let unsaid = (status == Status::Stopped).then(|| call.unsaid()).flatten();
                let parts = unsaid.unwrap_or_else(|| call.take_parts(kept));
                call.show(key, status, Some(parts), cx);
                self.rest(key);
                self.stop_children(HashSet::from([key]), cx);
            }
            if data["success"] == true
                && !message.trim().is_empty()
                && let Some(agent) = nonempty(&data["pin"]["id"]).and_then(|id| self.agent(id))
            {
                cx.events.push(Event::Item {
                    key: Key::after(next),
                    parent: Some(agent),
                    status: Status::Done,
                    content: Content::User(message.into()),
                    parts: None,
                });
            }
        }
    }

    /// The call that stands for the subagent with this task.
    pub fn agent(&self, task: &str) -> Option<Key> {
        let working = self.calls.iter().find(|(_, call)| call.is_agent(task));
        working
            .map(|(key, _)| *key)
            .or_else(|| self.resting.get(task).map(|(key, _)| *key))
    }

    fn wake(&mut self, task: &str, cx: &mut Cx) {
        if let Some((key, call)) = self.resting.remove(task) {
            self.calls.insert(key, call);
        }
        for (&key, call) in &mut self.calls {
            if call.is_agent(task) && call.phase != Phase::Background {
                call.phase = Phase::Background;
                call.tool.note.clear();
                call.show(key, Status::Running, None, cx);
            }
        }
    }

    /// It is over.
    fn rest(&mut self, key: Key) {
        if let Some(mut call) = self.calls.remove(&key)
            && call.tool.kind == ToolKind::Agent
            && let Some(task) = call.task.clone()
        {
            call.phase = Phase::Foreground;
            call.workflow = Workflow::default();
            self.resting.insert(task, (key, call));
        }
    }

    fn stop(&mut self, keys: Vec<Key>, cx: &mut Cx) {
        for key in keys {
            if let Some(call) = self.calls.get_mut(&key) {
                call.stop(key, cx);
            }
            self.rest(key);
        }
    }

    pub fn background(&mut self, tasks: &Value, next: &mut u64, cx: &mut Cx) {
        let Some(tasks) = tasks.as_array() else {
            return;
        };
        let mut ids = HashSet::new();
        let mut descriptions = Vec::new();
        for task in tasks {
            let Some(id) = nonempty(&task["task_id"]) else {
                return;
            };
            ids.insert(id.to_owned());
            if task["ambient"] != true {
                let Some(description) = task["description"].as_str() else {
                    return;
                };
                descriptions.push(description.into());
            }
        }
        self.tasks = ids;
        let mut missing = HashSet::new();
        for (&key, call) in &mut self.calls {
            if call.phase == Phase::Background
                && call
                    .task
                    .as_ref()
                    .is_some_and(|id| !self.tasks.contains(id))
            {
                call.phase = Phase::Missing;
                call.stop(key, cx);
                missing.insert(key);
            }
        }
        if !missing.is_empty() {
            self.stop_children(missing, cx);
        }
        if descriptions != self.descriptions {
            self.descriptions.clone_from(&descriptions);
            cx.events.push(Event::Background(descriptions));
        }
        let is_listed = |frame: &mut Value| self.tasks.contains(string(frame, "task_id"));
        let listed: Vec<_> = self.begun.extract_if(.., is_listed).collect();
        for frame in listed {
            self.started(string(&frame, "task_id"), &frame, next, cx);
        }
        self.leave(cx);
    }

    /// Shows which calls the agent does not wait for any more.
    fn leave(&mut self, cx: &mut Cx) {
        let agents: HashSet<_> = (self
            .calls
            .values()
            .chain(self.resting.values().map(|r| &r.1)))
        .filter(|call| call.tool.kind == ToolKind::Agent)
        .filter_map(|call| call.task.clone())
        .collect();
        for (&key, call) in &mut self.calls {
            // A message to a subagent has the same task.
            if !call.left
                && call.phase != Phase::Missing
                && let Some(task) = call.task.as_ref().filter(|task| !agents.contains(*task))
                && self.tasks.contains(task)
            {
                let sort = call.sort();
                call.phase = Phase::Background;
                call.left = true;
                call.tool.note = "background".into();
                call.show(key, Status::Running, Some(call.running()), cx);
                cx.events.push(Event::LeftRunning { key, sort });
            }
        }
    }

    pub fn task(&mut self, frame: &Value, next: &mut u64, cx: &mut Cx) {
        let Some(task) = nonempty(&frame["task_id"]) else {
            return;
        };
        match string(frame, "subtype") {
            "task_started" => {
                self.files.used = true;
                self.started(task, frame, next, cx);
            }
            "task_progress" => {
                if let Some((key, call)) = self.of_task(task, frame)
                    && call.phase != Phase::Missing
                {
                    call.workflow.progress(key, frame, || Key::after(next), cx);
                }
            }
            "task_notification" => {
                self.begun.retain(|frame| frame["task_id"] != task);
                let status = match nonempty(&frame["status"]) {
                    None => return,
                    Some("completed") => Status::Done,
                    Some("failed") => Status::Failed,
                    Some(_) => Status::Stopped,
                };
                // The subagent, and the message that woke it.
                let mut ended = HashSet::new();
                for (&key, call) in &mut self.calls {
                    // The end of a call in the foreground comes with its result.
                    if call.task.as_deref() == Some(task)
                        && (call.announced || call.phase != Phase::Foreground)
                    {
                        call.notify(key, status, frame, cx);
                        ended.insert(key);
                    }
                }
                for key in &ended {
                    self.rest(*key);
                }
                self.stop_children(ended, cx);
            }
            _ => {}
        }
    }

    fn started(&mut self, task: &str, frame: &Value, next: &mut u64, cx: &mut Cx) {
        let new = frame["task_type"] == "local_agent" && self.agent(task).is_none();
        if new && self.key(&frame["tool_use_id"]).is_none() {
            // A skill that the person typed has no call, and what it calls comes only after its end.
            let id = nonempty(&frame["tool_use_id"]);
            let tool = Tool {
                name: if id.is_some() { "Agent" } else { "Skill" }.into(),
                kind: ToolKind::Agent,
                label: String::new(),
                detail: String::new(),
                note: String::new(),
                changed: None,
                outside: None,
            };
            let parent = self.agent(string(frame, "parent_task_id"));
            let (key, mut call) = (Key::after(next), Call::new(parent, tool));
            call.announced = true;
            if frame["is_backgrounded"] == true {
                call.phase = Phase::Background;
            }
            call.become_agent(key, task, frame, cx);
            self.ids.extend(id.map(|id| (id.into(), key)));
            self.calls.insert(key, call);
            return;
        }
        let file = (frame["task_type"] == "local_bash").then(|| self.files.file(frame));
        let runs_on = self.tasks.contains(task);
        let is_housekeeping = frame["ambient"] == true || frame["skip_transcript"] == true;
        let Some((key, call)) = self.of_task(task, frame) else {
            if self.agent(task).is_some() {
                // It had come back, and goes on with a message that was waiting for it.
                self.wake(task, cx);
            } else if !is_housekeeping && runs_on {
                self.begun_without_call(task, file.flatten(), frame, next, cx);
            } else if !is_housekeeping {
                self.begun.push(frame.clone());
            }
            return;
        };
        if call.tool.kind != ToolKind::Agent {
            if new {
                // The call is a skill, or a message to a subagent that an earlier process started.
                call.become_agent(key, task, frame, cx);
            } else {
                call.task = Some(task.into());
                call.kind = string(frame, "task_type").into();
                if call.writes(file.flatten().as_deref()) && !runs_on {
                    call.show(key, Status::Running, Some(call.running()), cx);
                }
                self.wake(task, cx);
                self.leave(cx);
            }
            return;
        }
        call.task = Some(task.into());
        let old = call.tool.clone();
        if let Some(name) = nonempty(&frame["workflow_name"]) {
            call.tool.label = rows::agent_label(name);
        }
        if call.tool.detail.is_empty() {
            call.tool.detail = rows::line(string(frame, "subagent_type"));
        }
        if call.tool != old {
            call.show(key, Status::Running, None, cx);
        }
    }

    fn begun_without_call(
        &mut self,
        task: &str,
        file: Option<String>,
        frame: &Value,
        next: &mut u64,
        cx: &mut Cx,
    ) {
        let name = string(frame, "task_type");
        let words = nonempty(&frame["description"]).unwrap_or(name);
        let tool = Tool {
            name: name.into(),
            kind: match name {
                "local_bash" => ToolKind::Command,
                _ => ToolKind::Other,
            },
            label: rows::line(words),
            detail: String::new(),
            note: String::new(),
            changed: None,
            outside: None,
        };
        let parent = self.agent(string(frame, "parent_task_id"));
        let (key, mut call) = (Key::after(next), Call::new(parent, tool));
        call.task = Some(task.into());
        call.kind = name.into();
        call.file = file;
        let id = nonempty(&frame["tool_use_id"]);
        self.ids.extend(id.map(|id| (id.into(), key)));
        self.calls.insert(key, call);
        self.leave(cx);
    }

    /// The call that a frame about this task means.
    fn of_task(&mut self, task: &str, frame: &Value) -> Option<(Key, &mut Call)> {
        let key = self.key(&frame["tool_use_id"]).or_else(|| {
            let mut calls = self.calls.iter().rev();
            let found = calls.find(|(_, call)| call.task.as_deref() == Some(task));
            found.map(|(key, _)| *key)
        })?;
        Some((key, self.calls.get_mut(&key)?))
    }

    fn stop_children(&mut self, mut ended: HashSet<Key>, cx: &mut Cx) {
        let mut children = vec![];
        for (&key, call) in &self.calls {
            if call.phase == Phase::Foreground && call.parent.is_some_and(|p| ended.contains(&p)) {
                ended.insert(key);
                children.push(key);
            }
        }
        self.stop(children, cx);
    }

    pub fn end_turn(&mut self, cx: &mut Cx) {
        let mut background = HashSet::new();
        let mut over = vec![];
        for (&key, call) in &self.calls {
            if call.phase == Phase::Background
                || call.parent.is_some_and(|p| background.contains(&p))
            {
                background.insert(key);
            } else if call.phase != Phase::Missing {
                over.push(key);
            }
        }
        self.stop(over, cx);
    }
}

impl Call {
    fn new(parent: Option<Key>, tool: Tool) -> Self {
        Self {
            parent,
            tool,
            parts: vec![],
            file: None,
            task: None,
            kind: String::new(),
            announced: false,
            model: String::new(),
            left: false,
            phase: Phase::Foreground,
            message: String::new(),
            reads: String::new(),
            workflow: Workflow::default(),
        }
    }

    fn become_agent(&mut self, key: Key, task: &str, frame: &Value, cx: &mut Cx) {
        self.task = Some(task.into());
        self.tool.kind = ToolKind::Agent;
        self.tool.label = rows::agent_label(string(frame, "description"));
        self.tool.detail = rows::line(string(frame, "subagent_type"));
        self.message.clear();
        self.parts.clear();
        let prompt = string(frame, "prompt").into();
        rows::add(&mut self.parts, Format::Markdown, prompt);
        self.show(key, Status::Running, Some(self.parts.clone()), cx);
    }

    /// Whether that is news.
    fn writes(&mut self, file: Option<&str>) -> bool {
        let news = file.is_some() && self.file.as_deref() != file;
        if news {
            self.file = file.map(str::to_owned);
        }
        news
    }

    /// Its parts before its end.
    fn running(&self) -> Vec<NewPart> {
        let mut parts = self.parts.clone();
        parts.retain(|part| self.file.is_none() || part.format != Format::Output);
        parts.extend(self.file.clone().map(|file| NewPart {
            format: Format::Output,
            text: String::new(),
            total: None,
            file: Some(file),
            picture: None,
        }));
        parts
    }

    /// Its parts when it is stopped while the agent waits for it. Claude deletes the file and says nothing of it.
    fn unsaid(&self) -> Option<Vec<NewPart>> {
        let waits = self.phase == Phase::Foreground && self.file.is_some();
        waits.then(|| {
            let mut parts = self.running();
            parts.iter_mut().for_each(|part| part.file = None);
            parts
        })
    }

    fn sort(&self) -> Sort {
        match &*self.kind {
            _ if self.tool.name == "Monitor" => Sort::Monitor,
            "local_bash" => Sort::Command,
            "" => rows::sort(&self.tool),
            kind => Sort::Other(rows::line(kind)),
        }
    }

    fn is_agent(&self, task: &str) -> bool {
        self.tool.kind == ToolKind::Agent && self.task.as_deref() == Some(task)
    }

    fn show(&self, key: Key, status: Status, parts: Option<Vec<NewPart>>, cx: &mut Cx) {
        let mut tool = self.tool.clone();
        if tool.kind == ToolKind::Agent {
            tool.detail = tools::on_model(&tool.detail, &self.model);
        }
        cx.events.push(Event::Item {
            key,
            parent: self.parent,
            status,
            content: Content::Tool(tool),
            parts,
        });
    }

    /// All of them, for the daemon to keep. A message can wake a subagent, and then the first ones, what it was asked
    /// and its last report, go with what comes of that.
    fn take_parts(&mut self, kept: usize) -> Vec<NewPart> {
        let parts = std::mem::take(&mut self.parts);
        if self.tool.kind == ToolKind::Agent {
            self.parts = parts.iter().take(kept).cloned().collect();
        }
        parts
    }

    fn stop(&mut self, key: Key, cx: &mut Cx) {
        self.workflow.end(key, cx);
        self.tool.note.clear();
        self.show(key, Status::Stopped, self.unsaid(), cx);
    }

    fn notify(&mut self, key: Key, status: Status, frame: &Value, cx: &mut Cx) {
        self.workflow.end(key, cx);
        // Of a skill that the person typed it has only the name.
        let summary = match frame["ambient"] == true {
            true => "",
            false => string(frame, "summary"),
        };
        let exit = (status == Status::Failed)
            .then(|| result::exit_in(summary))
            .flatten();
        self.tool.note = if let Some(code) = exit.filter(|c| *c != 0) {
            format!("exit {code}")
        } else if status == Status::Failed {
            "failed".into()
        } else {
            String::new()
        };
        let agent = self.tool.kind == ToolKind::Agent;
        let to_agent = self.tool.name == "SendMessage";
        let report = frame["summary_is_report"] == true;
        let named = !agent && !to_agent && self.writes(nonempty(&frame["output_file"]));
        let mut parts = named.then(|| self.running());
        if agent && self.parts.is_empty() {
            // Nobody knows what it was asked, and the first part has to say that.
            if status == Status::Failed {
                self.tool.note = rows::line(summary);
            }
        } else if (agent || to_agent) && (report || status == Status::Failed) && !summary.is_empty()
        {
            let format = if report {
                Format::Markdown
            } else {
                Format::Plain
            };
            if agent && report {
                self.parts.truncate(1);
            }
            let kept = self.parts.len() + usize::from(report);
            rows::add(&mut self.parts, format, summary.into());
            parts = Some(self.take_parts(kept));
        }
        self.show(key, status, parts, cx);
    }
}
