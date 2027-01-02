//! Follow only the rollout this TUI has open for writing, including on resume.

use crate::{launch::conversation, outside::Rollout, past, string};
use bc_engine::{Cx, Event, Reader, Spec, database, frame, rows::Paths, system, var};
use bc_proto::{Millis, RequestId, terminal::PromptKind};
use rusqlite::OptionalExtension as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

type Files = HashMap<PathBuf, (u64, u64)>;

const BATCH: u64 = 2 * 1024 * 1024;
const MAX_LINE: u64 = 80 * 1024 * 1024;
const ANCHOR: usize = 256;
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

#[derive(Serialize, Deserialize)]
pub struct Journal {
    root: PathBuf,
    cwd: PathBuf,
    launched: Millis,
    session: Option<Session>,
    pending: Vec<Session>,
    process: Option<(i32, u64)>,
    #[serde(skip)]
    subagents: Files,
    #[serde(default)]
    owned: bool,
    sent: bool,
    reader: Rollout,
    #[serde(default)]
    dialogs: Dialogs,
}

// Codex reports the chat and its startup dialog independently over OSC 7501.
#[derive(Default, Serialize, Deserialize)]
struct Dialogs {
    chat: Option<PromptKind>,
    startup: Option<PromptKind>,
}

impl Dialogs {
    fn update(&mut self, status: &[u8]) {
        use PromptKind::*;
        match status {
            b"state=blocked:app=codex:kind=permission" => self.chat = Some(Permission),
            b"state=blocked:app=codex:kind=question" => self.chat = Some(Question),
            b"state=blocked:app=codex:kind=auth" => self.chat = Some(Auth),
            b"state=working:app=codex"
            | b"state=idle:app=codex"
            | b"state=done:app=codex"
            | b"state=error:app=codex"
            | b"state=clear" => self.chat = None,
            b"state=blocked:app=codex:kind=permission:id=startup/trust"
            | b"state=blocked:app=codex:kind=permission:id=startup/hooks" => {
                self.startup = Some(Permission)
            }
            b"state=blocked:app=codex:kind=question:id=startup/update" => {
                self.startup = Some(Question)
            }
            b"state=clear:id=startup/trust"
            | b"state=clear:id=startup/hooks"
            | b"state=clear:id=startup/update" => self.startup = None,
            _ => {}
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Session {
    path: PathBuf,
    file: (u64, u64),
    id: String,
    supported: bool,
    // Only complete records advance the saved offset.
    at: u64,
    #[serde(default)]
    anchor: Anchor,
    #[serde(skip)]
    partial: Vec<u8>,
}

// The anchor includes an unfinished line, even if a reload makes us read that line again.
#[derive(Default, Serialize, Deserialize)]
struct Anchor {
    end: u64,
    bytes: Vec<u8>,
}

impl Anchor {
    fn read(file: &mut File, end: u64) -> io::Result<Self> {
        let count = end.min(ANCHOR as u64) as usize;
        let mut bytes = vec![0; count];
        file.seek(SeekFrom::Start(end - count as u64))?;
        file.read_exact(&mut bytes)?;
        Ok(Self { end, bytes })
    }

    fn extend(&mut self, start: u64, bytes: &[u8]) {
        let end = start + bytes.len() as u64;
        if end <= self.end {
            return;
        }
        let count = (end - self.end).min(ANCHOR as u64) as usize;
        let count = count.min(bytes.len());
        self.bytes
            .drain(..self.bytes.len().saturating_sub(ANCHOR - count));
        self.bytes.extend_from_slice(&bytes[bytes.len() - count..]);
        self.end = end;
    }

    fn check(&self, file: &mut File) -> io::Result<()> {
        let mut buf = [0; ANCHOR];
        let saved = buf.get_mut(..self.bytes.len()).ok_or(INVALID)?;
        let start = self.end.checked_sub(saved.len() as u64).ok_or(INVALID)?;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(saved)?;
        if saved != self.bytes {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

impl Session {
    fn new(root: &Path, path: PathBuf, writer: Option<(u64, u64)>) -> io::Result<Self> {
        let relative = path.strip_prefix(root).map_err(|_| INVALID)?;
        let id = past::id(&path).ok_or(INVALID)?.to_owned();
        if relative.components().count() != 4 || system::real(&path)? != path {
            return Err(INVALID.into());
        }
        Ok(Self {
            file: match writer {
                Some(file) => file,
                None => system::identity(&path, &path.metadata()?).ok_or(INVALID)?,
            },
            path,
            id,
            supported: true,
            at: 0,
            anchor: Anchor::default(),
            partial: vec![],
        })
    }

    fn position(&self) -> u64 {
        self.at.saturating_add(self.partial.len() as u64)
    }

    fn checked(&self) -> io::Result<(File, u64)> {
        let mut file = system::regular(&self.path)?;
        let meta = file.metadata()?;
        if system::identity(&self.path, &meta) != Some(self.file) {
            return Err(INVALID.into());
        }
        self.anchor.check(&mut file)?;
        Ok((file, meta.len()))
    }

    fn skip_history(&mut self) -> io::Result<()> {
        let (mut file, len) = self.checked()?;
        self.anchor = Anchor::read(&mut file, len)?;
        if !self.anchor.bytes.ends_with(b"\n") {
            return Err(INVALID.into());
        }
        self.at = len;
        Ok(())
    }

    fn open(&mut self) -> io::Result<(impl BufRead + use<>, u64)> {
        let (mut file, len) = self.checked()?;
        // Older daemons handed over only the offset.
        if self.at > 0 && self.anchor.end == 0 {
            self.anchor = Anchor::read(&mut file, self.at)?;
        }
        let pos = self.position();
        let left = len.checked_sub(pos).ok_or(INVALID)?;
        file.seek(SeekFrom::Start(pos))?;
        Ok((BufReader::new(file.take(left.min(BATCH))), len))
    }

    fn next(
        &mut self,
        input: &mut impl BufRead,
        len: u64,
        last: bool,
    ) -> io::Result<Option<Value>> {
        let room = MAX_LINE.saturating_sub(self.partial.len() as u64);
        input.take(room).read_until(b'\n', &mut self.partial)?;
        self.anchor.extend(self.at, &self.partial);
        if !self.partial.ends_with(b"\n") {
            if self.partial.len() as u64 >= MAX_LINE {
                return Err(INVALID.into());
            }
            if self.partial.is_empty() || !last || self.position() < len {
                return Ok(None);
            }
        }
        let row = frame(&self.partial).ok_or(INVALID)?;
        self.at = self.position();
        self.partial.clear();
        self.partial.shrink_to(64 * 1024);
        Ok(Some(row))
    }

    fn header(&mut self, last: bool) -> io::Result<Option<Value>> {
        let (mut input, len) = self.open()?;
        let Some(row) = self.next(&mut input, len, last)? else {
            if last || self.position() >= BATCH {
                return Err(INVALID.into());
            }
            return Ok(None);
        };
        let meta = &row["payload"];
        if row["type"] != "session_meta" || meta["id"] != self.id {
            return Err(INVALID.into());
        }
        self.supported = meta["history_mode"].is_null()
            || matches!(string(meta, "history_mode"), "legacy" | "paginated");
        Ok(Some(row))
    }
}

fn main_session(meta: &Value) -> bool {
    (meta["session_id"].is_null() || meta["session_id"] == meta["id"])
        && (meta["thread_source"].is_null() || meta["thread_source"] == "user")
        && matches!(string(meta, "source"), "cli" | "vscode" | "exec")
}

fn subagent(meta: &Value) -> bool {
    meta["thread_source"] == "subagent" || !meta["source"]["subagent"].is_null()
}

// A Native handoff can leave a thread indexed here whose file is in a different profile.
fn indexed(home: &Path, id: &str) -> io::Result<Option<(PathBuf, bool)>> {
    if let Some(state) = past::state(home) {
        if !state.symlink_metadata()?.is_file() {
            return Err(INVALID.into());
        }
        let db = database::open(&state)?;
        let row = db
            .query_row(
                "SELECT rollout_path, archived FROM threads WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
            )
            .optional()
            .map_err(io::Error::other)?;
        return Ok(row.map(|(path, archived)| (PathBuf::from(path), archived)));
    }
    Ok(None)
}

fn resume_path(home: &Path, id: &str) -> io::Result<Option<PathBuf>> {
    match indexed(home, id)? {
        Some((path, archived)) => Ok((!archived).then_some(path)),
        None => Ok(conversation(home, id)),
    }
}

/// Codex rejects a fork if its index names a different home, even when the
/// selected account has a hard link to exactly the same rollout.
pub(super) fn linked_rollout(home: &Path, id: &str, local: &Path) -> io::Result<Option<PathBuf>> {
    let Some((indexed, false)) = indexed(home, id)? else {
        return Ok(None);
    };
    if indexed == local
        || local.extension().is_some_and(|ext| ext == "zst")
        || !indexed.try_exists()?
    {
        return Ok(None);
    }
    let home = system::real(home)?;
    let indexed = system::real(&indexed)?;
    if indexed.starts_with(&home) {
        return Ok(None);
    }
    let mut session = Session::new(&home.join("sessions"), system::real(local)?, None)?;
    let header = session.header(true)?.ok_or(INVALID)?;
    if header["payload"]["history_mode"] != "paginated" {
        return Ok(None);
    }
    if session.id != id || system::identity(&indexed, &indexed.metadata()?) != Some(session.file) {
        return Err(INVALID.into());
    }
    Ok(Some(session.path))
}

impl Journal {
    pub fn program_status(&mut self, status: &[u8]) {
        self.dialogs.update(status);
    }

    pub fn prompt(&self) -> Option<PromptKind> {
        self.dialogs.startup.or(self.dialogs.chat)
    }

    pub(crate) fn prepare(spec: &Spec, cwd: PathBuf) -> Result<Self, String> {
        let home = system::real(&spec.home).map_err(|_| "The Codex account is unavailable.")?;
        let mut journal = Self {
            root: home.join("sessions"),
            reader: Rollout::new(Paths {
                cwd: cwd.clone(),
                person: var(&spec.env, "HOME").map(PathBuf::from),
            }),
            cwd,
            launched: past::millis(SystemTime::now()),
            session: None,
            pending: vec![],
            process: None,
            subagents: Files::new(),
            owned: false,
            sent: false,
            dialogs: Dialogs::default(),
        };
        if let Some(id) = &spec.resume {
            if !id
                .parse::<RequestId>()
                .is_ok_and(|uuid| uuid.to_string() == *id)
            {
                return Err("Codex needs a saved session ID to resume.".into());
            }
            let path = resume_path(&home, id)
                .map_err(|_| "Cannot verify the Codex session index for this account.")?
                .ok_or("This Codex session is missing from the selected account.")?;
            if path.extension() == Some(OsStr::new("zst")) {
                return Err("Open this packed Codex session in Native first.".into());
            }
            let path = match path.strip_prefix(&spec.home) {
                Ok(relative) => home.join(relative),
                Err(_) => path,
            };
            let mut session = Session::new(&journal.root, path, None)
                .map_err(|_| "The saved Codex session is unavailable.")?;
            let row = session
                .header(true)
                .ok()
                .flatten()
                .ok_or("The Codex session has no readable metadata.")?;
            if session.id != *id || !main_session(&row["payload"]) {
                return Err(
                    "This file does not belong to the requested Codex conversation.".into(),
                );
            }
            journal.reader.history(&row["payload"]);
            session
                .skip_history()
                .map_err(|_| "The Codex session is unreadable.")?;
            journal.session = Some(session);
        }
        Ok(journal)
    }

    fn discover(&mut self, pid: i32, last: bool) -> io::Result<()> {
        let Some(start) = (pid > 0).then(|| system::started(pid)).flatten() else {
            // After exit there are no descriptors left to inspect.
            if (last || pid > 0)
                && self.owned
                && self.pending.is_empty()
                && self
                    .process
                    .is_some_and(|(known, _)| pid <= 0 || pid == known)
            {
                return Ok(());
            }
            return Err(INVALID.into());
        };
        if self.process.is_some_and(|known| known != (pid, start)) {
            return Err(INVALID.into());
        }
        self.process = Some((pid, start));
        let open = rollouts(pid, &self.root);
        if self
            .pending
            .iter()
            .any(|s| open.get(&s.path) != Some(&s.file))
        {
            return Err(INVALID.into());
        }
        if let Some(session) = &self.session {
            if open.get(&session.path) == Some(&session.file) {
                self.owned = true;
            } else if self.owned && self.pending.is_empty() && system::started(pid).is_none() {
                // The child exited between the process check and the descriptor scan.
                return Ok(());
            } else if self.owned || self.sent || last || session.checked()?.1 != session.at {
                return Err(INVALID.into());
            }
        }
        self.subagents
            .retain(|path, file| open.get(path) == Some(file));
        for (path, file) in open {
            if self.session.as_ref().is_some_and(|s| s.path == path)
                || self.subagents.contains_key(&path)
                || self.pending.iter().any(|s| s.path == path)
            {
                continue;
            }
            self.pending
                .push(Session::new(&self.root, path, Some(file))?);
        }
        // A Codex process can have its own subagents' rollouts open too.
        let mut found = None;
        for mut candidate in std::mem::take(&mut self.pending) {
            let Some(row) = candidate.header(last)? else {
                self.pending.push(candidate);
                continue;
            };
            let meta = &row["payload"];
            if subagent(meta) {
                self.subagents.insert(candidate.path, candidate.file);
                continue;
            }
            let cwd = Path::new(string(meta, "cwd"));
            // The person can use /resume before writing the first prompt.
            let began = bc_engine::millis(string(meta, "timestamp")).ok_or(INVALID)?;
            if self.session.is_some()
                || found.is_some()
                || !main_session(meta)
                || meta["source"] != "cli"
                || !meta["forked_from_id"].is_null()
                || !(self.launched..=past::millis(SystemTime::now())).contains(&began)
                || !cwd.is_absolute()
                || system::real(cwd)? != self.cwd
            {
                return Err(INVALID.into());
            }
            found = Some((candidate, row));
        }
        if let Some((candidate, row)) = found {
            self.reader.history(&row["payload"]);
            self.session = Some(candidate);
            self.owned = true;
        }
        Ok(())
    }

    /// A detached TUI can still hold another main conversation open for writing.
    pub fn switched(&self, pid: i32) -> Option<String> {
        if pid <= 0 || self.process != Some((pid, system::started(pid)?)) {
            return None;
        }
        let mut other = None;
        for (path, file) in rollouts(pid, &self.root) {
            if self.session.as_ref().is_some_and(|s| s.path == path) {
                continue;
            }
            let mut session = Session::new(&self.root, path, Some(file)).ok()?;
            let row = session.header(false).ok()??;
            let meta = &row["payload"];
            if subagent(meta) {
                continue;
            }
            if !main_session(meta)
                || other.is_some()
                || self.session.as_ref().is_some_and(|s| s.id == session.id)
            {
                return None;
            }
            other = Some(session.id);
        }
        other
    }

    pub fn unfinished(&self) -> bool {
        !self.pending.is_empty()
            || self
                .session
                .as_ref()
                .is_some_and(|s| !self.owned || !s.partial.is_empty())
    }

    pub fn drain(
        &mut self,
        pid: i32,
        last: bool,
        mut tell: impl FnMut(Vec<Event>),
    ) -> io::Result<bool> {
        let mut cx = Cx::default();
        let result = self.read(pid, last, &mut cx);
        if result.is_err() {
            self.owned = false;
        }
        if result.is_err() || last && matches!(result, Ok(false)) {
            self.reader.end(&mut cx);
        }
        if !cx.events.is_empty() {
            tell(cx.events);
        }
        result
    }

    fn read(&mut self, pid: i32, last: bool, cx: &mut Cx) -> io::Result<bool> {
        self.discover(pid, last)?;
        if !self.owned || !self.pending.is_empty() {
            return if last { Err(INVALID.into()) } else { Ok(false) };
        }
        let session = self.session.as_mut().ok_or(INVALID)?;
        let (mut input, len) = session.open()?;
        if !std::mem::replace(&mut self.sent, true) {
            cx.events.push(Event::Session(session.id.clone()));
        }
        if !session.supported {
            return Err(io::ErrorKind::Unsupported.into());
        }
        for _ in 0..256 {
            let Some(row) = session.next(&mut input, len, last)? else {
                break;
            };
            let payload = &row["payload"];
            if !row["type"].is_string()
                || row["type"] == "session_meta"
                || row["type"] == "event_msg"
                    && (payload["type"] == "thread_rolled_back"
                        || !payload["thread_id"].is_null() && payload["thread_id"] != session.id)
            {
                return Err(INVALID.into());
            }
            self.reader.record(&row, cx);
        }
        Ok(session.position() < len)
    }
}

#[cfg(windows)]
fn rollouts(_: i32, _: &Path) -> Files {
    Files::new()
}

/// The npm launcher either replaces Node or passes its arguments to one direct child.
#[cfg(unix)]
fn rollouts(pid: i32, root: &Path) -> Files {
    let mut files = Files::new();
    let mut collect = |pid| {
        let wanted = |p: &Path| p.starts_with(root) && past::id(p).is_some();
        files.extend(system::writers(pid, wanted));
    };
    collect(pid);
    if let Some(words) = system::words(pid)
        && let Some(name) = words.first().and_then(|s| Path::new(s).file_stem())
        && matches!(name.to_str(), Some("node" | "nodejs" | "bun"))
    {
        for child in system::children(pid) {
            if let Some(args) = system::words(child)
                && let Some((program, args)) = args.split_first()
                && Path::new(program).file_stem() == Some(OsStr::new("codex"))
                && words[1..]
                    .iter()
                    .skip_while(|s| s.starts_with('-'))
                    .skip(1)
                    .eq(args)
            {
                collect(child);
            }
        }
    }
    files
}
