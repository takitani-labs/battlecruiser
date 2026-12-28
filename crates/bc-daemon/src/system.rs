//! What every system has its own way for. Each of the two modules has the same names in it.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;

use std::path::PathBuf;

pub struct Mount {
    pub path: PathBuf,
    /// Over a network, or by a program. A look into it takes for ever when that is gone.
    pub far: bool,
}
