use crate::{AccountId, Millis, ProjectId, ThreadId};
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

/// Settings for syncing X bookmarks, capturing full page content, mirroring to projects and triaging links.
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
    /// Fetch and save full page content (extracted Markdown + raw HTML snapshot) for links and linked URLs in tweets.
    pub save_content: bool,
    /// Mirror links assigned to a project into `<project>/.battlecruiser/links.md` (git-excluded locally).
    pub mirror_to_project: bool,
    /// Optional Battlecruiser subscription account used to summarize, suggest projects and flag noise (no API key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triage_account: Option<AccountId>,
    /// Optional model override for the triage account; empty uses the account default.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub triage_model: String,
    /// Run the triage agent automatically on new links once enriched (when `triage_account` is set).
    pub triage_auto: bool,
}

impl Default for LinkSyncConfig {
    fn default() -> Self {
        Self {
            source: LinkSyncSource::Browser,
            command: String::new(),
            interval_minutes: 0,
            max_items: DEFAULT_LINK_SYNC_MAX_ITEMS,
            save_content: false,
            mirror_to_project: false,
            triage_account: None,
            triage_model: String::new(),
            triage_auto: true,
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
            .field("save_content", &self.save_content)
            .field("mirror_to_project", &self.mirror_to_project)
            .field("triage_account", &self.triage_account)
            .field("triage_model", &self.triage_model)
            .field("triage_auto", &self.triage_auto)
            .finish()
    }
}

/// Live status of bookmark synchronization and link triage.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
#[serde(default)]
pub struct LinkSyncStatus {
    pub syncing: bool,
    pub last_at: Option<Millis>,
    pub last_added: u32,
    pub last_error: Option<String>,
    pub triaging: u32,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default)]
    pub noise: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub noise_reason: String,
    #[serde(default)]
    pub content_saved: bool,
    #[serde(default)]
    pub triaged: bool,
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
