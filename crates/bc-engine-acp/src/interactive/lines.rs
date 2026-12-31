use super::{BATCH, INVALID, MAX, Store, Transcript};
use bc_engine::{Cx, frame, system};
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const ANCHOR: usize = 4096;

#[derive(Serialize, Deserialize)]
pub(super) struct Lines {
    pub(super) path: PathBuf,
    identity: (u64, u64),
    at: u64,
    // A rewind can rewrite the same inode and grow past the old offset between polls.
    #[serde(default)]
    tail: Option<(usize, u64)>,
    #[serde(default)]
    after_header: bool,
    // Only complete records advance at, so reload can reread an unfinished line.
    #[serde(skip)]
    partial: Vec<u8>,
    #[serde(skip)]
    quiet: Option<Instant>,
}

fn tail(bytes: &[u8]) -> (usize, u64) {
    let bytes = &bytes[bytes.len().saturating_sub(ANCHOR)..];
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    (bytes.len(), hash.finish())
}

impl Lines {
    pub(super) fn unfinished(&self) -> bool {
        !self.partial.is_empty()
    }

    pub fn open(path: PathBuf, resume: bool) -> io::Result<Self> {
        let mut file = system::regular(&path)?;
        let meta = file.metadata()?;
        let identity = system::identity(&path, &meta).ok_or(INVALID)?;
        let mut saved = vec![];
        if resume {
            saved.resize(meta.len().min(ANCHOR as u64) as usize, 0);
            file.seek(SeekFrom::Start(meta.len() - saved.len() as u64))?;
            file.read_exact(&mut saved)?;
            if !saved.ends_with(b"\n") {
                return Err(INVALID.into());
            }
        }
        Ok(Self {
            path,
            identity,
            at: if resume { meta.len() } else { 0 },
            tail: resume.then(|| tail(&saved)),
            after_header: false,
            partial: vec![],
            quiet: None,
        })
    }

    pub(super) fn checked(&self) -> io::Result<(std::fs::File, u64, [u8; ANCHOR])> {
        let mut file = system::regular(&self.path)?;
        let meta = file.metadata()?;
        if system::identity(&self.path, &meta) != Some(self.identity) {
            return Err(INVALID.into());
        }
        let pos = self.at + self.partial.len() as u64;
        let len = meta.len();
        if len < pos {
            return Err(INVALID.into());
        }
        let mut anchor = [0; ANCHOR];
        if let Some((count, digest)) = self.tail {
            let from = self.at.checked_sub(count as u64).ok_or(INVALID)?;
            file.seek(SeekFrom::Start(from))?;
            let saved = anchor.get_mut(..count).ok_or(INVALID)?;
            file.read_exact(saved)?;
            if tail(saved).1 != digest {
                return Err(INVALID.into());
            }
        }
        if !self.partial.is_empty() {
            let bytes = &self.partial[self.partial.len().saturating_sub(ANCHOR)..];
            let mut saved = [0; ANCHOR];
            file.seek(SeekFrom::Start(pos - bytes.len() as u64))?;
            file.read_exact(&mut saved[..bytes.len()])?;
            if bytes != &saved[..bytes.len()] {
                return Err(INVALID.into());
            }
        }
        Ok((file, len, anchor))
    }

    pub fn read(
        &mut self,
        store: Store,
        id: &str,
        last: bool,
        reader: &mut Transcript,
        cx: &mut Cx,
    ) -> io::Result<bool> {
        let (mut file, len, mut anchor) = self.checked()?;
        let mut used = self.tail.map_or(0, |(count, _)| count);
        let pos = self.at + self.partial.len() as u64;
        let remaining = len - pos;
        if remaining == 0 && (!last || self.partial.is_empty()) {
            // Gemini may append tool calls to the same answer after saving its text.
            if matches!(store, Store::Gemini)
                && self.partial.is_empty()
                && self.quiet.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(1)
            {
                reader.settle(cx);
            }
            return Ok(false);
        }
        file.seek(SeekFrom::Start(pos))?;
        let mut file = BufReader::new(file.take(remaining.min(BATCH)));
        for _ in 0..256 {
            let room = MAX.saturating_sub(self.partial.len() as u64);
            (&mut file)
                .take(room)
                .read_until(b'\n', &mut self.partial)?;
            if !self.partial.ends_with(b"\n") {
                if self.partial.len() as u64 >= MAX {
                    return Err(INVALID.into());
                }
                if !last || self.partial.is_empty() || self.at + (self.partial.len() as u64) < len {
                    break;
                }
            }
            let row = frame(&self.partial).ok_or(INVALID)?;
            match store {
                Store::Grok => reader.grok(id, &row, cx)?,
                Store::Kimi => reader.kimi(&row, cx),
                Store::Gemini => {
                    if self.after_header
                        && let Some(messages) = row["$set"]["messages"].as_array()
                    {
                        if !row["$set"]["sessionId"].is_null() || !row["sessionId"].is_null() {
                            return Err(INVALID.into());
                        }
                        for message in messages {
                            reader.gemini(id, message, cx)?;
                        }
                    } else {
                        reader.gemini(id, &row, cx)?;
                    }
                    self.after_header = self.at == 0 && row["sessionId"] == id;
                }
                Store::Muse => reader.muse(id, &row, cx)?,
                _ => return Err(INVALID.into()),
            }
            self.at += self.partial.len() as u64;
            let keep = used.min(ANCHOR.saturating_sub(self.partial.len()));
            anchor.copy_within(used - keep..used, 0);
            let bytes = &self.partial[self.partial.len().saturating_sub(ANCHOR)..];
            used = keep + bytes.len();
            anchor[keep..used].copy_from_slice(bytes);
            self.partial.clear();
            self.partial.shrink_to(64 << 10);
        }
        self.tail = Some(tail(&anchor[..used]));
        if matches!(store, Store::Gemini) {
            self.quiet = Some(Instant::now());
        }
        Ok(self.at + (self.partial.len() as u64) < len)
    }
}
