//! Only the records Claude appends after the handoff belong to this run.

use crate::Claude;
use crate::past::{self, Transcript, list};
use bc_engine::{Cx, Event, Reader, Spec, nonempty, rows::Paths, system, var};
use bc_proto::{Content, RequestId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_LINE: u64 = 80 * 1024 * 1024;
const BATCH: u64 = 2 * 1024 * 1024;
const RECENT: usize = 4096;

#[derive(Serialize, Deserialize)]
pub struct Journal {
    home: PathBuf,
    cwd: PathBuf,
    id: String,
    path: PathBuf,
    at: u64,
    identified: bool,
    reader: Transcript,
    #[serde(default)]
    answer: bool,
    #[serde(default)]
    recent: VecDeque<String>,
    #[serde(skip)]
    seen: HashSet<String>,
    #[serde(skip)]
    partial: Vec<u8>,
    #[serde(skip)]
    misses: u32,
}

impl Claude {
    /// Replay only this session's records, up to the size at open, even if Claude is still writing.
    pub fn saved_records(
        home: &Path,
        cwd: &Path,
        id: &str,
        mut receive: impl FnMut(Event),
    ) -> io::Result<()> {
        if !list::is_id(id) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = system::regular(&session_file(home, cwd, id))?;
        let size = file.metadata()?.len();
        let mut file = BufReader::new(file.take(size));
        let mut reader = Transcript::new(Paths {
            cwd: cwd.to_owned(),
            person: None,
        });
        let mut cx = Cx::default();
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = (&mut file).take(MAX_LINE).read_until(b'\n', &mut line)?;
            if n as u64 == MAX_LINE {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if !line.ends_with(b"\n") {
                return Ok(());
            }
            if let Some(row) = bc_engine::frame(&line)
                && row["sessionId"] == id
                && row["isSidechain"] != true
                && row["cwd"].as_str().map(Path::new) == Some(cwd)
            {
                reader.interactive(row, &mut cx);
                cx.events.drain(..).for_each(&mut receive);
            }
        }
    }

    /// Only chosen profiles that share this project store can own this session.
    pub fn shared(home: &Path, homes: &[PathBuf]) -> Vec<PathBuf> {
        let mut shared = vec![home.to_owned()];
        if let Ok(root) = system::real(&home.join("projects")) {
            shared.extend(
                homes
                    .iter()
                    .filter(|other| {
                        *other != home
                            && system::real(&other.join("projects")).is_ok_and(|p| p == root)
                    })
                    .cloned(),
            );
        }
        shared
    }

    pub fn check_session(spec: &Spec, homes: &[PathBuf]) -> Result<(), String> {
        if let Some(id) = &spec.resume
            && list::running(&Self::shared(&spec.home, homes)).contains(id)
        {
            return Err("This Claude session is already running. Exit it first.".into());
        }
        Ok(())
    }
}

fn session_file(home: &Path, cwd: &Path, id: &str) -> PathBuf {
    let project: String = cwd.to_string_lossy().chars().map(list::letter).collect();
    home.join("projects")
        .join(project)
        .join(format!("{id}.jsonl"))
}

impl Journal {
    pub(crate) fn prepare(spec: &Spec, homes: &[PathBuf]) -> Result<(Self, OsString), String> {
        let id = spec
            .resume
            .clone()
            .unwrap_or_else(|| RequestId::new_v4().to_string());
        if !list::is_id(&id) || spec.copy_of.is_some() {
            return Err("Finish continuing this session in Native before opening Terminal.".into());
        }
        let mut path = session_file(&spec.home, &spec.cwd, &id);
        let mut target = OsString::from(&id);
        let mut at = 0;
        if spec.resume.is_some() {
            Claude::check_session(spec, homes)?;
            if let Some(other) = past::relocated_file(&spec.home, &spec.cwd, &id) {
                path = other;
                target = path.clone().into_os_string();
            }
            at = system::regular(&path).and_then(|file| file.metadata())
                .ok().filter(|meta| meta.len() > 0)
                .ok_or("This account cannot read the Claude session. Choose the original account in Native.")?.len();
        }
        let reader = Transcript::new(Paths {
            cwd: spec.cwd.clone(),
            person: var(&spec.env, "HOME").map(PathBuf::from),
        });
        Ok((
            Self {
                home: spec.home.clone(),
                cwd: spec.cwd.clone(),
                id,
                path,
                at,
                identified: false,
                answer: false,
                reader,
                recent: VecDeque::new(),
                seen: HashSet::new(),
                partial: vec![],
                misses: 0,
            },
            target,
        ))
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn current(&self, pid: i32) -> Option<String> {
        list::current(&self.home, pid)
    }

    pub fn unfinished(&self) -> bool {
        !self.partial.is_empty()
    }

    /// The live CLI owns the answers. Its journal identifies the question across reloads.
    pub fn question(&self) -> Option<bc_engine::Key> {
        self.reader.question()
    }

    fn open(&mut self, last: bool) -> io::Result<Option<File>> {
        let error = match system::regular(&self.path) {
            Ok(file) => return Ok(Some(file)),
            Err(error) => error,
        };
        let long = error.kind() == io::ErrorKind::InvalidFilename;
        if self.at != 0
            || !self.partial.is_empty()
            || (!long && error.kind() != io::ErrorKind::NotFound)
        {
            return Err(error);
        }
        // Claude shortens long components. Ordinary new sessions can wait indefinitely for a prompt.
        self.misses = self.misses.saturating_add(1);
        let shortened = long
            || self
                .path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|p| p.len() >= 200);
        if !last
            && (!shortened || !(self.misses.is_power_of_two() || self.misses.is_multiple_of(10)))
        {
            return Ok(None);
        }
        if let Some(path) = past::relocated_file(&self.home, &self.cwd, &self.id) {
            self.path = path;
            return system::regular(&self.path).map(Some);
        }
        Ok(None)
    }

    /// Only complete records advance the saved offset. Return true when another batch is ready.
    pub fn drain(&mut self, last: bool, mut tell: impl FnMut(Vec<Event>)) -> io::Result<bool> {
        let result = self.read(last, &mut tell);
        if self.identified && (result.is_err() || last && matches!(result, Ok(false))) {
            let mut cx = Cx::default();
            self.reader.end(&mut cx);
            if !cx.events.is_empty() {
                tell(cx.events);
            }
        }
        result
    }

    fn read(&mut self, last: bool, tell: &mut impl FnMut(Vec<Event>)) -> io::Result<bool> {
        let Some(mut file) = self.open(last)? else {
            return Ok(false);
        };
        let pos = self.at + self.partial.len() as u64;
        let len = file.metadata()?.len();
        let remaining = len.checked_sub(pos).ok_or(io::ErrorKind::InvalidData)?;
        if remaining == 0 && (!last || self.partial.is_empty()) {
            if self.partial.is_empty() && std::mem::take(&mut self.answer) {
                let mut cx = Cx::default();
                self.reader.settle(&mut cx);
                if !cx.events.is_empty() {
                    tell(cx.events);
                }
            }
            return Ok(false);
        }
        file.seek(SeekFrom::Start(pos))?;
        let mut file = BufReader::new(file.take(remaining.min(BATCH)));
        for _ in 0..256 {
            let room = MAX_LINE.saturating_sub(self.partial.len() as u64);
            if room == 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            (&mut file)
                .take(room)
                .read_until(b'\n', &mut self.partial)?;
            if !self.partial.ends_with(b"\n") {
                if self.partial.len() as u64 >= MAX_LINE {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                if !last || self.partial.is_empty() || self.at + (self.partial.len() as u64) < len {
                    break;
                }
            }
            if let Some(row) =
                bc_engine::frame(&self.partial).filter(|row| row["isSidechain"] != true)
            {
                self.record(row, tell)?;
            }
            self.at += self.partial.len() as u64;
            self.partial.clear();
            self.partial.shrink_to(64 * 1024);
        }
        Ok(self.at + (self.partial.len() as u64) < len)
    }

    /// Claude can repeat lines. Separate blocks of one message share message.id, but have different UUIDs.
    fn repeated(&mut self, row: &Value) -> bool {
        let Some(id) = nonempty(&row["uuid"]).filter(|id| id.len() <= 128) else {
            return false;
        };
        if self.seen.is_empty() {
            self.seen.extend(self.recent.iter().cloned());
        }
        if !self.seen.insert(id.to_owned()) {
            return true;
        }
        if self.recent.len() == RECENT
            && let Some(first) = self.recent.pop_front()
        {
            self.seen.remove(&first);
        }
        self.recent.push_back(id.to_owned());
        false
    }

    fn record(&mut self, row: Value, tell: &mut impl FnMut(Vec<Event>)) -> io::Result<()> {
        if row["sessionId"].as_str().is_some_and(|id| id != self.id)
            || row["type"] == "last-prompt" && row["explicit"] == true
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if self.repeated(&row) {
            return Ok(());
        }
        // A thinking block and the following text can both say end_turn.
        // Prefer turn_duration. Settle only an answer on a quiet poll if it never comes.
        if row["type"] == "assistant" {
            self.answer = matches!(
                row["message"]["stop_reason"].as_str(),
                Some("end_turn" | "stop_sequence" | "max_tokens")
            ) && !crate::texts(&row["message"]["content"]).is_empty();
        } else if row["type"] == "user" || row["subtype"] == "turn_duration" {
            self.answer = false;
        }
        let mut cx = Cx::default();
        self.reader.interactive(row, &mut cx);
        // Some commands change the conversation before Claude updates sessions/<pid>.
        if cx.events.iter().any(|event| {
            matches!(event, Event::Item { content: Content::User(prompt), parent: None, .. }
                if matches!(prompt.text.split_whitespace().next(),
                    Some("/clear" | "/resume" | "/branch" | "/rewind")))
        }) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if !cx.events.is_empty() {
            if !self.identified {
                cx.events.insert(0, Event::Session(self.id.clone()));
                self.identified = true;
            }
            tell(cx.events);
        }
        Ok(())
    }
}
