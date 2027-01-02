use crate::*;
use serde::{Deserialize, Serialize};

/// A separate block before the first prompt of a new agent session.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct AgentHint {
    pub enabled: bool,
    pub text: String,
}

pub const DEFAULT_AGENT_HINT: &str =
    r#"To message other Battlecruiser threads, run "$BATTLECRUISERD" agents for instructions."#;

impl Default for AgentHint {
    fn default() -> Self {
        Self {
            enabled: true,
            text: DEFAULT_AGENT_HINT.into(),
        }
    }
}

/// What default to change on an account. `None` returns it to the agent's own.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DefaultChoice {
    Model(Option<String>),
    Effort {
        model: String,
        effort: Option<String>,
    },
}

impl DefaultChoice {
    /// Returns whether the account changed. A reset also works after a model disappears.
    pub fn apply(&self, account: &mut Account) -> Result<bool, CallError> {
        let check = |id: &str, effort: Option<&String>| {
            if id.trim().is_empty() || effort.is_some_and(|e| e.trim().is_empty()) {
                return Err(CallError {
                    code: ErrorCode::Internal,
                    message: "Model and effort cannot be blank.".into(),
                });
            }
            if !account.models.is_empty() {
                let Some(model) = account.models.iter().find(|m| m.id == id) else {
                    return Err(CallError {
                        code: ErrorCode::NotFound,
                        message: "This account has no such model.".into(),
                    });
                };
                if effort.is_some_and(|e| !model.efforts.contains(e)) {
                    return Err(CallError {
                        code: ErrorCode::NotFound,
                        message: "This model has no such effort.".into(),
                    });
                }
            }
            Ok(())
        };
        let defaults = &mut account.defaults;
        match self {
            Self::Model(model) => {
                if let Some(id) = model {
                    check(id, None)?;
                }
                let changed = defaults.model != *model;
                defaults.model.clone_from(model);
                Ok(changed)
            }
            Self::Effort {
                model,
                effort: Some(effort),
            } => {
                check(model, Some(effort))?;
                let old = defaults.efforts.insert(model.clone(), effort.clone());
                Ok(old.as_ref() != Some(effort))
            }
            Self::Effort {
                model,
                effort: None,
            } => {
                if model.trim().is_empty() {
                    return Err(CallError {
                        code: ErrorCode::Internal,
                        message: "Model cannot be blank.".into(),
                    });
                }
                Ok(defaults.efforts.remove(model).is_some())
            }
        }
    }
}

/// All subscribed clients, including the caller, receive the changes a call makes before its reply. Only a draft is not
/// repeated to the client that changed it.
/// Every call gets exactly one `Reply`. The comment names the one a successful call gets.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Call {
    /// `Shell`, then every change to an account, a project, a thread or a draft, until the socket closes.
    Watch,
    /// `Done`. The choice holds across restarts. Turning off the terminal ends the open shells.
    /// That needs `stop`: without it the answer is `Busy`, and the message says how many there are. Not for a phone.
    Switch {
        feature: Feature,
        on: bool,
        stop: bool,
    },
    /// `Done`. Accounts left out keep their choice.
    Choose {
        accounts: Vec<(AccountId, bool)>,
        search: bool,
    },
    /// `Done`. Not for a phone.
    SetDefault {
        account: AccountId,
        choice: DefaultChoice,
    },
    /// `Done` at once. Changes follow as `Account`.
    LookForAccounts,
    /// `Done` once the person has signed in to it in the browser, which can take minutes. Otherwise the message says
    /// why not. The same call again opens the page again: the one before it gets `Gone`. Only with
    /// `Account::signs_in`.
    SignIn { account: AccountId },

    /// `Opened` with the newest turns, then every `Change`, `Append`, `Subagents`, `Albums` and `Unsent` of the thread, until
    /// `Close`.
    /// A subagent opens like a thread: `Subagent::thread`.
    Open { thread: ThreadId },
    /// `Done`
    Close { thread: ThreadId },
    /// `Older`: what is before the oldest that the client has. `before` is `Page::more`.
    Older { thread: ThreadId, before: i64 },
    /// `Body`: all that the daemon keeps of it. `part` is the index in `Item::parts`. An item inside a subagent has
    /// them as well, so this reads from any item of any thread, whatever the client has open.
    Body { item: ItemId, part: u32 },
    /// `Done`, then `Printed` whenever the program of a running call printed more, until `Unfollow` or its end. `Body`
    /// has what the daemon keeps after that. While the call names no file, nothing comes. Not for a phone.
    Follow(Follow),
    /// `Done`
    Unfollow(Follow),

    /// `Thread`: creates one and sends its first message. The draft goes if it is still `was`.
    Start {
        request: RequestId,
        project: ProjectId,
        config: Config,
        was: Prompt,
        prompt: Prompt,
        /// In a new git worktree. Without one there is no thread, and the draft stays.
        worktree: bool,
        /// Without it, as `SkillSetup::always` says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approach: Option<Approach>,
    },
    /// Desktop only. Like Start, but the first message goes to a new interactive CLI.
    StartInteractive {
        request: RequestId,
        project: ProjectId,
        config: Config,
        was: Prompt,
        prompt: Prompt,
        worktree: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approach: Option<Approach>,
    },
    /// `Thread`: the agent of `by` opens one beside its own, in the same folder and worktree. `Denied` while
    /// `Feature::Agents` is off and for a thread that was opened like this itself. The mode is that of `by`, or the
    /// default of another vendor's agent. Not for a phone.
    StartFor {
        request: RequestId,
        by: ThreadId,
        config: Config,
        prompt: Prompt,
    },
    /// `Done` once the message is on disk. A thread that works takes it into the running turn.
    /// `account` is the one the person saw while writing: the daemon refuses any other.
    /// The draft goes if it is still `was`.
    Send {
        request: RequestId,
        thread: ThreadId,
        account: AccountId,
        /// Origin of an inter-thread prompt. Absent for the desktop and phones.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<ThreadId>,
        was: Prompt,
        prompt: Prompt,
    },
    /// `Done` once the message is certainly not read, for the first who asked: the message is theirs. `Gone` for the
    /// others, and if it was read.
    TakeBack {
        thread: ThreadId,
        request: RequestId,
    },
    /// `Done`. With `go_on` the agent of a thread in `Shell::interrupted` hears that its turn was cut, and then gets what is
    /// `NotSent`. Without it the thread stays as it is, and the person has seen that. Either way it leaves the set. `Gone`
    /// when it is not in there any more. Not for a phone.
    Resume { thread: ThreadId, go_on: bool },
    /// `Done`. Ends the turn with its asks and leaves unread messages as `NotSent`. `force` ends the process as well.
    Stop { thread: ThreadId, force: bool },
    /// `Done`, for the first answer only. `Gone` for later ones.
    Answer {
        thread: ThreadId,
        ask: AskId,
        answer: Answer,
    },
    /// The same by the agent of `by`. `Denied` for a thread that it did not open, and for `Answer::Allow` where the
    /// person chose a permission mode for either thread. Not for a phone.
    AnswerFor {
        by: ThreadId,
        thread: ThreadId,
        ask: AskId,
        answer: Answer,
    },
    /// `Done`. The next message runs with it. A change ends the process and what it left running. `Busy` while a turn
    /// runs.
    Configure { thread: ThreadId, config: Config },
    /// `Done`. From the next message on. Nothing that runs ends. Not for a phone.
    SetApproach {
        thread: ThreadId,
        approach: Approach,
    },
    /// `Done`
    Rename { thread: ThreadId, title: String },
    /// `Done`: it is out of the list, and nothing of it is lost. Its agent and its shell end. If one of them works, that
    /// needs `stop`: without it the answer is `Busy`, and the message says what runs.
    CloseThread { thread: ThreadId, stop: bool },
    /// `Done`: it is in the list again. A message to it or a new shell in it does the same.
    ReopenThread { thread: ThreadId },
    /// `Done`: it is tucked into Snoozed. Its agent and shell go on, push notifications wait, and a new message or ask
    /// wakes it.
    SnoozeThread { thread: ThreadId },
    /// `Done`: it is back in the open list.
    UnsnoozeThread { thread: ThreadId },
    /// `Done`. The person saw the end of this turn in a focused window.
    Seen { thread: ThreadId, turn: TurnId },

    /// `Done`: the folder of its worktree is gone and the branch is still there. `Busy` while the thread works, and when
    /// something would be lost: the message says what. If some of it can't be deleted, the message says where that is
    /// left, and the worktree is removed all the same.
    RemoveWorktree { thread: ThreadId },
    /// `Commands`: what a message there can begin with after a `/`, for this account. Not for a phone.
    Commands { account: AccountId, place: Place },
    /// `InRepository`: whether a thread of this project can start in a worktree.
    InRepository { project: ProjectId },
    /// `Done`. Whether new threads of this project start in a worktree. Without a project it is for every one that has no
    /// choice of its own, and `None` takes a choice back.
    StartInWorktree {
        project: Option<ProjectId>,
        worktree: Option<bool>,
    },
    /// `Worktrees` of the repository around the folder of the thread, the repository itself first. `None` without one.
    Worktrees { thread: ThreadId },
    /// `Changes` in the repository around the folder of the thread: since its worktree left its base, or for any other
    /// thread what is not committed. `None` without a repository. It can take seconds.
    Changes { thread: ThreadId },
    /// `Diff` of one file, with the `path` and the `from` that `Changes` has for it.
    Diff {
        thread: ThreadId,
        path: FilePath,
        from: Option<FilePath>,
    },
    /// `File`: a text that the conversation names, or that the one at `beside` does. A path that is not whole is looked for
    /// beside that one, in the folder of the thread, among the files that its agents read or wrote, in the repository, and
    /// at last beside other documents of the agents. Not for a phone.
    File {
        thread: ThreadId,
        path: String,
        beside: Option<String>,
    },

    /// `Found`: the same search as `File`, also for folders. Not for a phone.
    Find {
        thread: ThreadId,
        path: String,
        beside: Option<String>,
    },

    /// `QuickReplies`, ranked for this project or across all projects.
    QuickReplies { project: Option<ProjectId> },
    /// `Done`. Applies to all projects. Not for a phone.
    QuickReply {
        norm: String,
        action: QuickReplyAction,
    },

    /// `Draft`: what was not sent yet, one for all clients.
    Draft { place: Place },
    /// `Done`. When the draft is no longer `was`, it stays, and the answer is `Draft` with it.
    SaveDraft {
        place: Place,
        was: Prompt,
        prompt: Draft,
    },
    /// `Done`. Keeps what left the composer unsent. Not for a phone.
    KeepUnsent { place: Place, prompt: Prompt },
    /// `Done`. Removes only an unsent prompt of this thread. Not for a phone.
    DeleteUnsent { thread: ThreadId, id: ItemId },
    /// `Prompts`. Read and unsent prompts, newest first. `before` is `Prompts::more`. Not for a phone.
    Prompts {
        thread: ThreadId,
        before: Option<ItemId>,
    },
    /// `Sent`: sent and unsent prompts, newest first in this place, then in the rest of its project.
    /// `after` is `Sent::more`. Not for a phone.
    Sent {
        place: Place,
        after: Option<(u8, i64)>,
    },

    /// `Picture`, once it is on disk: from then on a draft or a message can hold it. `data` is a PNG, JPEG, GIF or WebP
    /// file in base64, and `small` a version of it for lists, unless it is small itself.
    KeepPicture {
        data: String,
        small: Option<String>,
        width: u32,
        height: u32,
    },
    /// `Data`: its file, or the version for lists, in base64. Without one that is the file.
    Picture { id: PictureId, small: bool },
    /// `Done`: `small` is the version for lists of a picture that is there and had none. The daemon does not make one:
    /// the first client that draws the picture does.
    KeepSmall { id: PictureId, small: String },

    /// `Tabs`: the open pages in Chrome, without reading their contents.
    Tabs,
    /// `Tab`: read this page or its selection and keep a copy.
    KeepTab { id: String },

    /// `Links`: all saved inbox links and current sync status.
    Links,
    /// `Link`: save a link (or update an existing canonical URL) and enrich it in the background.
    SaveLink {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default)]
        source: LinkSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
    },
    /// `Link`: edit a saved link's note, archive state, project assignment or noise flag.
    UpdateLink {
        id: LinkId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archived: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<ProjectId>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        clear_project: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        noise: Option<bool>,
    },
    /// `Done`: permanently delete a saved link from the inbox.
    DeleteLink { id: LinkId },
    /// `LinkMark`: write/refresh the saved link's markdown copy and return its `[Link #N ...]` mark.
    AttachLink {
        id: LinkId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
    },
    /// `LinkSyncSettings`: read bookmark sync settings and status. Not for a phone.
    LinkSyncSettings,
    /// `Done`: save bookmark sync settings. Not for a phone.
    ConfigureLinkSync(LinkSyncConfig),
    /// `Done`: trigger a bookmark sync now. Not for a phone.
    SyncLinks,
    /// `Done`: re-fetch content (if enabled) and run the configured triage agent for one link or all untriaged inbox links. Not for a phone.
    TriageLink {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<LinkId>,
    },

    /// `Done` once the microphone of this computer is on. `Busy` while somebody else has it, and `NotFound` when there is
    /// nothing that writes. Not for a phone.
    Listen,
    /// `Heard`, for who listens: what the person said until `StopListening`, or until the program stopped by itself, as
    /// some do after a minute. `Gone` when it was dropped. Not for a phone.
    Hear,
    /// `Done`. What was said since `Listen` is written down, or dropped without `keep`. Not for a phone.
    StopListening { keep: bool },
    /// `Heard`: what somebody says in this recording, samples as `SAMPLE_RATE` says in base64.
    WriteDown { samples: String },
    /// `Dictation`. Not for a phone.
    Dictation,
    /// `Done`. It holds from the next recording on. Not for a phone.
    DictateWith(Dictation),

    /// `AgentHint`: the exact text and whether to send it. Not for a phone.
    AgentHint,
    /// `AgentHint`: save the hint for new sessions. Not for a phone.
    SetAgentHint(AgentHint),
    /// `Done`. It holds from the next message on. Not for a phone.
    SetSkill(SkillSetup),

    /// `Translated`: translates a prompt into the configured target language. Not for a phone.
    Translate { text: String },
    /// `Translation`. Not for a phone.
    Translation,
    /// `Done`. Holds for the next translation. Not for a phone.
    TranslateWith(Translation),

    /// `Folder`: every folder inside `path`.
    ListFolder { path: String },
    /// `Recent`: where agents worked lately, and the repositories beside those, the latest first.
    Recent,
    /// `Project`, also for a folder that is one already. Never creates a folder.
    AddProject { path: String },
    /// `Done`. `Busy` while the project has threads.
    RemoveProject { project: ProjectId },

    /// `Sessions`: every conversation that an agent has on disk for the accounts that were chosen and no thread has, in no
    /// particular order.
    Sessions,
    /// `Thread`, once all of the conversation is in it. While the thread holds the original session,
    /// the same call gets the same thread. The first message makes a copy if `Session::copies`.
    /// When the original folder is gone and the agent can continue elsewhere, `folder` names where it moved.
    /// When `title` is set, the thread uses it as a manual title instead of the session's own title.
    Continue {
        engine: String,
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },

    /// Explicit desktop request. Returns the thread, including for an idle handoff.
    Interact {
        place: Place,
        config: Config,
        worktree: bool,
    },
    /// Give an idle, saved session back to Native. Desktop only.
    ReturnToNative { instance: RequestId },
    /// Attach to an existing interactive PTY. Never starts a program.
    AgentTerminal {
        instance: RequestId,
        call: terminal::Call,
    },
    /// About the shell of a thread. `terminal::Call` names the replies.
    Terminal {
        thread: ThreadId,
        call: terminal::Call,
    },
    /// What `PhoneCall` says.
    Phone { call: PhoneCall },
    /// `Done`. Since when nobody has touched this computer, or `None` while somebody does. It holds until the window says
    /// something else or is gone. Not for a phone.
    Away { since: Option<Millis> },
    /// What `PushCall` says. Only for a phone.
    Push { call: PushCall },

    /// A single sample. Machine calls are only for a window.
    MachineLoad,
    /// `Done` if the SSH user for this saved machine can reach Docker.
    TestDocker { machine: String },
    /// `Done`. A check runs on this machine until the caller disconnects.
    CheckOn { thread: ThreadId, machine: String },
    /// A portable conversation with working copy edits against its current commit.
    ExportThread { thread: ThreadId },
    /// A new thread after the destination has written its worktree and conversation.
    ImportThread {
        project: ProjectId,
        account: AccountId,
        transfer: Box<machines::Transfer>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Thread(ThreadId),
    /// The thread that is not started yet.
    NewIn(ProjectId),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    MachineLoad(machines::Load),
    Transfer(Box<machines::Transfer>),
    Done,
    Shell(Shell),
    Opened(Transcript),
    Older(Page),
    Body(String),
    Thread(ThreadId),
    /// The one that the person is most likely to want first. Empty if the agent cannot say.
    Commands(Vec<SlashCommand>),
    InRepository(bool),
    Worktrees(Option<Vec<Tree>>),
    Changes(Option<Changes>),
    /// `part` says how much of it is in `text`.
    Diff {
        part: Part,
        text: String,
    },
    /// Its whole path, with links resolved.
    File {
        path: String,
        text: String,
    },
    Found {
        path: String,
        kind: FileKind,
    },
    Draft(Draft),
    Sent(Sent),
    Prompts(Prompts),
    QuickReplies(Vec<QuickReply>),
    Picture(Picture),
    Data(String),
    /// Titles and addresses in no particular order. While `Feature::HidePrivateTabs` is on, those of private windows are
    /// not there, and `unsure` more did not say whether they are private.
    Tabs {
        list: Vec<BrowserTab>,
        unsure: usize,
    },
    /// The mark to put in the message for the copy on disk.
    Tab(String),
    /// Saved links in the inbox (newest first) and bookmark sync status.
    Links {
        list: Vec<SavedLink>,
        status: LinkSyncStatus,
    },
    Link(SavedLink),
    /// The `[Link #N ...]` mark to insert into a composer.
    LinkMark(String),
    LinkSyncSettings {
        config: LinkSyncConfig,
        status: LinkSyncStatus,
    },
    /// `text` is never blank. `translated` is there when the person wants what they say translated. With `Err`, which
    /// says why, `text` is still what they said.
    Heard {
        text: String,
        translated: Option<Result<(), String>>,
    },
    /// `found` are those that are installed, the first choice first. `Scribe::Command` is not among them.
    Dictation {
        dictation: Dictation,
        found: Vec<Scribe>,
    },
    AgentHint(AgentHint),
    /// Translated prompt text.
    Translated(String),
    /// Saved translation settings and the models currently installed in Ollama (empty if Ollama is unreachable).
    Translation {
        translation: Translation,
        models: Vec<String>,
    },
    Folder(Folder),
    Recent(Vec<Recent>),
    Project(ProjectId),
    Sessions(Sessions),
    Terminal(terminal::Update),
    Lines(terminal::Lines),
    Phones(Phones),
    PairingCode(PairingCode),
    Push(Push),
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Folder,
    Text,
    /// Text that a browser shows, and whose scripts it runs.
    Page,
    Media,
    Other,
}

pub const PAGES: &[&str] = &["html", "htm"];

/// Only these files, and `PAGES` if the person wants that, can go to the desktop's default program.
pub const MEDIA: &[&str] = &[
    "pdf", "epub", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "csv", "tsv", "ppt", "pptx",
    "odp", "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "avif", "heic", "svg",
    "mp3", "wav", "ogg", "opus", "flac", "m4a", "mp4", "m4v", "webm", "mkv", "mov", "avi",
];

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct CallError {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// No such thread, item, project, account or path.
    NotFound,
    NotAFolder,
    NotAPicture,
    Denied,
    Busy,
    /// Already read, already answered, or no longer asked.
    Gone,
    /// The thread runs on another account than the client thinks.
    OtherAccount,
    /// The daemon is on its way down.
    Stopping,
    Internal,
}

/// Complete lists, in no particular order.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Shell {
    /// What the person turned off. A phone receives only the switches it uses.
    pub off: BTreeSet<Feature>,
    /// Whether dictation and send auto-translate. Default (false) for a phone.
    #[serde(default)]
    pub translation: TranslationFlags,
    /// Published versions, newest first. Empty for a phone.
    pub releases: Vec<Release>,
    /// Whether to suggest projects from sessions. None until the first choice.
    pub search: Option<bool>,
    /// Whether a new thread starts in a worktree when its project has no choice of its own. It does until somebody says no.
    pub in_worktrees: bool,
    /// One for each of `Skill::ALL`. Empty for a phone.
    #[serde(default)]
    pub skills: Vec<SkillSetup>,
    pub accounts: Vec<Account>,
    pub projects: Vec<Project>,
    pub threads: Vec<Thread>,
    /// Those whose turn ended because a daemon went down, until they go on or the person leaves them. Empty for a phone.
    #[serde(default)]
    pub interrupted: BTreeSet<ThreadId>,
    /// Number of unarchived links in the inbox, for the sidebar badge.
    #[serde(default)]
    pub links_inbox: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Folder {
    /// The absolute path that was read, with links resolved.
    pub path: String,
    #[serde(default)]
    pub repo: bool,
    pub folders: Vec<Entry>,
}

/// A folder that can become a project.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Recent {
    pub path: String,
    /// When an agent last worked there, or else the last commit. 0 when nobody knows.
    pub last: Millis,
    pub repo: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub link: bool,
    /// The name is not UTF-8, so `name` is only close to it and the folder cannot be added.
    pub garbled: bool,
    /// It has a `.git`. Any other folder is rather a place to look for projects than one itself.
    #[serde(default)]
    pub repo: bool,
}

/// A page that Chrome lists. Its id is good only while the tab is there.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct BrowserTab {
    pub id: String,
    pub title: String,
    pub address: String,
}
