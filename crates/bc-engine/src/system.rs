//! What the system tells about the programs that run. Each of the two modules has the same names in it.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;

/// The number of the person that this process runs for.
pub fn uid() -> u32 {
    unsafe { libc::geteuid() }
}
