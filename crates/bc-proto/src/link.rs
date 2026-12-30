use crate::{Millis, ThreadId};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Identifier of a saved link in the daemon's SQLite database.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(transparent)]
pub struct LinkId(pub i64);

impl fmt::Display for LinkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Where a saved link came from.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum LinkSource {
    Phone,
    Bookmarks,
    #[default]
    Manual,
}

/// How X bookmarks are synchronized into the links inbox.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum LinkSyncSource {
    /// Reads `x.com/i/bookmarks` via Chrome remote debugging (default).
    #[default]
    Browser,
    /// Runs a shell command that prints JSON lines (or plain URLs) to stdout.
    Command,
}

pub const DEFAULT_LINK_SYNC_MAX_ITEMS: u32 = 50;

/// Settings for syncing X bookmarks or external link feeds into the inbox.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct LinkSyncConfig {
    pub source: LinkSyncSource,
    /// Shell command used when `source` is `Command`.
    pub command: String,
    /// Background sync interval in minutes. Zero disables background polling (manual sync only).
    pub interval_minutes: u32,
    /// Maximum bookmarks to collect per Chrome sync pass.
    pub max_items: u32,
}

impl Default for LinkSyncConfig {
    fn default() -> Self {
        Self {
            source: LinkSyncSource::Browser,
            command: String::new(),
            interval_minutes: 0,
            max_items: DEFAULT_LINK_SYNC_MAX_ITEMS,
        }
    }
}

impl LinkSyncConfig {
    pub fn effective_max_items(&self) -> u32 {
        if self.max_items == 0 {
            DEFAULT_LINK_SYNC_MAX_ITEMS
        } else {
            self.max_items.min(500)
        }
    }
}

impl fmt::Debug for LinkSyncConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkSyncConfig")
            .field("source", &self.source)
            .field(
                "command",
                &if self.command.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("interval_minutes", &self.interval_minutes)
            .field("max_items", &self.max_items)
            .finish()
    }
}

/// Live status of bookmark synchronization.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
#[serde(default)]
pub struct LinkSyncStatus {
    pub syncing: bool,
    pub last_at: Option<Millis>,
    pub last_added: u32,
    pub last_error: Option<String>,
}

/// A saved tweet or web link in the inbox.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SavedLink {
    pub id: LinkId,
    pub url: String,
    pub canonical: String,
    pub source: LinkSource,
    pub title: String,
    pub author: String,
    pub body: String,
    #[serde(default)]
    pub expanded_urls: Vec<String>,
    pub note: String,
    pub archived: bool,
    pub enriched: bool,
    pub created_at: Millis,
    pub updated_at: Millis,
    #[serde(default)]
    pub used_in: Vec<ThreadId>,
}

impl SavedLink {
    /// Best short title for display and `[Link #N ...]` marks.
    pub fn display_title(&self) -> String {
        let title = self.title.trim();
        if !title.is_empty() {
            return title.to_owned();
        }
        let author = self.author.trim();
        let body = self.body.trim();
        if !author.is_empty() && !body.is_empty() {
            return format!("{author}: {body}");
        }
        if !body.is_empty() {
            return body.to_owned();
        }
        if !author.is_empty() {
            return author.to_owned();
        }
        crate::tab_title("", &self.url)
    }
}
