//! What a program printed into a file, whose path its agent gave.

mod follow;
mod held;
#[cfg(test)]
mod tests;

pub use follow::Outputs;
pub use held::Left;

use bc_engine::{plain_output, rows, without_end};
use rustix::fs::OFlags;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

/// The daemon keeps no more of any part, and reads no more of a file at once.
pub const PART: usize = 256 * 1024;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tail {
    /// How much of the file is above `text`.
    pub before: u64,
    pub text: String,
    /// Nobody else finds the file any more.
    pub gone: bool,
}

/// `None`: there is no such file, or it is no plain one.
fn open(path: &Path) -> Option<File> {
    // Whoever writes to a pipe goes on when it is opened, so it must not be, not even to look at what it is.
    if !path.is_absolute() || !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let flags = OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::NOCTTY;
    let flags = flags.bits().cast_signed();
    let file = File::options().read(true).custom_flags(flags).open(path);
    let file = file.ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// The end of a file, as somebody would read it on a terminal. It starts at `from` as long as a part can hold all after
/// that, and otherwise so that it has about `room` bytes.
fn tail(mut file: &File, room: usize, from: Option<u64>) -> Option<Tail> {
    let len = file.metadata().ok()?.len();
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
    // One byte for one byte that is no text, so that this gets no longer than a part.
    let text = String::from_utf8_lossy(&bytes).replace(char::REPLACEMENT_CHARACTER, "?");
    let text = without_end(&plain_output(&text)).into();
    Some(Tail {
        before,
        text,
        gone: false,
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
