//! Tells whether somebody is at this computer.

#[cfg(target_os = "linux")]
#[path = "away/linux.rs"]
mod lookout;
#[cfg(not(target_os = "linux"))]
#[path = "away/looks.rs"]
mod lookout;

use bc_proto::Millis;
use smol::channel::{Receiver, unbounded};

const IDLE_MS: Millis = 2 * 60 * 1000;

/// Starts a background thread that sends `None` when somebody is at the computer and `Some(since)` after two minutes
/// without input. Closes when the system does not tell.
pub fn watch() -> Receiver<Option<Millis>> {
    let (tx, rx) = unbounded();
    let _ = std::thread::Builder::new()
        .name("away".into())
        .spawn(move || lookout::run(tx));
    rx
}
