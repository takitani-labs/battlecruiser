//! What every system has its own way for. The module of each of them has the same names in it.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

use ring::rand::{SecureRandom as _, SystemRandom};
use std::io;
use std::path::PathBuf;

pub struct Mount {
    pub path: PathBuf,
    /// Over a network, or by a program. A look into it takes for ever when that is gone.
    pub far: bool,
}

/// Bytes that nobody can guess.
pub fn random(bytes: &mut [u8]) -> io::Result<()> {
    let filled = SystemRandom::new().fill(bytes);
    filled.map_err(|_| io::Error::other("The system has no random numbers"))
}

/// Of the errors of a program, the last ones say why it failed.
fn keep_end(said: &mut Vec<u8>, more: &[u8]) {
    said.extend_from_slice(more);
    said.drain(..said.len().saturating_sub(8192));
}
