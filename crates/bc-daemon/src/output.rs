//! What a program printed into a file, whose path its agent gave.

mod follow;
#[cfg(test)]
mod tests;

pub use follow::Outputs;

use bc_engine::{plain_output, rows, without_end};
use rustix::fs::OFlags;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

/// The daemon keeps no more of any part, and reads no more of a file at once.
pub const PART: usize = 256 * 1024;

#[derive(Debug, PartialEq)]
pub struct Tail {
    /// How much of the file is above `text`.
    pub before: u64,
    pub text: String,
}

/// The end of a file, as somebody would read it on a terminal. It starts at `from` as long as a part can hold all after
/// that, and otherwise so that it has about `room` bytes. `None`: there is no such file, or it is no plain one.
pub fn tail(path: &Path, room: usize, from: Option<u64>) -> Option<Tail> {
    // Whoever writes to a pipe goes on when it is opened, so it must not be, not even to look at what it is.
    if !path.is_absolute() || !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let flags = OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::NOCTTY;
    let flags = flags.bits().cast_signed();
    let file = File::options().read(true).custom_flags(flags).open(path);
    let mut file = file.ok()?;
    let found = file.metadata().ok()?;
    if !found.is_file() {
        return None;
    }
    let len = found.len();
    let holds = |from: &u64| len.checked_sub(*from).is_some_and(|n| n <= PART as u64);
    let start = from.filter(holds);
    let mut before = start.unwrap_or_else(|| len.saturating_sub(room as u64));
    file.seek(SeekFrom::Start(before)).ok()?;
    let mut bytes = Vec::new();
    file.take(len - before).read_to_end(&mut bytes).ok()?;
    if before > 0 && start.is_none() {
        let cut = first_whole(&bytes);
        bytes.drain(..cut);
        before += cut as u64;
    }
    if let Err(error) = std::str::from_utf8(&bytes)
        && error.error_len().is_none()
    {
        bytes.truncate(error.valid_up_to());
    }
    let text = plain_output(&String::from_utf8_lossy(&bytes));
    let text = without_end(&text);
    // Bytes that are no text can become longer.
    let cut = text.ceil_char_boundary(text.len().saturating_sub(PART));
    Some(Tail {
        before: before + cut as u64,
        text: text[cut..].into(),
    })
}

/// Where the first line begins that is there whole, or else the first character.
fn first_whole(bytes: &[u8]) -> usize {
    let mut half = bytes.iter().take(bytes.len() / 2);
    let is_inside = |byte: &&u8| **byte & 0xC0 == 0x80;
    match half.position(|byte| *byte == b'\n') {
        Some(end) => end + 1,
        None => bytes.iter().take(3).take_while(is_inside).count(),
    }
}

/// The last line that says something.
pub fn last_line(text: &str) -> String {
    let mut lines = text.lines().rev();
    let last = lines.find(|line| !line.trim().is_empty());
    rows::line(last.unwrap_or_default())
}
