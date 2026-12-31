//! The window. It keeps nothing that the daemon could not give it again.

pub mod assets;
pub mod away;
pub mod bench;
pub mod builds;
pub mod clipboard;
#[cfg(test)]
mod clock;
mod code;
mod conflicts;
mod features;
mod format;
mod keys;
pub mod link;
pub mod login;
mod marks;
mod names;
pub mod output;
mod pane;
mod panel;
mod picker;
mod picture;
mod place;
mod previews;
mod rank;
pub mod shell;
pub mod shortcuts;
mod shots;
pub mod store;
mod subagent;
pub mod system;
pub mod theme;
mod transcript;
mod widgets;

pub use keys::bind as bind_keys;
