//! What every system has its own way for. Both modules have the same names in them.

#[cfg_attr(unix, path = "system/unix.rs")]
#[cfg_attr(windows, path = "system/windows.rs")]
mod own;

pub use own::*;
