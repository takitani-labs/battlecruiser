use super::{BATCH, INVALID, MAX, Transcript, locate::recent, same};
use crate::past;
use bc_engine::{Cx, database, system};
use rusqlite::{Connection, OptionalExtension as _};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Steps {
    path: PathBuf,
    at: i64,
    #[serde(default)]
    pending: bool,
    #[serde(default)]
    identity: Option<(u64, u64)>,
    #[serde(default)]
    anchor: Option<u64>,
}

fn anchor(db: &Connection, at: i64) -> io::Result<Option<u64>> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if at < 0 {
        return Ok(None);
    }
    db.query_row(
        "SELECT step_type,status,step_format,length(step_payload),substr(step_payload,-512)
         FROM steps WHERE idx=?1",
        [at],
        |row| {
            let mut hash = DefaultHasher::new();
            for col in 0..4 {
                row.get::<_, Option<i64>>(col)?.hash(&mut hash);
            }
            row.get::<_, Option<Vec<u8>>>(4)?.hash(&mut hash);
            Ok(Some(hash.finish()))
        },
    )
    .map_err(io::Error::other)
}

fn summary(root: &Path, id: &str) -> io::Result<Option<(String, bool)>> {
    let db = database::open(&root.join("conversation_summaries.db"))?;
    db.query_row(
        "SELECT workspace_uris, status!='CASCADE_RUN_STATUS_IDLE' OR not_fully_idle OR has_waiting_steps
         FROM conversation_summaries WHERE conversation_id=?1 AND agent_name='' AND non_top_level=0
         AND parent_conversation_id='' AND spawner_conversation_id=''",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(io::Error::other)
}

fn belongs(db: &Connection, id: &str) -> io::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM trajectory_meta WHERE cascade_id=?1)",
        [id],
        |r| r.get(0),
    )
    .map_err(io::Error::other)
}

impl Steps {
    pub fn root(root: &Path, id: &str) -> io::Result<bool> {
        let path = root.join("conversations").join(format!("{id}.db"));
        Ok(summary(root, id)?.is_some() && belongs(&database::open(&path)?, id)?)
    }

    pub fn unfinished(&self) -> bool {
        self.pending
    }

    pub fn open(
        root: &Path,
        id: &str,
        cwd: &Path,
        resume: bool,
        started: i64,
    ) -> io::Result<Option<Self>> {
        let summaries = root.join("conversation_summaries.db");
        let path = root.join("conversations").join(format!("{id}.db"));
        if !path.try_exists()? || !summaries.try_exists()? {
            return Ok(None);
        }
        let Some((workspace, active)) = summary(root, id)? else {
            return Ok(None);
        };
        if !resume
            && (!recent(&path, started)?
                || !past::workspace(&workspace).is_some_and(|p| same(&p, cwd)))
        {
            return Err(INVALID.into());
        }
        let db = database::open(&path)?;
        let db = db.unchecked_transaction().map_err(io::Error::other)?;
        if !belongs(&db, id)? {
            return Err(INVALID.into());
        }
        let (at, waiting) = if resume {
            db.query_row(
                "SELECT coalesce(max(idx),-1), min(idx) FILTER (WHERE status IN (0,1,2,8,9,11))
                FROM steps",
                [],
                |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?)),
            )
            .map_err(io::Error::other)?
        } else {
            (-1, None)
        };
        let at = waiting.map_or(at, |idx| idx.saturating_sub(1));
        Ok(Some(Self {
            identity: system::identity(&path, &path.metadata()?),
            anchor: anchor(&db, at)?,
            path,
            at,
            pending: active || waiting.is_some(),
        }))
    }

    pub(super) fn snapshot(&self, id: &str) -> io::Result<(Connection, bool)> {
        let root = self.path.parent().and_then(Path::parent).ok_or(INVALID)?;
        let (_, pending) = summary(root, id)?.ok_or(io::ErrorKind::WouldBlock)?;
        let db = database::open(&self.path)?;
        // The identity check and the following rows must use the same read transaction.
        db.execute_batch("BEGIN").map_err(io::Error::other)?;
        if !belongs(&db, id)?
            || self.identity != system::identity(&self.path, &self.path.metadata()?)
            || self.anchor != anchor(&db, self.at)?
        {
            return Err(INVALID.into());
        }
        Ok((db, pending))
    }

    pub fn read(
        &mut self,
        id: &str,
        last: bool,
        reader: &mut Transcript,
        cx: &mut Cx,
    ) -> io::Result<bool> {
        let (db, pending) = self.snapshot(id)?;
        self.pending = pending;
        let mut query = db.prepare("SELECT idx,step_type,status,step_format,step_payload FROM steps WHERE idx>?1 ORDER BY idx LIMIT 257")
            .map_err(io::Error::other)?;
        let mut rows = query.query([self.at]).map_err(io::Error::other)?;
        let mut size = 0;
        let mut count = 0;
        while let Some(row) = rows.next().map_err(io::Error::other)? {
            if size >= BATCH || count == 256 {
                self.anchor = anchor(&db, self.at)?;
                return Ok(true);
            }
            let state: i32 = row.get(2).map_err(io::Error::other)?;
            if matches!(state, 0..=2 | 8 | 9 | 11) {
                self.pending = true;
                if last {
                    return Err(INVALID.into());
                }
                break;
            }
            let kind: i32 = row.get(1).map_err(io::Error::other)?;
            if state == 3 && matches!(kind, 14 | 15 | 132) {
                if row.get::<_, i32>(3).map_err(io::Error::other)? != 0 {
                    return Err(INVALID.into());
                }
                let bytes = row
                    .get_ref(4)
                    .map_err(io::Error::other)?
                    .as_blob()
                    .map_err(io::Error::other)?;
                if bytes.len() as u64 > MAX {
                    return Err(INVALID.into());
                }
                size += bytes.len() as u64;
                show(kind, bytes, reader, cx)?;
            }
            self.at = row.get(0).map_err(io::Error::other)?;
            count += 1;
        }
        if count != 0 {
            self.anchor = anchor(&db, self.at)?;
        }
        Ok(false)
    }
}

// Only length-delimited fields from the Cortex step descriptors. Never search arbitrary
// blobs for printable strings: they also contain instructions and private model state.
fn number(bytes: &mut &[u8]) -> io::Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = bytes.split_first().ok_or(INVALID)?;
        *bytes = rest;
        if shift == 63 && byte > 1 {
            return Err(INVALID.into());
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    Err(INVALID.into())
}

fn fields(mut bytes: &[u8], field: u64) -> io::Result<Vec<&[u8]>> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let key = number(&mut bytes)?;
        let len = match key & 7 {
            0 => {
                number(&mut bytes)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(number(&mut bytes)?).map_err(|_| INVALID)?,
            5 => 4,
            _ => return Err(INVALID.into()),
        };
        let (value, rest) = bytes.split_at_checked(len).ok_or(INVALID)?;
        bytes = rest;
        if key == field * 8 + 2 {
            if found.len() >= 4096 {
                return Err(INVALID.into());
            }
            found.push(value);
        }
    }
    Ok(found)
}

fn one(bytes: &[u8], field: u64) -> io::Result<&[u8]> {
    Ok(fields(bytes, field)?.first().copied().unwrap_or_default())
}

fn text(bytes: &[u8], field: u64) -> io::Result<&str> {
    std::str::from_utf8(one(bytes, field)?).map_err(|_| INVALID.into())
}

fn show(kind: i32, bytes: &[u8], reader: &mut Transcript, cx: &mut Cx) -> io::Result<()> {
    match kind {
        14 => {
            let input = one(bytes, 19)?;
            let mut prompt = text(input, 2)?.to_owned();
            if prompt.is_empty() {
                for part in fields(input, 3)? {
                    prompt.push_str(text(part, 1)?)
                }
            }
            reader.user(prompt, cx);
        }
        15 => {
            let response = one(bytes, 20)?;
            let edited = text(response, 8)?;
            reader.answer(
                if edited.is_empty() {
                    text(response, 1)?
                } else {
                    edited
                },
                cx,
            );
            let calls = fields(response, 7)?;
            for call in &calls {
                reader.call(text(call, 1)?, text(call, 2)?, &text(call, 3)?.into(), cx);
            }
            if calls.is_empty() && !response.is_empty() {
                reader.end(true, cx);
            }
        }
        132 => {
            let call = one(one(bytes, 5)?, 4)?;
            let result = one(one(bytes, 140)?, 2)?;
            reader.result(text(call, 1)?, text(result, 1)?, false, cx);
        }
        _ => {}
    }
    Ok(())
}
