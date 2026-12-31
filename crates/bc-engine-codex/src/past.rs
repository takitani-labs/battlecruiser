//! The sessions that Codex has on disk. The files are all of them. The index of a home says faster what most are, but not
//! all of them are in it.

mod told;

pub(crate) use told::Turns;

use crate::{nonempty, outside::texts, string};
use bc_engine::{Listing, Past, database, entries, frame, in_parallel, rows::line};
use bc_proto::{Millis, RequestId};
use rusqlite::Row;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The name under which the plugin for Claude Code begins its sessions.
const PLUGIN: &str = "Claude Code";
pub(crate) const ARCHIVE: &str = "archived_sessions";
/// The first message comes long before this.
const MOST: u64 = 1024 * 1024;

pub(crate) struct Session {
    pub past: Past,
    pub path: PathBuf,
    indexed: bool,
}

/// What a home knows about a session without its file.
#[derive(Default)]
struct Known {
    title: Option<String>,
    about: Option<About>,
    last: Option<Millis>,
}

struct About {
    folder: String,
    source: String,
    /// Empty in old files.
    origin: String,
    subagent: bool,
    git_commit: Option<String>,
    git_origin: Option<String>,
}

impl About {
    fn new(
        folder: String,
        source: String,
        kind: &str,
        origin: String,
        git_commit: Option<String>,
        git_origin: Option<String>,
    ) -> Self {
        Self {
            subagent: kind == "subagent" || source.starts_with(r#"{"subagent""#),
            folder,
            source,
            origin,
            git_commit: git_commit.filter(|s| !s.trim().is_empty()),
            git_origin: git_origin.filter(|s| !s.trim().is_empty()),
        }
    }

    /// From the first line of a file.
    fn read(head: &Value) -> Self {
        let source = &head["source"];
        let source = source
            .as_str()
            .map_or_else(|| source.to_string(), Into::into);
        let of = |field| string(head, field);
        let git = &head["git"];
        Self::new(
            of("cwd").into(),
            source,
            of("thread_source"),
            of("originator").into(),
            nonempty(&git["commit_hash"]).map(str::to_owned),
            nonempty(&git["repository_url"]).map(str::to_owned),
        )
    }
}

struct Rollout {
    home: PathBuf,
    id: String,
    path: PathBuf,
    known: Option<Known>,
}

pub(crate) fn list_all(homes: &[PathBuf]) -> Listing {
    let mut list = Listing::default();
    let sessions = sessions(homes, None, &mut list);
    list.sessions = sessions.into_iter().map(|session| session.past).collect();
    list
}

pub(crate) fn find(homes: &[PathBuf], id: &str) -> io::Result<Option<Session>> {
    let mut list = Listing::default();
    let session = sessions(homes, Some(id), &mut list).pop();
    if session.is_none() && !list.errors.is_empty() {
        return Err(io::Error::other(list.errors.join(", ")));
    }
    Ok(session)
}

fn sessions(homes: &[PathBuf], only: Option<&str>, list: &mut Listing) -> Vec<Session> {
    let mut files = vec![];
    for home in homes {
        let mut index = index(home, list);
        for path in rollouts(home, list) {
            if let Some(id) = id(&path).filter(|id| only.is_none_or(|only| only == *id)) {
                files.push(Rollout {
                    home: home.clone(),
                    id: id.into(),
                    known: index.remove(id),
                    path,
                });
            }
        }
    }
    let read = |file: &Rollout| file.read().map_err(|e| (file.path.clone(), e));
    let mut sessions = vec![];
    for session in in_parallel(&files, read) {
        match session {
            Ok(session) => sessions.extend(session),
            Err((_, e)) if e.kind() == io::ErrorKind::NotFound => {}
            Err((path, e)) => list.failed(&path, e),
        }
    }
    // Two homes can have the same file, and the one where it went on last is the only one that tells all of it.
    sessions.sort_by_key(|s| Reverse((s.indexed, s.past.last)));
    let mut seen = HashSet::new();
    sessions.retain(|s| seen.insert(s.past.id.clone()));
    sessions.sort_by_key(|s| Reverse(s.past.last));
    sessions
}

fn rollouts(home: &Path, list: &mut Listing) -> Vec<PathBuf> {
    let mut folders = vec![home.join("sessions")];
    // Year, month and day.
    for _ in 0..3 {
        let inner = folders.iter().flat_map(|folder| list.entries(folder));
        folders = inner.filter(|path| path.is_dir()).collect();
    }
    folders.push(home.join(ARCHIVE));
    let files = folders.iter().flat_map(|folder| list.entries(folder));
    files.collect()
}

pub(crate) fn id(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    let id = name.get(name.len().checked_sub(36)?..)?;
    id.parse::<RequestId>().is_ok().then_some(id)
}

pub(crate) fn state(home: &Path) -> Option<PathBuf> {
    let number = |path: &PathBuf| {
        let name = path.file_name()?.to_str()?;
        let number = name.strip_prefix("state_")?.strip_suffix(".sqlite")?;
        number.parse::<u32>().ok()
    };
    entries(home)
        .filter(|p| number(p).is_some())
        .max_by_key(number)
}

/// By the ids.
fn index(home: &Path, list: &mut Listing) -> HashMap<String, Known> {
    let mut index = HashMap::new();
    if let Some(path) = state(home) {
        match rows(&path) {
            Ok(rows) => index.extend(rows),
            Err(e) => list.failed(&path, e),
        }
    }
    let path = home.join("session_index.jsonl");
    let names = File::open(&path).map(BufReader::new);
    for line in names.into_iter().flat_map(|names| names.split(b'\n')) {
        let line = frame(&line.unwrap_or_default()).unwrap_or_default();
        if let (Some(id), Some(name)) = (nonempty(&line["id"]), nonempty(&line["thread_name"])) {
            let known: &mut Known = index.entry(id.into()).or_default();
            known.title = Some(name.into());
        }
    }
    index
}

fn rows(path: &Path) -> io::Result<Vec<(String, Known)>> {
    const ALL: &str =
        "SELECT id, substr(coalesce(nullif(trim(name), ''), preview), 1, 1000), cwd, source,
        coalesce(thread_source, ''), originator, updated_at_ms, git_sha, git_origin_url FROM threads";
    let known = |row: &Row<'_>| {
        let title: String = row.get(1)?;
        let (folder, source): (_, String) = (row.get(2)?, row.get(3)?);
        let (kind, origin): (String, Option<String>) = (row.get(4)?, row.get(5)?);
        let (git_commit, git_origin): (Option<String>, Option<String>) = (row.get(7)?, row.get(8)?);
        let known = Known {
            title: Some(title).filter(|title| !title.trim().is_empty()),
            about: origin
                .map(|origin| About::new(folder, source, &kind, origin, git_commit, git_origin)),
            last: row.get(6)?,
        };
        Ok((row.get(0)?, known))
    };
    let db = database::open(path)?;
    let read = || {
        let mut all = db.prepare(ALL)?;
        all.query_map([], known)?.collect::<rusqlite::Result<_>>()
    };
    read().map_err(io::Error::other)
}

impl Rollout {
    /// Nothing if it is no conversation of a person or a program with the agent, or if nobody said anything in it.
    fn read(&self) -> io::Result<Option<Session>> {
        let nothing = Known::default();
        let known = self.known.as_ref().unwrap_or(&nothing);
        let file = self.path.metadata()?;
        let mut lines = None;
        let mut next = || {
            if lines.is_none() {
                let file = File::open(&self.path)?.take(MOST);
                lines = Some(BufReader::new(file).split(b'\n'));
            }
            lines.as_mut().and_then(Iterator::next).transpose()
        };
        let mut head = None;
        if known.about.is_none() || known.title.is_none() {
            let Some(line) = next()? else { return Ok(None) };
            let line = frame(&line).unwrap_or_default();
            if line["type"] != "session_meta" {
                return Err(io::ErrorKind::InvalidData.into());
            }
            head = Some(About::read(&line["payload"]));
        }
        let Some(about) = known.about.as_ref().or(head.as_ref()) else {
            return Ok(None);
        };
        if about.subagent {
            return Ok(None);
        }
        let title = match &known.title {
            Some(title) => title.clone(),
            None => loop {
                let Some(line) = next()? else { return Ok(None) };
                if let Some(said) = frame(&line).as_ref().and_then(said) {
                    break said;
                }
            },
        };
        let past = Past {
            id: self.id.clone(),
            title: line(&title),
            folder: Some(about.folder.clone().into()).filter(|f: &PathBuf| f.is_absolute()),
            last: known
                .last
                .unwrap_or_else(|| file.modified().map_or(0, millis)),
            bytes: file.len(),
            person: about.source != "exec" && about.origin != PLUGIN,
            running: false,
            homes: vec![self.home.clone()],
            git_commit: about.git_commit.clone(),
            git_origin: about.git_origin.clone(),
            file: Some(self.path.clone()),
        };
        Ok(Some(Session {
            past,
            path: self.path.clone(),
            indexed: known.last.is_some(),
        }))
    }
}

/// What the person wrote, if this line is that. It is empty if there was only a picture.
fn said(line: &Value) -> Option<String> {
    let event = &line["payload"];
    match string(event, "type") {
        _ if line["type"] != "event_msg" => None,
        "user_message" => Some(string(event, "message").into()),
        "item_completed" if event["item"]["type"] == "UserMessage" => {
            Some(texts(&event["item"]["content"]))
        }
        _ => None,
    }
}

pub(crate) fn millis(time: SystemTime) -> Millis {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis().try_into().unwrap_or(Millis::MAX)
}
