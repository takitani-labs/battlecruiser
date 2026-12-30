//! Synced inbox of saved links and tweets: canonical URLs, Markdown storage, metadata lookup,
//! bookmark sync (Chrome CDP or shell command) and the `battlecruiserd links` CLI.

pub mod cli;
pub mod enrich;
pub mod files;
pub mod sync;
pub mod url;
