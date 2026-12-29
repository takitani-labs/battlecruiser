//! What the system tells about the programs that run. The module of each system has the same names in it.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::path::Path;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

/// As `text`. `None` when that would be another path.
pub fn whole_text(path: &Path) -> Option<String> {
    path.to_str().map(|_| text(path))
}
