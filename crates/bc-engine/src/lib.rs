//! What the daemon knows about a vendor. Nothing here names one, and nothing here runs one: an engine says how to
//! start a session and translates its lines, and the daemon owns the process.

pub mod database;
mod json;
mod launch;
mod line;
mod output;
mod outside;
pub mod pairs;
mod parallel;
pub mod rows;
pub mod system;
pub mod told;
pub use json::*;
pub use launch::*;
pub use line::frame;
pub use output::{plain_output, without_end};
pub use outside::{Program, Reader, entries, millis, small_json, written};
pub use parallel::in_parallel;
pub use system::sign_in;

use bc_proto::{
    Answer, Ask, Content, Failure, Format, Look, Millis, Mode, ModeChoice, Model, Original,
    Outcome, Quota, RequestId, SlashCommand, Sort, Status,
};
use rows::Paths;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub trait Engine: Send + Sync {
    /// Stored with accounts and threads, so it never changes.
    fn name(&self) -> &'static str;

    /// What people call the agent, as in "Message Claude".
    fn title(&self) -> &'static str;

    /// Whether an account can go on with a conversation that another account of this agent had.
    fn shares(&self) -> bool;

    /// What it starts the agent with. `Event::Mode` says what came of it, where the agent tells.
    fn mode(&self) -> Mode;

    /// The others that the person can choose.
    fn modes(&self) -> Vec<ModeChoice> {
        vec![]
    }

    /// The accounts under this person's home directory, in the order to show them. No file is opened.
    fn accounts(&self, person: &Path) -> Vec<Found>;

    /// The model and effort set in a chosen account.
    fn settings(&self, _home: &Path) -> (Option<String>, Option<String>) {
        (None, None)
    }

    /// The models of a chosen account, until the agent sends its own list.
    fn models(&self, _home: &Path) -> Vec<Model> {
        vec![]
    }

    /// The conversations in these homes that a thread can go on with. None if this engine cannot list them. Only reads.
    fn past(&self, _homes: &[PathBuf]) -> Option<Listing> {
        None
    }

    /// Whether a thread continues a copy of the picked session.
    fn copies(&self) -> bool {
        true
    }

    /// Whether a past session can be continued in another folder when its original folder is gone.
    fn relocates(&self) -> bool {
        false
    }

    /// One of those from its beginning, as the agent would have told it, and that it goes on somewhere else now. In the end
    /// nothing runs or is open. Nothing at all if nobody said anything. `folder` overrides the process directory when the
    /// session's own folder is gone.
    fn tell(
        &self,
        _homes: &[PathBuf],
        _env: &[(OsString, OsString)],
        _id: &str,
        _folder: Option<&Path>,
    ) -> io::Result<Option<(Past, Telling)>> {
        Ok(None)
    }

    /// The arguments that make its program sign in to an account, if that happens in the browser and needs no terminal.
    fn sign_in(&self) -> Option<Vec<&'static str>> {
        None
    }

    /// The home of the account, if this program is this agent and a command gave it something to do. No file is opened.
    fn outside(&self, _program: &Program) -> Option<PathBuf> {
        None
    }

    /// The file in which such a program writes down what it does, once there is one. It is in one of these homes. Only
    /// reads.
    fn session_of(&self, _program: &Program, _homes: &[PathBuf]) -> Option<PathBuf> {
        None
    }

    /// Reads such a file from its beginning. `None` when this engine can't read them.
    fn reader(&self, _paths: Paths) -> Option<Box<dyn Reader>> {
        None
    }

    /// The one that `Reader::save` was called on, maybe in an older build.
    fn read_on(&self, _saved: Value) -> Option<Box<dyn Reader>> {
        None
    }

    /// How to start or resume a session, and the translator for it.
    fn session(&self, spec: Spec) -> Result<Session, Failure>;

    /// A short, tool-free, ephemeral session on the same account for auto-naming and highlights.
    /// `None` if this engine does not support one.
    fn brief(&self, _spec: BriefSpec) -> Result<Option<Session>, Failure> {
        Ok(None)
    }

    /// How to ask the agent what a message in this folder can begin with after a `/`. It costs no turn. `None` if this
    /// engine cannot ask.
    fn commands(&self, _spec: BriefSpec) -> Result<Option<Question>, Failure> {
        Ok(None)
    }

    /// The translator that `Protocol::save` was called on, maybe in an older build.
    fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>>;
}

pub struct Found {
    pub name: String,
    pub home: PathBuf,
}

/// A conversation that somebody had with the agent somewhere else.
#[derive(Debug, Clone, PartialEq)]
pub struct Past {
    /// For `Spec::copy_of`.
    pub id: String,
    /// Empty if nothing in it can be one.
    pub title: String,
    pub folder: Option<PathBuf>,
    /// When it was last written to.
    pub last: Millis,
    /// On disk. Zero if unknown or, for OpenCode, until the session is picked.
    pub bytes: u64,
    /// Somebody wrote in it, and not only a program.
    pub person: bool,
    /// An agent has it open now.
    pub running: bool,
    /// The home directories of the accounts that can go on with it.
    pub homes: Vec<PathBuf>,
    /// Git commit hash recorded in the session, if the agent keeps one.
    pub git_commit: Option<String>,
    /// Git remote origin URL recorded in the session, if the agent keeps one.
    pub git_origin: Option<String>,
    /// Path to a session file on disk, used to match referenced files if the folder is gone.
    pub file: Option<PathBuf>,
}

#[derive(Default)]
pub struct Listing {
    pub sessions: Vec<Past>,
    pub errors: Vec<String>,
}

impl Listing {
    pub fn failed(&mut self, path: &Path, error: impl std::fmt::Display) {
        self.errors.push(format!("{}: {error}", path.display()));
    }

    pub fn entries(&mut self, folder: &Path) -> Vec<PathBuf> {
        match std::fs::read_dir(folder) {
            Ok(entries) => entries
                .filter_map(|entry| match entry {
                    Ok(entry) => Some(entry.path()),
                    Err(error) => {
                        self.failed(folder, error);
                        None
                    }
                })
                .collect(),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    self.failed(folder, error);
                }
                vec![]
            }
        }
    }
}

pub enum Telling {
    File(Told),
    Agent(Launch, Box<dyn Teller>),
}

/// A single reading of a session, with no prompt.
pub trait Teller: Send {
    fn open(&mut self) -> Vec<String>;
    fn line(&mut self, line: &[u8], now: Millis) -> io::Result<Batch>;
}

#[derive(Default)]
pub struct Batch {
    pub lines: Vec<String>,
    /// A time of zero is unknown.
    pub events: Vec<(Millis, Event)>,
    pub done: bool,
}

/// What happened, and when. An error is the end of it.
pub type Told = Box<dyn Iterator<Item = io::Result<(Millis, Event)>> + Send>;

/// No `Debug` here or on `Launch`: the environment can hold tokens.
pub struct Spec {
    /// The account's home directory.
    pub home: PathBuf,
    pub cwd: PathBuf,
    /// What `Event::Session` last said. `None` begins a new conversation.
    pub resume: Option<String>,
    /// The past conversation from which `resume` has to go on in a copy. The two are the same as long as there is none, and
    /// if they are not, the copy may be unfinished.
    pub copy_of: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub ultracode: bool,
    /// The id of one of `Engine::modes`. `None` is full access.
    pub mode: Option<String>,
    /// The first of the account's models, for an agent that has no other way back to its default.
    pub first_model: Option<String>,
    /// What the model runs at by itself, for the same reason.
    pub own_effort: Option<String>,
    /// The daemon's own environment, to build the agent's from.
    pub env: Vec<(OsString, OsString)>,
}

/// No `Debug` here: the environment can hold tokens.
pub struct BriefSpec {
    /// The account's home directory.
    pub home: PathBuf,
    /// For a brief an empty folder owned by the daemon, so project files are not loaded.
    pub cwd: PathBuf,
    /// The thread's model, when the engine has no dedicated fast model of its own.
    pub model: Option<String>,
    /// The daemon's own environment, to build the agent's from.
    pub env: Vec<(OsString, OsString)>,
}

pub type Answering = Box<dyn FnMut(&[u8]) -> Lookup + Send>;

#[derive(Debug, PartialEq)]
pub enum Lookup {
    Ignore,
    Send(Vec<String>),
    /// The agent may send a list after this reply, but need not.
    Optional,
    Ready(Vec<SlashCommand>),
    Failed,
}

/// One thing to ask a process that does nothing else.
pub struct Question {
    pub launch: Launch,
    /// For its stdin, without the line end.
    pub ask: String,
    /// Gets each line of its stdout until one is the answer.
    pub answer: Answering,
}

pub struct Session {
    pub launch: Launch,
    pub protocol: Box<dyn Protocol>,
}

pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// All of it. The agent inherits nothing else.
    pub env: Vec<(OsString, OsString)>,
}

/// The life of one process as a plain state machine: lines and commands in, lines and events out.
/// No tasks, no clock and no I/O, so a recorded session is its whole test.
pub trait Protocol: Send {
    /// The process is up and has said nothing yet.
    fn open(&mut self, cx: &mut Cx);
    /// One line of its stdout, without the line end. It can be anything.
    fn line(&mut self, line: &[u8], cx: &mut Cx);
    fn command(&mut self, command: Command, cx: &mut Cx);
    /// All of its state, for `Engine::restore` in the daemon that takes over the process.
    fn save(&self) -> serde_json::Result<Value>;
}

/// For an agent that names its modes as in "bypassPermissions". In the mode `full` it acts without asking.
pub fn mode_in_words(id: &str, full: &str) -> Mode {
    let mut name = String::new();
    for c in id.chars() {
        if c.is_uppercase() {
            name.push(' ');
        }
        name.extend(c.to_lowercase());
    }
    let full = id == full;
    Mode { name, full }
}

#[derive(Default)]
pub struct Cx {
    /// For the agent's stdin, without line ends.
    pub lines: Vec<String>,
    pub events: Vec<Event>,
}

impl Cx {
    /// Something was in the way, for example a new attempt after an error, and is not any more.
    pub fn working(&mut self, paused: &mut bool) {
        if std::mem::take(paused) {
            self.events.push(Event::Working);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Begins a turn, or joins the running one. Ends in `Event::Read` or `Event::Unread`.
    Message {
        request: RequestId,
        /// Session hint or earlier exchanges, in a separate text block before the new message.
        history: Option<String>,
        text: String,
        /// In the person's order. The agent gets them before the text.
        pictures: Vec<Image>,
    },
    /// `Event::Unread` follows if the agent had not read it.
    TakeBack(RequestId),
    /// End the turn and forget every message that was not read. Harmless when no turn is open.
    Interrupt,
    Answer {
        ask: String,
        answer: Answer,
    },
}

/// A whole picture file, as the vendors' protocols take one.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
    pub media_type: &'static str,
    pub base64: String,
}

/// An item as the protocol numbers it. Good for the life of the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Key(pub u64);

impl Key {
    /// The one after `last`, which it becomes.
    pub fn after(last: &mut u64) -> Self {
        *last = last.saturating_add(1);
        Self(*last)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Commands(Vec<SlashCommand>),
    Models(Vec<Model>),
    /// What it knows now about one of them.
    Model(Model),
    /// The agent's own id for the conversation, for `Spec::resume`. It can change at any turn.
    Session(String),
    Mode(Mode),
    /// A window that it leaves out is as it was.
    Quota(Quota),

    TurnStarted {
        by_agent: bool,
    },
    /// Also when the session failed before any turn began.
    TurnEnded(Outcome),
    Read(RequestId),
    /// It was not read and will not be.
    Unread(RequestId),

    /// The whole state of an item: the first one creates it, later ones replace it.
    Item {
        key: Key,
        /// The subagent call it happened in. That call came first. Read only when the key is new.
        parent: Option<Key>,
        status: Status,
        content: Content,
        /// `None` keeps the parts it has. Not read while a `Text` or `Thinking` runs.
        parts: Option<Vec<NewPart>>,
    },
    /// More text for a running `Text` or `Thinking`.
    Append {
        key: Key,
        text: String,
    },
    /// The agent gave up on it, and on everything in it.
    Removed(Key),
    /// How far a subagent is, when the agent only counts its calls and does not send them as items.
    Progress {
        key: Key,
        calls: u32,
        /// What it does now, or did last.
        line: String,
    },

    /// Open until `Command::Answer`, `AskWithdrawn` or the end of the process.
    Asked {
        ask: String,
        what: Ask,
    },
    AskWithdrawn(String),

    /// The agent goes on without waiting for this call. It is no subagent, and its end comes as an `Item`.
    LeftRunning {
        key: Key,
        sort: Sort,
    },
    /// The item `key` is an agent of its own, which the command `call` started. It stands for the call among what was left
    /// running. No engine says it: the daemon finds out.
    Outside {
        key: Key,
        call: Key,
        /// Of its account.
        home: PathBuf,
    },
    /// Everything that runs on after the turn, in the agent's own words. The process must not be stopped for being
    /// idle while there is any.
    Background(Vec<String>),

    Working,
    Compacting,
    Retrying {
        attempt: u32,
        of: u32,
        after: Duration,
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewPart {
    pub format: Format,
    pub text: String,
    /// How long it was before the agent itself cut it.
    pub total: Option<u64>,
    /// Where the agent left the whole of it, or its program still writes it. Whoever looks at an `Output` while the call
    /// runs reads it from there. At the end the daemon does, and keeps that if it is more than `text`. An agent that
    /// deletes the file names none at the end, and gives an `Output` without a text when it says nothing of it.
    pub file: Option<String>,
    /// Then the part is this picture, and its text is empty.
    #[serde(default)]
    pub picture: Option<NewPicture>,
}

/// A picture that came with the result of a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NewPicture {
    /// The agent sent it. Nothing in here was checked.
    Sent {
        base64: String,
        media_type: String,
        /// Its path or its name.
        file: Option<String>,
        original: Option<Original>,
    },
    /// The agent only said where it is. The daemon reads that file, once.
    Named(PathBuf),
    /// What the daemon makes of the other two before anything else sees the event. No engine says it.
    Kept(Look),
}
