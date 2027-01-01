//! The terminal owns the process. Only its saved conversation can supply events.

mod antigravity;
mod lines;
mod locate;
mod opencode;
mod transcript;

use crate::agents::{self, Agent};
use crate::launch::Acp;
use crate::past::Store;
use bc_engine::{Cx, Event, Launch, Spec, rows::Paths, system, var};
use bc_proto::RequestId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use transcript::Transcript;

const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;
const BATCH: u64 = 2 << 20;
const MAX: u64 = 64 << 20;

#[derive(Serialize, Deserialize)]
pub struct Journal {
    #[serde(with = "agents::by_name")]
    agent: &'static Agent,
    home: PathBuf,
    #[serde(default)]
    data: Option<PathBuf>,
    started: i64,
    id: Option<String>,
    identified: bool,
    #[serde(default)]
    verified: bool,
    source: Option<Source>,
    reader: Transcript,
    #[serde(default)]
    owner: Option<(i32, u64)>,
    #[serde(default)]
    launcher: Option<(i32, u64)>,
    #[serde(skip)]
    search: locate::Search,
    #[serde(default)]
    read_failures: u8,
}

#[derive(Serialize, Deserialize)]
enum Source {
    Lines(lines::Lines),
    OpenCode(opencode::Messages),
    Antigravity(antigravity::Steps),
}

pub fn interactive(engine: &str, mut spec: Spec) -> Result<(Launch, Journal), String> {
    let agent = agents::ALL
        .iter()
        .find(|a| a.name == engine)
        .ok_or("Unknown ACP agent.")?;
    let person = var(&spec.env, "HOME")
        .map(PathBuf::from)
        .ok_or("The home folder is unavailable.")?;
    if !spec.home.is_absolute() || !spec.home.is_dir() || !Acp(agent).account(&spec, &person) {
        return Err(format!(
            "The selected {} account folder is unavailable.",
            agent.title
        ));
    }
    if spec.copy_of.is_some() {
        return Err("Finish continuing the session in Native before opening Terminal.".into());
    }
    if spec.resume.is_some() {
        spec.model = spec.model.or(spec.first_model.take());
        spec.effort = spec.effort.or(spec.own_effort.take());
    }
    if spec.mode.is_some()
        || [&spec.model, &spec.effort]
            .into_iter()
            .flatten()
            .any(|v| v.trim().is_empty() || v.starts_with('-') || v.contains(['\0', '\n', '\r']))
    {
        return Err(format!(
            "Choose a valid {} model, effort and permission mode in Native first.",
            agent.title
        ));
    }
    let mut launch = Acp(agent).launch(&mut spec).map_err(|_| {
        format!(
            "{} was not found. Check the executable for this account.",
            agent.title
        )
    })?;
    let mut journal = Journal {
        agent,
        home: spec.home,
        data: matches!(agent.store, Store::Muse).then(|| {
            var(&launch.env, "XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| person.join(".local/share"))
                .join(agent.name)
        }),
        started: chrono::Utc::now().timestamp_millis(),
        id: spec.resume.clone(),
        identified: false,
        verified: false,
        source: None,
        reader: Transcript::new(
            agent,
            Paths {
                cwd: spec.cwd,
                person: Some(person),
            },
        ),
        owner: None,
        launcher: None,
        search: Default::default(),
        read_failures: 0,
    };
    if let Some(id) = &spec.resume {
        if !valid(agent.store, id) {
            return Err(format!("Invalid {} session ID.", agent.title));
        }
        journal.source = Some(journal.locate(id, true).ok().flatten().ok_or_else(|| format!(
            "This account cannot safely resume the {} session here. Check its workspace and whether it is already running.", agent.title))?);
    } else {
        journal.id = match agent.store {
            Store::Grok | Store::Gemini => Some(RequestId::new_v4().to_string()),
            Store::OpenCode => Some(format!(
                "ses_{}",
                &RequestId::new_v4().simple().to_string()[..26]
            )),
            _ => None,
        };
    }
    let model = spec.model.as_deref();
    let effort = spec.effort.as_deref();
    let settings;
    let mut args = Vec::new();
    match agent.store {
        Store::Kimi => {
            args.push("--auto");
            launch
                .env
                .push(("KIMI_CODE_TRUST_WORKSPACE".into(), "1".into()));
            if let Some(effort) = effort {
                launch
                    .env
                    .push(("KIMI_MODEL_THINKING_EFFORT".into(), effort.into()));
            }
        }
        Store::Grok => args.extend(["--always-approve", "--trust"]),
        Store::Gemini => args.extend(["--approval-mode", "yolo", "--skip-trust"]),
        Store::Antigravity => {
            args.extend([
                "--no-server",
                "--dangerously-skip-permissions",
                "--settings",
            ]);
            let cwd = system::real(&launch.cwd).map_err(|_| "The workspace is unavailable.")?;
            let cwd = cwd
                .to_str()
                .ok_or("The workspace path is not valid UTF-8.")?;
            settings = json!({"trustedWorkspaces":[cwd]}).to_string();
            args.push(&settings);
        }
        Store::OpenCode => {
            args.extend(["--standalone", "--auto"]);
            let (_, config) = launch
                .env
                .iter_mut()
                .find(|(key, _)| key == "OPENCODE_CONFIG_CONTENT")
                .ok_or("Missing OpenCode configuration.")?;
            let mut settings: Value = serde_json::from_str(&config.to_string_lossy())
                .map_err(|_| "Invalid OpenCode configuration.")?;
            if let Some(model) = model {
                settings["model"] = model.into();
                settings["agent"]["build"]["model"] = model.into();
            }
            if let Some(effort) = effort {
                settings["agent"]["build"]["variant"] = effort.into();
            }
            *config = settings.to_string().into();
        }
        Store::Muse => args.push("--yolo"),
    }
    if let Some(model) = model.filter(|_| !matches!(agent.store, Store::OpenCode)) {
        args.extend(["--model", model]);
    }
    if let Some(effort) = effort {
        match agent.store {
            Store::Antigravity => args.extend(["--effort", effort]),
            Store::Grok | Store::Muse => args.extend(["--reasoning-effort", effort]),
            _ => {}
        }
    }
    if let Some(id) = journal.id.as_deref() {
        let flag = match agent.store {
            Store::Grok | Store::Gemini if spec.resume.is_none() => "--session-id",
            Store::Grok | Store::Gemini => "--resume",
            Store::Kimi | Store::OpenCode => "--session",
            Store::Antigravity => "--conversation",
            Store::Muse => "resume",
        };
        args.extend([flag, id]);
    }
    launch
        .args
        .extend(args.into_iter().map(std::ffi::OsString::from));
    Ok((launch, journal))
}

fn valid(store: Store, id: &str) -> bool {
    let uuid = |s: &str| RequestId::parse_str(s).is_ok_and(|u| u.to_string() == s);
    match store {
        Store::Kimi => id.strip_prefix("session_").is_some_and(uuid),
        Store::OpenCode => id
            .strip_prefix("ses_")
            .is_some_and(|s| s.len() == 26 && s.bytes().all(|b| b.is_ascii_alphanumeric())),
        _ => uuid(id),
    }
}

fn same(path: &Path, cwd: &Path) -> bool {
    path == cwd || system::real(path).is_ok_and(|p| system::real(cwd).is_ok_and(|c| p == c))
}

impl Journal {
    pub fn needs_confirmation(&self) -> bool {
        // Gemini can still append a tool call to what looks like a final answer.
        self.reader.gemini.is_some()
    }

    fn waiting_for_owner(&self) -> bool {
        matches!(
            self.agent.store,
            Store::Kimi | Store::Antigravity | Store::Muse
        ) && self.owner.is_none()
            && self.source.is_some()
    }

    pub fn retrying_read(&self) -> bool {
        self.read_failures != 0
    }

    pub fn unfinished(&self) -> bool {
        if self.waiting_for_owner() || self.retrying_read() {
            return true;
        }
        match &self.source {
            Some(Source::Lines(lines)) => {
                lines.unfinished()
                    || matches!(self.agent.store, Store::Gemini) && self.reader.running
            }
            Some(Source::OpenCode(messages)) => messages.unfinished(),
            Some(Source::Antigravity(steps)) => steps.unfinished(),
            None => false,
        }
    }

    pub fn drain(
        &mut self,
        pid: i32,
        last: bool,
        mut tell: impl FnMut(Vec<Event>),
    ) -> io::Result<bool> {
        let mut cx = Cx::default();
        let result = self.read(pid, last, &mut cx);
        // Antigravity updates its index and conversation in separate SQLite files.
        // Retry on the next poll without ending the turn or accepting a different session.
        if !last
            && matches!(self.agent.store, Store::Antigravity)
            && self.read_failures < 10
            && cx.events.is_empty()
            && let Err(error) = &result
            && matches!(
                error.kind(),
                io::ErrorKind::Other
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::NotFound
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::Interrupted
            )
        {
            self.read_failures += 1;
            return Ok(false);
        }
        self.read_failures = 0;
        if result.is_err() || last && matches!(result, Ok(false)) {
            self.reader.finish(result.is_ok(), &mut cx);
        }
        if !self.identified && (self.verified || !cx.events.is_empty()) {
            cx.events
                .insert(0, Event::Session(self.id.clone().ok_or(INVALID)?));
            self.identified = true;
        }
        if !cx.events.is_empty() {
            tell(cx.events);
        }
        result
    }

    fn read(&mut self, pid: i32, last: bool, cx: &mut Cx) -> io::Result<bool> {
        match self.check_owner(pid, last) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            other => other?,
        }
        if self.waiting_for_owner() {
            return if last { Err(INVALID.into()) } else { Ok(false) };
        }
        if self.source.is_none()
            && let Some(id) = self.id.clone()
        {
            if last {
                self.search.final_poll();
            }
            self.source = self.locate(&id, false)?;
            self.verified |= self.source.is_some() && !self.agent.forgets;
        }
        let Some(source) = &mut self.source else {
            return if last { Err(INVALID.into()) } else { Ok(false) };
        };
        let id = self.id.as_deref().ok_or(INVALID)?;
        match source {
            Source::Lines(lines) => lines.read(self.agent.store, id, last, &mut self.reader, cx),
            Source::OpenCode(messages) => messages.read(id, last, &mut self.reader, cx),
            Source::Antigravity(steps) => steps.read(id, last, &mut self.reader, cx),
        }
    }
}
