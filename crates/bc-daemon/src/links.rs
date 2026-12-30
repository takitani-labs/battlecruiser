//! Synced inbox of saved links and tweets: canonical URLs, Markdown/HTML storage, metadata lookup,
//! bookmark sync (Chrome CDP or shell command), project Markdown mirror, triage and CLI.

pub mod cli;
pub mod enrich;
pub mod files;
pub mod mirror;
pub mod sync;
pub mod triage;
pub mod url;
