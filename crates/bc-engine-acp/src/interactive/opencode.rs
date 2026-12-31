use super::{BATCH, INVALID, MAX, Transcript, same};
use crate::{list, nonempty, string};
use bc_engine::{Cx, Key, database, frame};
use rusqlite::{Connection, OptionalExtension as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Messages {
    path: PathBuf,
    created: i64,
    #[serde(default)]
    slug: Option<String>,
    at: i64,
    #[serde(default)]
    anchor: Option<String>,
    #[serde(default)]
    pending: bool,
    #[serde(default)]
    tail: Option<Tail>,
    #[serde(default)]
    closed: Option<i64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Tail {
    seq: i64,
    id: String,
    parts: BTreeMap<i64, Part>,
    text: BTreeMap<i64, (Key, u64)>,
}

#[derive(Serialize, Deserialize)]
struct Part {
    updated: i64,
    digest: u64,
    waiting: bool,
}

struct Session {
    directory: String,
    created: i64,
    slug: String,
    latest: Option<i64>,
    updated: i64,
    active: bool,
    idle: Option<i64>,
    outcome: Option<String>,
}

fn session(db: &Connection, id: &str) -> io::Result<Option<Session>> {
    db.query_row(
        "SELECT directory,s.time_created,slug,m.seq,coalesce(m.time_updated,0),
            time_compacting IS NOT NULL OR (time_busy IS NOT NULL AND (time_idle IS NULL OR time_busy>time_idle)),
            time_idle,idle_outcome FROM session_v2 s LEFT JOIN session_message m
            ON m.session_id=s.id AND m.seq=(SELECT max(seq) FROM session_message WHERE session_id=s.id)
            WHERE s.id=?1 AND parent_id IS NULL
            AND time_archived IS NULL AND revert IS NULL",
        [id],
        |r| Ok(Session {
            directory: r.get(0)?,
            created: r.get(1)?,
            slug: r.get(2)?,
            latest: r.get(3)?,
            updated: r.get(4)?,
            active: r.get(5)?,
            idle: r.get(6)?,
            outcome: r.get(7)?,
        }),
    )
    .optional()
    .map_err(io::Error::other)
}

impl Session {
    fn outcome(&self) -> Option<bool> {
        if self.active || self.idle? < self.updated {
            return None;
        }
        Some(matches!(self.outcome.as_deref()?, "success" | "succeeded"))
    }
}

impl Messages {
    pub fn unfinished(&self) -> bool {
        self.pending || self.tail.is_some()
    }

    pub fn open(path: PathBuf, id: &str, cwd: &Path, resume: bool) -> io::Result<Option<Self>> {
        if !path.try_exists()? {
            return Ok(None);
        }
        let db = database::open(&path)?;
        let tx = db.unchecked_transaction().map_err(io::Error::other)?;
        let Some(state) = session(&tx, id)? else {
            return Ok(None);
        };
        if !same(Path::new(&state.directory), cwd) {
            return Err(INVALID.into());
        }
        let mut messages = Self {
            path,
            created: state.created,
            slug: Some(state.slug.clone()),
            at: -1,
            anchor: None,
            pending: state.active,
            tail: None,
            closed: None,
        };
        // --session also creates a missing session. Pin the original row and its history
        // before launch, and verify them in the same snapshot as each batch of events.
        if resume {
            let seq = state.latest.ok_or(INVALID)?;
            let (message, kind): (String, String) = tx
                .query_row(
                    "SELECT id,type FROM session_message WHERE session_id=?1 AND seq=?2",
                    (id, seq),
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(io::Error::other)?;
            messages.pending = state.outcome().is_none();
            if kind == "assistant" {
                let mut tail = Tail {
                    seq,
                    id: message.clone(),
                    ..Tail::default()
                };
                let mut size = 0;
                tail.read(&tx, id, &mut size, None)?;
                if messages.pending || tail.waiting(&state) {
                    messages.tail = Some(tail);
                    messages.at = seq.checked_sub(1).ok_or(INVALID)?;
                    return Ok(Some(messages));
                }
            }
            messages.at = seq;
            messages.anchor = Some(message);
            if !messages.pending {
                messages.closed = state.idle;
            }
        }
        Ok(Some(messages))
    }

    pub fn read(
        &mut self,
        id: &str,
        last: bool,
        reader: &mut Transcript,
        cx: &mut Cx,
    ) -> io::Result<bool> {
        let db = database::open(&self.path)?;
        let tx = db.unchecked_transaction().map_err(io::Error::other)?;
        let mut state = session(&tx, id)?.ok_or(INVALID)?;
        // An insert can race the update that marks the session busy. An already
        // consumed idle timestamp cannot close another turn.
        if state.idle == self.closed
            && (reader.running || state.latest.is_some_and(|seq| seq > self.at))
        {
            state.idle = None;
        }
        if self.created != state.created
            || self.slug.as_ref().is_some_and(|slug| slug != &state.slug)
            || !same(Path::new(&state.directory), &reader.paths.cwd)
        {
            return Err(INVALID.into());
        }
        if let Some(anchor) = &self.anchor
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM session_message WHERE session_id=?1 AND seq=?2 AND id=?3)",
                (id, self.at, anchor),
                |r| r.get::<_, bool>(0),
            ).map_err(io::Error::other)?
        {
            return Err(INVALID.into());
        }
        let mut query = tx
            .prepare(
                "SELECT seq,id,type FROM session_message
             WHERE session_id=?1 AND seq>?2 ORDER BY seq LIMIT 257",
            )
            .map_err(io::Error::other)?;
        let mut rows = query.query((id, self.at)).map_err(io::Error::other)?;
        let mut size = 0;
        let mut count = 0;
        let outcome = state.outcome();
        while let Some(row) = rows.next().map_err(io::Error::other)? {
            if size >= BATCH || count == 256 {
                return Ok(true);
            }
            let seq: i64 = row.get(0).map_err(io::Error::other)?;
            let message: String = row.get(1).map_err(io::Error::other)?;
            let kind: String = row.get(2).map_err(io::Error::other)?;
            if let Some(tail) = &self.tail
                && (tail.seq != seq || tail.id != message || kind != "assistant")
            {
                return Err(INVALID.into());
            }
            match kind.as_str() {
                "assistant" => {
                    let tail = self.tail.get_or_insert_with(|| Tail {
                        seq,
                        id: message.clone(),
                        ..Tail::default()
                    });
                    tail.read(&tx, id, &mut size, Some((reader, cx)))?;
                    if Some(seq) == state.latest && (outcome.is_none() || tail.waiting(&state)) {
                        return if last { Err(INVALID.into()) } else { Ok(false) };
                    }
                    self.tail = None;
                }
                "user" | "idle" => {
                    let data = payload(&tx, id, seq, &mut size)?;
                    if kind == "user" {
                        reader.user(string(&data, "text").into(), cx);
                    } else {
                        reader.end(
                            matches!(string(&data, "outcome"), "succeeded" | "success")
                                && data["error"].is_null(),
                            cx,
                        );
                    }
                }
                _ => {}
            }
            self.anchor = Some(message);
            self.at = seq;
            count += 1;
        }
        if self.tail.is_some() {
            return Err(INVALID.into());
        }
        self.pending = state.active || state.latest.is_some() && outcome.is_none();
        if let Some(done) = outcome {
            self.closed = state.idle;
            reader.end(done, cx);
        } else if last && self.pending {
            return Err(INVALID.into());
        }
        Ok(false)
    }
}

fn payload(db: &Connection, id: &str, seq: i64, size: &mut u64) -> io::Result<Value> {
    let data: String = db.query_row(
        "SELECT data FROM session_message WHERE session_id=?1 AND seq=?2 AND length(cast(data AS blob))<=?3",
        (id, seq, MAX as i64),
        |r| r.get(0),
    ).map_err(io::Error::other)?;
    *size += data.len() as u64;
    frame(data.as_bytes()).ok_or(INVALID.into())
}

fn digest(bytes: &[u8]) -> u64 {
    // A part can change twice in the same millisecond. Bound the work on large tool output.
    let mut hash = DefaultHasher::new();
    bytes.len().hash(&mut hash);
    bytes[..bytes.len().min(2048)].hash(&mut hash);
    bytes[bytes.len().saturating_sub(2048)..].hash(&mut hash);
    hash.finish()
}

impl Tail {
    fn waiting(&self, state: &Session) -> bool {
        self.parts.values().any(|part| {
            state.idle.is_none_or(|idle| idle < part.updated)
                || part.waiting && state.outcome() != Some(false)
        })
    }

    fn read(
        &mut self,
        db: &Connection,
        id: &str,
        size: &mut u64,
        mut emit: Option<(&mut Transcript, &mut Cx)>,
    ) -> io::Result<()> {
        // The inline payload is a fallback. Once there are parts they have their
        // own revisions, independent of the message's time_updated.
        let mut query = db.prepare(
            "SELECT ordinal,time_updated,data FROM session_part WHERE session_id=?1 AND message_id=?2
             UNION ALL SELECT -1,time_updated,data FROM session_message WHERE session_id=?1 AND id=?2
             AND NOT EXISTS(SELECT 1 FROM session_part WHERE session_id=?1 AND message_id=?2)
             ORDER BY ordinal",
        ).map_err(io::Error::other)?;
        let mut rows = query.query((id, &self.id)).map_err(io::Error::other)?;
        let mut bytes = 0;
        let mut count = 0;
        while let Some(row) = rows.next().map_err(io::Error::other)? {
            let ordinal = row.get(0).map_err(io::Error::other)?;
            let updated = row.get(1).map_err(io::Error::other)?;
            let data = row
                .get_ref(2)
                .map_err(io::Error::other)?
                .as_bytes()
                .map_err(io::Error::other)?;
            bytes += data.len() as u64;
            if bytes > MAX {
                return Err(INVALID.into());
            }
            count += 1;
            if ordinal != -1 {
                self.parts.remove(&-1);
            }
            let digest = digest(data);
            if self
                .parts
                .get(&ordinal)
                .is_some_and(|p| p.updated == updated && p.digest == digest)
            {
                continue;
            }
            let part = frame(data).ok_or(INVALID)?;
            let waiting = if ordinal == -1 {
                self.inline(&part, &mut emit)
            } else {
                self.show(ordinal, &part, &mut emit)
            };
            self.parts.insert(
                ordinal,
                Part {
                    updated,
                    digest,
                    waiting,
                },
            );
        }
        if self.parts.len() != count || count == 0 {
            return Err(INVALID.into());
        }
        *size += bytes;
        Ok(())
    }

    fn inline(&mut self, data: &Value, emit: &mut Option<(&mut Transcript, &mut Cx)>) -> bool {
        let mut ready = !data["finish"].is_null() || !data["time"]["completed"].is_null();
        if let Some(text) = nonempty(&data["text"]) {
            self.answer(0, text, emit);
            ready = true;
        }
        let mut waiting = false;
        for (i, part) in list(&data["content"]).iter().enumerate() {
            waiting |= self.show(i as i64, part, emit);
            ready = true;
        }
        !ready || waiting
    }

    fn answer(&mut self, ordinal: i64, text: &str, emit: &mut Option<(&mut Transcript, &mut Cx)>) {
        let Some((reader, cx)) = emit else { return };
        let mut hash = DefaultHasher::new();
        text.hash(&mut hash);
        let hash = hash.finish();
        let old = self.text.get(&ordinal);
        if old.is_none_or(|(_, prev)| *prev != hash)
            && let Some(key) = reader.answer_at(text, old.map(|(key, _)| *key), cx)
        {
            self.text.insert(ordinal, (key, hash));
        }
    }

    fn show(
        &mut self,
        ordinal: i64,
        part: &Value,
        emit: &mut Option<(&mut Transcript, &mut Cx)>,
    ) -> bool {
        match string(part, "type") {
            "text" => {
                let text = string(part, "text");
                self.answer(ordinal, text, emit);
                return text.trim().is_empty();
            }
            "tool" => {
                let state = &part["state"];
                let id = string(part, "id");
                let status = string(state, "status");
                let done = matches!(status, "completed" | "failed" | "error");
                if let Some((reader, cx)) = emit {
                    reader.call(id, string(part, "name"), &state["input"], cx);
                    if done {
                        let output: String = list(&state["content"])
                            .iter()
                            .map(|b| string(b, "text"))
                            .collect();
                        reader.result(id, &output, status != "completed", cx);
                    }
                }
                return !done;
            }
            _ => {}
        }
        false
    }
}
