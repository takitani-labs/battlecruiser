//! The sessions that Claude Code has on disk. Only reads.

mod chain;
pub(crate) mod list;
mod outside;
mod replay;
mod words;

use bc_engine::{Event, frame, rows::Paths};
use bc_proto::Millis;
use chain::{Chain, Line};
pub(crate) use list::{find, list, open, relocated_file, whole};
pub(crate) use outside::Transcript;
use replay::Replay;
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::path::Path;

/// The first time through the file finds the lines of the conversation, and the second one reads them, so that no more
/// than one line of it is in memory.
pub(crate) struct Conversation {
    file: BufReader<File>,
    at: u64,
    lines: std::vec::IntoIter<Line>,
    line: Vec<u8>,
    replay: Replay,
    over: bool,
}

impl Conversation {
    pub fn open(path: &Path, paths: Paths) -> io::Result<Self> {
        let mut file = BufReader::with_capacity(1 << 17, File::open(path)?);
        let mut chain = Chain::default();
        let (mut at, mut line) = (0, vec![]);
        loop {
            line.clear();
            let read = file.read_until(b'\n', &mut line)?;
            chain.line(at, &line);
            at += read as u64;
            // The last one can still be on its way into the file.
            if !line.ends_with(b"\n") {
                break;
            }
        }
        file.rewind()?;
        Ok(Self {
            file,
            at: 0,
            lines: chain.conversation().into_iter(),
            line,
            replay: Replay::new(paths),
            over: false,
        })
    }

    fn row(&mut self, line: &Line) -> io::Result<Option<Value>> {
        let skip = line.at.wrapping_sub(self.at).cast_signed();
        self.file.seek_relative(skip)?;
        self.line.resize(line.bytes, 0);
        self.file.read_exact(&mut self.line)?;
        self.at = line.at + line.bytes as u64;
        Ok(frame(&self.line))
    }
}

impl Iterator for Conversation {
    type Item = io::Result<(Millis, Event)>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.replay.out.is_empty() && !self.over {
            let Some(line) = self.lines.next() else {
                self.over = true;
                self.replay.end();
                break;
            };
            match self.row(&line) {
                Ok(Some(row)) => self.replay.row(row, line.beside),
                Ok(None) => {}
                Err(error) => {
                    self.over = true;
                    return Some(Err(error));
                }
            }
        }
        self.replay.out.pop_front().map(Ok)
    }
}
