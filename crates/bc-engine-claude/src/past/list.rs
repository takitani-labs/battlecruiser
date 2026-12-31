use super::words::Words;
use crate::texts;
use bc_engine::{Listing, Past, entries, frame, in_parallel, nonempty, rows, small_json, system};
use bc_proto::{Millis, RequestId};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::fs::{File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Of each end of a file. Claude Code writes the names of a session again whenever they are this far from its end.
const PART: u64 = 128 * 1024;
/// When that does not say where the agent ran, or whether anybody said anything.
const MORE: u64 = 1024 * 1024;

pub(crate) struct Session {
    pub path: PathBuf,
    id: String,
    last: Millis,
    size: u64,
    homes: Vec<PathBuf>,
}

/// Every session file, each once: profiles share them by links. What a subagent or a workflow did lies deeper.
fn sessions(homes: &[PathBuf], only: Option<&str>, list: &mut Listing) -> Vec<Session> {
    let mut found: HashMap<(u64, u64), Session> = HashMap::new();
    for (projects, homes) in projects(homes, list) {
        for folder in list.entries(&projects) {
            if !folder.is_dir() {
                continue;
            }
            let files = match only {
                Some(id) => vec![folder.join(format!("{id}.jsonl"))],
                None => list.entries(&folder),
            };
            for path in files {
                let Some((id, file)) = session(&path, list) else {
                    continue;
                };
                let Some(identity) = system::identity(&path, &file) else {
                    continue;
                };
                match found.entry(identity) {
                    Entry::Occupied(session) => session.into_mut().homes.extend(homes.clone()),
                    Entry::Vacant(place) => {
                        place.insert(Session {
                            id,
                            last: written(&file),
                            size: file.len(),
                            homes: homes.clone(),
                            path,
                        });
                    }
                }
            }
        }
    }
    let mut sessions: Vec<_> = found.into_values().collect();
    sessions.sort_unstable_by(|a, b| b.last.cmp(&a.last).then_with(|| a.path.cmp(&b.path)));
    let mut seen = HashSet::new();
    sessions.retain(|session| seen.insert(session.id.clone()));
    sessions
}

fn projects(homes: &[PathBuf], list: &mut Listing) -> HashMap<PathBuf, Vec<PathBuf>> {
    let mut projects: HashMap<_, Vec<_>> = HashMap::new();
    for home in homes {
        let path = home.join("projects");
        match system::real(&path) {
            Ok(path) => projects.entry(path).or_default().push(home.clone()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => list.failed(&path, error),
        }
    }
    projects
}

fn session(path: &Path, list: &mut Listing) -> Option<(String, Metadata)> {
    let id = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
    if !is_id(id) {
        return None;
    }
    match path.metadata() {
        Ok(file) => file.is_file().then(|| (id.into(), file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            list.failed(path, e);
            None
        }
    }
}

/// Written like this and in no other way, so that it is never a path.
pub(crate) fn is_id(id: &str) -> bool {
    id.parse::<RequestId>()
        .is_ok_and(|uuid| uuid.to_string() == id)
}

fn written(file: &Metadata) -> Millis {
    let written = file.modified().ok();
    let written = written.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    written.map_or(0, |at| at.as_millis() as Millis)
}

pub(crate) fn list(homes: &[PathBuf]) -> Listing {
    let mut list = Listing::default();
    let sessions = sessions(homes, None, &mut list);
    let running = running(homes);
    let read = |session: &Session| past(session, &running).map_err(|e| (session.path.clone(), e));
    for result in in_parallel(&sessions, read) {
        match result {
            Ok(session) => list.sessions.extend(session),
            Err((_, error)) if error.kind() == io::ErrorKind::NotFound => {}
            Err((path, error)) => list.failed(&path, error),
        }
    }
    list
}

pub(crate) fn find(homes: &[PathBuf], id: &str) -> Option<(PathBuf, Past)> {
    if !is_id(id) {
        return None;
    }
    let session = sessions(homes, Some(id), &mut Listing::default()).pop()?;
    let past = past(&session, &running(homes)).ok()??;
    Some((session.path, past))
}

/// What Claude Code notes about a process that has a session open.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    session_id: String,
    #[cfg(target_os = "linux")]
    proc_start: Value,
}

impl Open {
    fn of(pid: i32, file: &Path) -> Option<Self> {
        // The number of a process that is over can belong to another one.
        let start = system::started(pid)?;
        let open: Self = serde_json::from_value(small_json(file).ok()?).ok()?;
        open.is_since(start, file).then_some(open)
    }

    #[cfg(target_os = "linux")]
    fn is_since(&self, start: u64, _: &Path) -> bool {
        let began = &self.proc_start;
        let began = began.as_u64().or_else(|| began.as_str()?.parse().ok());
        began == Some(start)
    }

    /// Nobody says how Claude writes the start of a process here. What an earlier one left is older than this one.
    #[cfg(not(target_os = "linux"))]
    fn is_since(&self, start: u64, file: &Path) -> bool {
        let written = file.metadata().and_then(|file| file.modified()).ok();
        written.and_then(system::at).is_some_and(|at| at >= start)
    }
}

/// The sessions that a process has open.
pub(crate) fn running(homes: &[PathBuf]) -> HashSet<String> {
    let files = homes.iter().flat_map(|h| entries(&h.join("sessions")));
    let open = files.filter_map(|path| {
        let pid = path.file_name()?.to_str()?.strip_suffix(".json")?;
        Some(Open::of(pid.parse().ok()?, &path)?.session_id)
    });
    open.collect()
}

pub(crate) fn current(home: &Path, pid: i32) -> Option<String> {
    let open = Open::of(pid, &home.join(format!("sessions/{pid}.json")))?;
    Some(open.session_id)
}

/// The file of the session that this process has open, once there is one.
pub(crate) fn open(home: &Path, pid: i32) -> Option<PathBuf> {
    let id = current(home, pid)?;
    let file = format!("{id}.jsonl");
    let mut files = entries(&home.join("projects")).map(|folder| folder.join(&file));
    files.find(|file| is_id(&id) && file.is_file())
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Row {
    r#type: String,
    is_meta: bool,
    cwd: Option<PathBuf>,
    relocated_cwd: Option<PathBuf>,
    entrypoint: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    last_prompt: Option<String>,
}

#[derive(Default)]
struct Seen {
    named: Option<String>,
    titled: Option<String>,
    last: Option<String>,
    first: Option<String>,
    moved: Option<PathBuf>,
    folder: Option<PathBuf>,
    /// If nothing says better.
    around: Option<PathBuf>,
    person: bool,
    program: bool,
    spoken: bool,
}

impl Seen {
    fn enough(&self) -> bool {
        self.spoken && (self.moved.is_some() || self.folder.is_some())
    }

    /// `head` is about the beginning of the file, which is read after its end.
    fn part(&mut self, part: &[u8], project: &str, head: bool) {
        let mut first = head;
        for line in part.split(|b| *b == b'\n') {
            let Ok(row) = serde_json::from_slice::<Row>(line) else {
                continue;
            };
            if let Some(cwd) = row.cwd {
                let named = cwd
                    .to_string_lossy()
                    .chars()
                    .map(letter)
                    .eq(project.chars());
                if named && self.folder.is_none() {
                    self.folder = Some(cwd);
                } else if self.around.is_none() || std::mem::take(&mut first) {
                    self.around = Some(cwd);
                }
            }
            match row.entrypoint {
                Some(entry) if entry.starts_with("sdk-") => self.program = true,
                Some(_) => self.person = true,
                None => {}
            }
            let set = |to: &mut Option<String>, text: Option<String>| {
                if let Some(text) = text.filter(|s| !s.trim().is_empty())
                    && (!head || to.is_none())
                {
                    *to = Some(text);
                }
            };
            set(&mut self.named, row.custom_title);
            set(&mut self.titled, row.ai_title);
            set(&mut self.last, row.last_prompt.and_then(|s| typed(&s)));
            if row.relocated_cwd.is_some() && (!head || self.moved.is_none()) {
                self.moved = row.relocated_cwd;
            }
            match row.r#type.as_str() {
                "assistant" => self.spoken = true,
                "user" if !row.is_meta && self.first.is_none() && (head || !self.spoken) => {
                    let words = said(line);
                    self.spoken |= words.is_some();
                    if head {
                        self.first = words;
                    }
                }
                _ => {}
            }
        }
    }
}

/// How Claude Code makes the name of a folder of sessions from the folder in which it ran.
pub(crate) fn letter(c: char) -> char {
    if c.is_ascii_alphanumeric() { c } else { '-' }
}

fn typed(text: &str) -> Option<String> {
    match Words::read(text, &Value::Null) {
        Words::Typed(text) | Words::Ran(text) => Some(text),
        _ => None,
    }
}

/// What the person wrote in this row, if it is that.
fn said(line: &[u8]) -> Option<String> {
    let row = frame(line)?;
    let content = &row["message"]["content"];
    let blocks = bc_engine::list(content);
    if blocks.iter().any(|b| b["type"] == "tool_result") {
        return None;
    }
    match Words::read(&texts(content), &row["origin"]) {
        Words::Typed(text) if !text.trim().is_empty() => Some(text),
        Words::Typed(_) if blocks.iter().any(|b| b["type"] == "image") => Some(String::new()),
        _ => None,
    }
}

fn past(session: &Session, running: &HashSet<String>) -> io::Result<Option<Past>> {
    let project = session
        .path
        .parent()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    let mut file = File::open(&session.path)?;
    let mut read = Seen::default();
    let mut bytes = vec![];
    for most in [PART, MORE] {
        let from = session.size.saturating_sub(most);
        file.seek(SeekFrom::Start(from))?;
        bytes.clear();
        (&file).take(most).read_to_end(&mut bytes)?;
        read.part(&bytes, &project, false);
        let named = [&read.named, &read.titled, &read.last];
        if !read.enough() || !read.person || named.iter().all(|s| s.is_none()) {
            file.rewind()?;
            bytes.clear();
            (&file).take(most).read_to_end(&mut bytes)?;
            read.part(&bytes, &project, true);
        }
        if read.enough() || session.size <= most {
            break;
        }
    }
    // A longer beginning without a word says nothing about the rest.
    if !read.spoken && session.size <= MORE {
        return Ok(None);
    }
    let titles = [read.named, read.titled, read.last, read.first];
    let title = titles.into_iter().flatten().map(|s| rows::line(&s));
    Ok(Some(Past {
        id: session.id.clone(),
        title: title
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default(),
        folder: read.moved.or(read.folder).or(read.around),
        last: session.last,
        bytes: session.size,
        person: read.person || !read.program,
        running: running.contains(&session.id),
        homes: session.homes.clone(),
        git_commit: None,
        git_origin: None,
        file: Some(session.path.clone()),
    }))
}

/// Path to a session file stored under another project folder when the session continues in `cwd`.
pub(crate) fn relocated_file(home: &Path, cwd: &Path, id: &str) -> Option<PathBuf> {
    if !is_id(id) {
        return None;
    }
    let name = format!("{id}.jsonl");
    let projects = home.join("projects");
    let current: String = cwd.to_string_lossy().chars().map(letter).collect();
    if projects.join(&current).join(&name).is_file() {
        return None;
    }
    entries(&projects)
        .map(|folder| folder.join(&name))
        .find(|path| path.is_file())
}

/// Whether the copy of a session was made. Claude Code names it first, and writes the conversation only later.
pub(crate) fn whole(home: &Path, copy: &str, source: &str) -> bool {
    let file = |id: &str| {
        let mut folders = entries(&home.join("projects"));
        folders.find_map(|folder| File::open(folder.join(format!("{id}.jsonl"))).ok())
    };
    let Some(copy) = file(copy) else { return false };
    let mut last = None;
    for line in BufReader::new(copy).split(b'\n').map_while(Result::ok) {
        let row = frame(&line).unwrap_or_default();
        let holds = matches!(
            row["type"].as_str(),
            Some("user" | "assistant" | "attachment")
        );
        if holds && let Some(id) = nonempty(&row["uuid"]) {
            last = Some(id.to_owned());
        }
    }
    let Some(last) = last else { return false };
    // What it took over has the names that it had, and what came since has new ones.
    let Some(source) = file(source) else {
        return true;
    };
    let mut lines = BufReader::new(source).split(b'\n').map_while(Result::ok);
    !lines.any(|line| frame(&line).is_some_and(|row| row["uuid"] == last.as_str()))
}
