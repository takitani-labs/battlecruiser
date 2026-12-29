//! The program that a person types into, and the terminal around it. The module of each system has the same names in it.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

use bc_proto::{CallError, ErrorCode};
use std::io;
use std::path::Path;
use std::time::Duration;

/// What a program gets to do its part.
pub const GRACE: Duration = Duration::from_secs(2);

#[cfg(test)]
#[cfg(unix)]
thread_local!(pub static PASSES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });

fn enter(cwd: &Path) -> Result<(), CallError> {
    // The dot asks for the right to enter it too.
    let Err(error) = cwd.join(".").metadata() else {
        return Ok(());
    };
    let (code, why) = match error.kind() {
        io::ErrorKind::PermissionDenied => (ErrorCode::Denied, "can't be opened"),
        _ => (ErrorCode::NotFound, "is gone"),
    };
    let message = format!("The folder {} {why}.", cwd.display());
    Err(CallError { code, message })
}

fn not_started(program: &Path, error: &io::Error) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: format!("Could not start {}: {error}.", program.display()),
    }
}
