use crate::{Approach, Look, Prompt, Quota, Tree, Worktree};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

macro_rules! ids {
    ($($name:ident)*) => {$(
        #[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[serde(transparent)]
        pub struct $name(pub i64);
    )*};
}
// Threads, turns, items and asks share one counter in the daemon, so of any two the larger id is the newer.
ids!(AccountId ProjectId ThreadId TurnId ItemId AskId);

/// Made by the client, once per message. The daemon takes the same one twice as one message, also after a restart. One
/// that was taken back does not go out any more: whoever sends it again hears `Gone`.
pub type RequestId = uuid::Uuid;

/// Milliseconds since the Unix epoch.
pub type Millis = i64;

/// An engine plus a home directory. Accounts are never deleted, so a turn can always name the one that ran it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Account {
    /// Counts from 1 and is never reused: clients draw the account's mark from it.
    pub id: AccountId,
    pub engine: String,
    /// What people call the engine's agent, as in "Message Claude".
    #[serde(default)]
    pub agent: String,
    /// It can go on with a conversation that another account of the agent had.
    #[serde(default)]
    pub shares: bool,
    /// `Call::SignIn` works. Other agents need a terminal for it.
    #[serde(default)]
    pub signs_in: bool,
    pub name: String,
    pub home: String,
    /// The home directory is still there.
    pub present: bool,
    /// Undecided until the person chooses. Older builds used every account they found.
    #[serde(default = "previously_used")]
    pub used: Option<bool>,
    /// The one that the agent uses by itself comes first.
    pub models: Vec<Model>,
    /// What the agent itself is set to.
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Defaults::is_empty")]
    pub defaults: Defaults,
    /// It hit a usage limit, which resets then.
    pub limited_until: Option<Millis>,
    /// `None` until it ran once. Empty when its vendor does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<Quota>,
    /// The one it works in when the person chose none.
    #[serde(default)]
    pub mode: Option<Mode>,
    /// The others that `Config::mode` can name.
    #[serde(default)]
    pub modes: Vec<ModeChoice>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Defaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub efforts: BTreeMap<String, String>,
}

impl Defaults {
    fn is_empty(&self) -> bool {
        self.model.is_none() && self.efforts.is_empty()
    }
}

/// What the agent may do.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Mode {
    /// In the words of its vendor, as in "bypass permissions".
    pub name: String,
    /// It acts without asking. The agent can refuse to run that way.
    pub full: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ModeChoice {
    /// The vendor's own.
    pub id: String,
    pub name: String,
    pub does: String,
}

fn previously_used() -> Option<bool> {
    Some(true)
}

impl Account {
    pub fn in_use(&self) -> bool {
        self.present && self.used == Some(true)
    }

    fn named(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn default_model_override(&self) -> Option<&str> {
        let id = self.defaults.model.as_deref()?;
        (self.models.is_empty() || self.named(id).is_some()).then_some(id)
    }

    pub fn default_model_id(&self) -> Option<&str> {
        self.default_model_override()
            .or(self.model.as_deref())
            .or_else(|| self.models.first().map(|m| m.id.as_str()))
    }

    pub fn default_effort_model_id<'a>(&'a self, chosen_model: Option<&'a str>) -> Option<&'a str> {
        chosen_model.or_else(|| self.default_model_id())
    }

    pub fn effective_model(&self, chosen: Option<&str>) -> Option<&Model> {
        if let Some(id) = chosen {
            return self.named(id);
        }
        self.defaults
            .model
            .as_deref()
            .and_then(|id| self.named(id))
            .or_else(|| self.model.as_deref().and_then(|id| self.named(id)))
            .or_else(|| self.models.first())
    }

    pub fn default_model_name(&self) -> Option<&str> {
        let id = self.default_model_id()?;
        Some(self.named(id).map_or(id, |m| m.name.as_str()))
    }

    pub fn default_effort_override(&self, chosen_model: Option<&str>) -> Option<&str> {
        let id = self.default_effort_model_id(chosen_model)?;
        let effort = self.defaults.efforts.get(id).map(String::as_str)?;
        if self.models.is_empty() {
            return Some(effort);
        }
        let model = self.named(id)?;
        model.efforts.iter().any(|e| e == effort).then_some(effort)
    }

    pub fn effective_default_effort(&self, chosen_model: Option<&str>) -> Option<&str> {
        if let Some(effort) = self.default_effort_override(chosen_model) {
            return Some(effort);
        }
        let model = self.effective_model(chosen_model)?;
        model
            .effort
            .as_ref()
            .or(self.effort.as_ref())
            .filter(|e| model.efforts.contains(e))
            .map(String::as_str)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub efforts: Vec<String>,
    /// The agent says them only once it runs on this model.
    #[serde(default)]
    pub efforts_later: bool,
    /// The one that it runs at when nobody chose. `None` when that is what the account is set to, or not known.
    #[serde(default)]
    pub effort: Option<String>,
    /// `Config::ultracode` does something on it.
    #[serde(default)]
    pub ultracode: bool,
}

/// What the next message of a thread runs with. `None` leaves the choice to the account.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Config {
    /// Bound to the thread. New conversations must opt in independently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub teleport: Option<Box<crate::machines::Teleport>>,
    pub account: AccountId,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Claude hands work to workflows of many agents without being asked, at any effort.
    #[serde(default)]
    pub ultracode: bool,
    /// One of `Account::modes`.
    #[serde(default)]
    pub mode: Option<Box<str>>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Project {
    pub id: ProjectId,
    pub path: String,
    pub name: String,
    /// What its newest thread runs with. `None` while it has no thread: the person still has to choose an account.
    pub config: Option<Config>,
    /// Whether its new threads start in a worktree. `None`: as `Shell::in_worktrees` says.
    pub in_worktree: Option<bool>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Thread {
    pub id: ThreadId,
    pub project: ProjectId,
    pub title: String,
    pub config: Config,
    pub state: State,
    /// When it entered `state`.
    pub since: Millis,
    /// The latest of: created, a message sent, a turn ended, it began to need the person.
    pub returned: Millis,
    /// Its last turn ended by itself and nobody has seen that yet.
    pub unseen: bool,
    /// `None` when it works in the folder of its project.
    pub worktree: Option<Worktree>,
    /// The worktree where its agent edited a file last, when that is not the one that holds the thread's own folder.
    pub elsewhere: Option<Tree>,
    /// When the person closed it. Nothing runs in it since.
    pub closed: Option<Millis>,
    /// When the person snoozed it. Its agent and shell go on, push notifications wait, and a new message or ask wakes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed: Option<Millis>,
    /// Newest highlights of what this thread has done, newest first.
    #[serde(default)]
    pub highlights: Vec<Highlight>,
    /// How many older highlights exist beyond `highlights`.
    #[serde(default)]
    pub highlights_more: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Suggestion>,
    /// The thread whose agent opened this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_by: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Approach::is_alone")]
    pub approach: Approach,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub turn: TurnId,
    pub text: String,
}

/// A command or a skill of the agent.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SlashCommand {
    /// The text to insert, including its prefix (`/` or `$`).
    pub name: String,
    pub description: String,
    pub aliases: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct QuickReply {
    pub norm: String,
    pub text: String,
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuickReplyAction {
    Pin,
    Unpin,
    Hide,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Highlight {
    pub at: Millis,
    pub text: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Approval,
    Question,
    Working,
    /// No turn runs, the last one did not fail, and something the agent started still runs.
    Background,
    /// The last turn ended at a usage limit.
    Limited {
        until: Option<Millis>,
    },
    Failed,
    Idle,
}

impl Thread {
    pub fn is_open(&self) -> bool {
        self.closed.is_none() && self.snoozed.is_none()
    }

    pub fn needs_you(&self) -> bool {
        matches!(self.state, State::Approval | State::Question)
    }

    /// Sort ascending: open threads first (what needs the person first, then the latest to come back), then snoozed
    /// (the last one first), and at the end those that were closed (the last one first).
    pub fn order(&self) -> impl Ord + use<> {
        let (bucket, tucked) = if let Some(at) = self.closed {
            (2u8, Some(Reverse(at)))
        } else if let Some(at) = self.snoozed {
            (1u8, Some(Reverse(at)))
        } else {
            (0u8, None)
        };
        (
            bucket,
            tucked,
            !self.needs_you(),
            Reverse(self.returned),
            Reverse(self.id),
        )
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Turn {
    pub id: TurnId,
    /// The account that ran it, which may not be the one the thread has now. `None` if it is from a session that was
    /// continued here: nobody knows who ran that.
    pub account: Option<AccountId>,
    /// The agent began it by itself, for example because something in the background finished.
    pub by_agent: bool,
    pub at: Millis,
    /// `None` while it runs.
    pub end: Option<End>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct End {
    pub at: Millis,
    pub outcome: Outcome,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    /// By the person.
    Stopped,
    Failed(Failure),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// There is no agent program at `path`.
    NoProgram { path: String },
    /// The folder the thread works in is gone.
    NoFolder { path: String },
    /// `command` signs in from a terminal.
    SignedOut { command: String },
    /// `name` as in "5-hour limit".
    Limit { name: String, until: Option<Millis> },
    /// This account cannot open the conversation. The one that had it last can.
    NoSession,
    /// The conversation is gone. The next message begins a new one.
    SessionLost,
    /// The process ended by itself. `error` is the end of what it wrote to stderr.
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
        error: String,
    },
    /// The daemon went down while the turn ran.
    DaemonStopped,
    /// In the agent's own words.
    Agent { message: String },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Item {
    pub id: ItemId,
    /// `None` for what happened between turns.
    pub turn: Option<TurnId>,
    pub at: Millis,
    pub ended: Option<Millis>,
    pub status: Status,
    pub content: Content,
    /// Fetched with `Call::Body`, in reading order.
    pub parts: Vec<Part>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Done,
    Failed,
    /// Ended before its end: a stop, a crash.
    Stopped,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    User(Prompt),
    /// Markdown.
    Text(String),
    Thinking(String),
    Tool(Tool),
    Notice(Notice),
}

/// One call as a row. The engine writes the words, so every client shows the same ones.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Tool {
    /// The agent's name for it, such as `Bash` or `mcp__github__search`.
    pub name: String,
    pub kind: ToolKind,
    /// What it does, such as "Run the retry tests" or "Edit importer.rs".
    pub label: String,
    /// On what: a command, a folder, a pattern.
    pub detail: String,
    /// What came of it, such as "exit 1" or "220 lines".
    pub note: String,
    pub changed: Option<Changed>,
    /// Of a subagent that is an agent of its own, which a command started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside: Option<Outside>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Outside {
    /// As `Account::engine`.
    pub engine: String,
    /// `None` when it is none of the accounts here.
    pub account: Option<AccountId>,
    /// When this subagent is another Battlecruiser thread (`Thread::opened_by`), its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadId>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Command,
    Read,
    /// Also creates and rewrites files.
    Edit,
    Search,
    Fetch,
    /// A subagent. The first part is what it was asked, and the last one its report, or why it failed.
    Agent,
    Question,
    Other,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changed {
    pub added: u32,
    pub removed: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Part {
    pub format: Format,
    /// How much there was before what the daemon keeps. Of an output that it read from `file` it keeps the end, and of
    /// anything else the start.
    #[serde(default)]
    pub before: u64,
    /// How much the daemon keeps.
    pub bytes: u64,
    /// How much there was. More than `before` and `bytes`: the rest was cut, and the client says so.
    pub total: u64,
    /// Where the agent left the whole of it, or still writes it.
    pub file: Option<String>,
    /// Then the part is this picture, and its text is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Look>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// A command line, as typed.
    Command,
    /// What a program printed. The end matters most.
    Output,
    /// A piece of a file whose first line has this number.
    Source {
        from: u32,
    },
    /// Hunks of a unified diff, `@@` lines included.
    Diff,
    Markdown,
    /// Anything else in a monospaced font.
    Plain,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    /// The agent replaced the conversation so far with a summary. Sizes in tokens.
    Compacted {
        before: Option<u64>,
        after: Option<u64>,
    },
    /// From here on another account answers.
    Switched { from: AccountId, to: AccountId },
    /// In the words of the agent, or of the daemon about it.
    Said { warning: bool, text: String },
}

/// The daemon reserves the session before retiring the native process.
/// A new PTY gets a fresh id so delayed keystrokes cannot reach its successor.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interactive {
    pub instance: RequestId,
    pub ready: bool,
    #[serde(default)]
    pub detached: bool,
    #[serde(default)]
    pub recorded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<crate::terminal::PromptKind>,
}

/// What goes on in a thread besides its transcript.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Live {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive: Option<Interactive>,
    /// The permission mode the running agent reported for this thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    pub activity: Activity,
    /// Messages the agent has not read, oldest first. One it reads turns into an item.
    pub pending: Vec<Pending>,
    pub asks: Vec<OpenAsk>,
    /// What the agent left running, in its own words.
    pub background: Vec<String>,
    /// For each agent that has a conversation here, the account that had it last.
    #[serde(default)]
    pub sessions: Vec<AccountId>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    #[default]
    Resting,
    /// A turn is open and its process has said nothing yet.
    Starting,
    Working,
    Compacting,
    /// The vendor's service did not answer. The next attempt starts at `at`.
    Retrying {
        attempt: u32,
        of: u32,
        at: Millis,
        why: String,
    },
    Stopping {
        since: Millis,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Pending {
    pub request: RequestId,
    pub prompt: Prompt,
    pub state: PendingState,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PendingState {
    /// The agent will read it.
    Waiting,
    /// It was not read and will not be sent again. It stays until the person takes it back.
    NotSent,
    /// The daemon went down before the agent confirmed it.
    Unsure,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct OpenAsk {
    pub id: AskId,
    pub ask: Ask,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// Takes `Answer::Choices` or `Answer::Deny`.
    Questions(Vec<Question>),
    /// Takes `Answer::Allow` or `Answer::Deny`.
    Approval {
        /// As in "Run a command".
        title: String,
        /// The command itself, or what the call was given.
        subject: String,
        reason: String,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Question {
    pub header: String,
    pub text: String,
    /// More than one choice may be picked.
    pub multi: bool,
    /// No answer in other words is taken.
    #[serde(default)]
    pub choices_only: bool,
    pub choices: Vec<Choice>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Choice {
    pub label: String,
    pub text: String,
    pub preview: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// One entry per question: the labels picked, or the person's own words.
    Choices(Vec<Vec<String>>),
    Allow,
    Deny,
}
