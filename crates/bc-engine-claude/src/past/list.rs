use super::words::Words;
use crate::texts;
use bc_engine::{Past, frame, nonempty, rows};
use bc_proto::{Millis, RequestId};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::fs::{self, File, Metadata};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::thread;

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
fn sessions(person: &Path, only: Option<&str>) -> Vec<Session> {
    let mut found: HashMap<(u64, u64), Session> = HashMap::new();
    for (projects, homes) in projects(person) {
        for folder in entries(&projects) {
            let files = match only {
                Some(id) => vec![folder.join(format!("{id}.jsonl"))],
                None => entries(&folder).collect(),
            };
            for path in files {
                let Some((id, file)) = session(&path) else {
                    continue;
                };
                match found.entry((file.dev(), file.ino())) {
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

fn entries(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path())
}

fn homes(person: &Path) -> Vec<PathBuf> {
    let mut homes: Vec<_> = entries(&person.join(".claude-profiles")).collect();
    homes.push(person.join(".claude"));
    homes
}

fn projects(person: &Path) -> HashMap<PathBuf, Vec<PathBuf>> {
    let mut projects: HashMap<_, Vec<_>> = HashMap::new();
    for home in homes(person) {
        if let Ok(path) = home.join("projects").canonicalize() {
            projects.entry(path).or_default().push(home);
        }
    }
    projects
}

fn session(path: &Path) -> Option<(String, Metadata)> {
    let id = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
    let file = path.metadata().ok()?;
    if !is_id(id) || !file.is_file() {
        return None;
    }
    Some((id.into(), file))
}

/// Written like this and in no other way, so that it is never a path.
fn is_id(id: &str) -> bool {
    id.parse::<RequestId>()
        .is_ok_and(|uuid| uuid.to_string() == id)
}

fn written(file: &Metadata) -> Millis {
    let nanos = file.mtime_nsec() / 1_000_000;
    file.mtime().saturating_mul(1000).saturating_add(nanos)
}

pub(crate) fn list(person: &Path) -> Vec<Past> {
    let sessions = sessions(person, None);
    let running = running(person);
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let part = sessions.len().div_ceil(workers).max(1);
    let read = |session: &Session| past(session, &running);
    thread::scope(|scope| {
        let parts: Vec<_> = sessions
            .chunks(part)
            .map(|part| scope.spawn(move || part.iter().filter_map(read).collect::<Vec<_>>()))
            .collect();
        let parts = parts.into_iter().map(|part| part.join());
        parts
            .flat_map(|part| part.unwrap_or_else(|panic| resume_unwind(panic)))
            .collect()
    })
}

pub(crate) fn find(person: &Path, id: &str) -> Option<(PathBuf, Past)> {
    if !is_id(id) {
        return None;
    }
    let session = sessions(person, Some(id)).pop()?;
    let past = past(&session, &running(person))?;
    Some((session.path, past))
}

/// The sessions that a process has open.
fn running(person: &Path) -> HashSet<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Open {
        session_id: String,
        proc_start: Value,
    }
    let mut open = HashSet::new();
    for path in homes(person)
        .iter()
        .flat_map(|h| entries(&h.join("sessions")))
    {
        let name = path.file_name().and_then(|s| s.to_str());
        let pid = name.and_then(|s| s.strip_suffix(".json"));
        let Some(pid) = pid.and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        // The number of a process that is over can belong to another one.
        let Some(start) = start(pid) else { continue };
        let read = fs::read(&path).ok();
        let read = read.and_then(|bytes| serde_json::from_slice::<Open>(&bytes).ok());
        let Some(session) = read else { continue };
        let began = &session.proc_start;
        let began = began.as_u64().or_else(|| began.as_str()?.parse().ok());
        if began == Some(start) {
            open.insert(session.session_id);
        }
    }
    open
}

fn start(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, after) = stat.rsplit_once(')')?;
    after.split_whitespace().nth(19)?.parse().ok()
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
fn letter(c: char) -> char {
    if c.is_ascii_alphanumeric() { c } else { '-' }
}

fn typed(text: &str) -> Option<String> {
    match Words::read(text) {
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
    match Words::read(&texts(content)) {
        Words::Typed(text) if !text.trim().is_empty() => Some(text),
        Words::Typed(_) if blocks.iter().any(|b| b["type"] == "image") => Some(String::new()),
        _ => None,
    }
}

fn past(session: &Session, running: &HashSet<String>) -> Option<Past> {
    let project = session.path.parent()?.file_name()?.to_string_lossy();
    let mut file = File::open(&session.path).ok()?;
    let mut read = Seen::default();
    let mut bytes = vec![];
    for most in [PART, MORE] {
        let from = session.size.saturating_sub(most);
        file.seek(SeekFrom::Start(from)).ok()?;
        bytes.clear();
        (&file).take(most).read_to_end(&mut bytes).ok()?;
        read.part(&bytes, &project, false);
        let named = [&read.named, &read.titled, &read.last];
        if !read.enough() || !read.person || named.iter().all(|s| s.is_none()) {
            file.rewind().ok()?;
            bytes.clear();
            (&file).take(most).read_to_end(&mut bytes).ok()?;
            read.part(&bytes, &project, true);
        }
        if read.enough() || session.size <= most {
            break;
        }
    }
    // A longer beginning without a word says nothing about the rest.
    if !read.spoken && session.size <= MORE {
        return None;
    }
    let titles = [read.named, read.titled, read.last, read.first];
    let title = titles.into_iter().flatten().map(|s| rows::line(&s));
    Some(Past {
        id: session.id.clone(),
        title: title
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default(),
        folder: read.moved.or(read.folder).or(read.around),
        last: session.last,
        person: read.person || !read.program,
        running: running.contains(&session.id),
        homes: session.homes.clone(),
    })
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
