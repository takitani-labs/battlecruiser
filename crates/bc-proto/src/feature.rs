use serde::{Deserialize, Serialize};

/// A built-in part of the app that the person can turn off. A new one raises `PROTO`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Subagents,
    Background,
    Terminal,
    Changes,
    File,
    /// A click on a page opens it in the browser. Without it the File tab shows its source.
    HtmlInBrowser,
    /// The list of all pictures of a thread. Without it they still show in the conversation and open large.
    Pictures,
    Prompts,
    Continue,
    Worktree,
    Machines,
    /// The agent of a thread can open other threads and talk to their agents.
    Agents,
    /// The threads on a phone.
    Phone,
    /// Speaking instead of typing.
    Dictation,
    /// Translating prompts after dictation, on demand, or on send.
    Translate,
    /// Pages of Chrome in a message. Without it the marks of saved pages still count.
    BrowserTabs,
    /// Tabs of private and guest windows stay out of the list. The only one that shows more when it is off.
    HidePrivateTabs,
    /// Synced inbox of saved tweets and links in the sidebar and on the phone.
    Links,
    /// Gives a thread a short title from its conversation, using the thread's account.
    AutoName,
    /// Keeps a timeline of what a thread has done, shown on hover in the sidebar, using the thread's account.
    Highlights,
    QuickReplies,
    NextPrompt,
    /// After a daemon went down, asks which of the agents that worked go on.
    Resume,
    Releases,
}

impl Feature {
    /// In the order of the settings.
    pub const ALL: &[Self] = &[
        Self::Subagents,
        Self::Background,
        Self::Terminal,
        Self::Changes,
        Self::File,
        Self::HtmlInBrowser,
        Self::Pictures,
        Self::Prompts,
        Self::Continue,
        Self::Worktree,
        Self::Machines,
        Self::Agents,
        Self::Phone,
        Self::Dictation,
        Self::Translate,
        Self::BrowserTabs,
        Self::HidePrivateTabs,
        Self::Links,
        Self::AutoName,
        Self::Highlights,
        Self::QuickReplies,
        Self::NextPrompt,
        Self::Resume,
        Self::Releases,
    ];
}
