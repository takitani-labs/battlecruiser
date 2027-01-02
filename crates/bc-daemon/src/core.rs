mod agents;
mod albums;
mod brief;
mod calls;
mod features;
mod handover;
pub mod interactive;
mod items;
mod links;
mod messages;
#[cfg(unix)]
mod migration;
mod outputs;
pub mod past;
pub mod phones;
pub mod push;
mod run;
mod subagents;
#[cfg(test)]
mod tests;
mod worktree;

use crate::browser::Wish;
use crate::dictation;
use crate::files::Wanted;
use crate::output::Tail;
use crate::translation;
use crate::worktree::{Edited, Head, Job, Worktree};
use crate::{agent, db, output};
use bc_engine::{Command, Event, Key};
use bc_proto::*;
pub use brief::{BriefJob, BriefResult};
pub(crate) use calls::check_message;
pub use handover::Kept;
use rusqlite::{Connection, OptionalExtension, Result as Sql, params};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use tokio::sync::oneshot;

pub type Homes = HashSet<(String, String)>;
pub type Client = u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token(pub Client, pub u64);

pub enum Input {
    #[cfg(unix)]
    Prepared(Token, Box<crate::machines::Prepared>),
    #[cfg(unix)]
    Exported(Token, Box<crate::machines::Export>),
    Hello(Client, u32),
    Gone(Client),
    Call(Token, Call),
    ForwardedMessage(Token, Box<Call>, RequestId, interactive::Prepared),
    Accounts(Vec<Account>),
    /// The answer to a call that needed more than the database.
    Answer(Token, Result<Reply, CallError>),
    /// The answer to `Call::SignIn`.
    SignedIn(Token, Result<Reply, CallError>),
    Project(Token, Result<(String, String), CallError>),
    /// The folder for the thread of this request, and the worktree around it.
    Made(RequestId, Result<(String, Worktree), CallError>),
    /// What is checked out in the worktree of a thread, or comes back with it, and whether its folder is there.
    Head(ThreadId, Head, bool),
    /// The same, seen by the look with this number.
    Looked(ThreadId, u64, Head, bool),
    /// In which worktree the agent edited a file last, if that is another than the one it is in.
    Placed(ThreadId, u64, Option<Tree>),
    /// What the worktree had checked out, once it is gone, and the answer to who asked for that.
    Removed(ThreadId, Option<Head>, Result<Reply, CallError>),
    Agent(ThreadId, Event),
    Interactive(ThreadId, RequestId, interactive::News),
    /// What the daemon has to say about its agent.
    Said(ThreadId, String),
    Exit(ThreadId, Failure),
    /// Asks where the thread works.
    Folder(ThreadId, oneshot::Sender<Result<String, CallError>>),
    /// The shell of the thread has started one, or has the terminal for itself again.
    Program(ThreadId, bool),
    Phone(phones::AtDoor),
    PushDead(PhoneId, Address),
    Releases(Vec<Release>),
    LinkEnriched {
        id: LinkId,
        enriched: Option<crate::links::enrich::Enriched>,
        content_saved: bool,
        force_triage: bool,
    },
    LinkTriaged {
        id: LinkId,
        outcome: Option<crate::links::triage::TriageOutcome>,
    },
    LinksSynced(Result<Vec<crate::links::sync::ImportedLink>, CallError>),
    LinkSyncTick,
    Printed(Client, Printed),
    SoundLevel(Token, u8),
    /// The answer to `Out::Read`.
    Read(ItemId, Option<Tail>),
    Recovered(ThreadId, Vec<(ItemId, Look)>),
    /// Of the session that somebody continues.
    Past(past::Which, past::News),
    /// Answer from an auto-naming or highlight helper run.
    Briefed {
        thread: ThreadId,
        turn: Option<TurnId>,
        stage: u8,
        suggestion_epoch: u64,
        result: BriefResult,
    },
    Tick,
    Stop(Option<Client>, bool),
    /// This program takes over, with all that runs.
    HandOver(Client, PathBuf),
    /// The same without anybody who asks: another build lies where this one came from.
    Newer(PathBuf),
    Left(ThreadId, agent::Left),
    Deadline,
}

pub struct Start {
    pub engine: String,
    pub home: String,
    pub cwd: String,
    pub resume: Option<String>,
    pub copy_of: Option<String>,
    pub config: Config,
    pub first_model: Option<String>,
    pub own_effort: Option<String>,
    pub worktree: Option<Worktree>,
    /// Its agent can open other threads.
    pub opens: bool,
    pub first: Option<Prompt>,
}

#[derive(Debug, PartialEq)]
pub enum Control {
    /// `Command::Message`, before its pictures are read.
    Message {
        request: RequestId,
        history: Option<String>,
        prompt: Prompt,
    },
    Command(Command),
    Retire {
        interrupt: bool,
    },
    Force,
    /// Stay as it is for the daemon that takes over.
    Leave,
}

pub enum Out {
    #[cfg(unix)]
    Machine(Token, Box<crate::machines::Job>),
    #[cfg(unix)]
    Adopt(Box<crate::machines::Prepared>),
    Send(Vec<Client>, Box<ServerMsg>),
    Drop(Client),
    Start(ThreadId, Start),
    Interact(ThreadId, RequestId, Start),
    ForwardedMessage(RequestId, Token, Prompt, Box<Call>),
    /// Go on with an agent of the daemon before this one.
    Take(ThreadId, agent::Left),
    Control(ThreadId, Control),
    List(Token, String),
    Recent(Token, Homes),
    SignIn(Token, Account),
    /// In this folder.
    Commands(Token, Account, String),
    Browser(Token, Wish),
    Dictate(Token, dictation::Wish),
    /// Dictation whose spoken text is then translated. When that fails, `Reply::Heard` has it as it was said.
    DictateAndTranslate(Token, dictation::Wish, Translation),
    Translate(Token, translation::Wish),
    /// Whoever listens stops, and what was said is gone.
    LeaveMicrophone,
    LeaveBrowser,
    /// Of these accounts, without those that threads have.
    Sessions(
        Token,
        Vec<Account>,
        HashSet<past::Which>,
        Vec<String>,
        Vec<PathBuf>,
    ),
    Continue(past::Which, Vec<Account>, Option<String>, Vec<PathBuf>),
    /// Let the sender continue only after this batch has committed.
    Room(oneshot::Sender<()>),
    Add(Token, String),
    Keep {
        token: Token,
        data: String,
        small: Option<String>,
        width: u32,
        height: u32,
    },
    KeepSmall(Token, PictureId, String),
    Fetch {
        token: Token,
        id: PictureId,
        small: bool,
        /// Only if a person sent it.
        sent: bool,
    },
    Git(Job),
    File(Token, Wanted),
    /// Brings what the file has and gets to a client. Another file takes the place of the first one.
    Follow(Client, Follow, String),
    Unfollow(Client, Follow),
    /// An item that runs writes this file. It has to be found at the end, also when the agent has deleted it.
    Hold(ItemId, String),
    /// One that the daemon before this one had open.
    TakeFile(output::Left),
    LetGo(ItemId),
    /// The end of this file, for the output of an item.
    Read(ItemId, String),
    RecoverPictures(Box<albums::Recovery>),
    /// With what runs in it.
    EndShell(ThreadId),
    CloseAgent(RequestId, bool),
    Terminal(bool),
    /// Opens the way in for phones, or closes it with everything that came through.
    Phones(bool),
    Releases(bool),
    WriteLinkFile(SavedLink),
    RemoveLinkFile(LinkId),
    AttachLink(Token, SavedLink),
    EnrichLink {
        link: SavedLink,
        save_content: bool,
        force_triage: bool,
    },
    TriageLink(crate::links::triage::TriageJob),
    SyncProjectMirror {
        project_name: String,
        project_path: String,
        links: Vec<SavedLink>,
    },
    SyncLinks(LinkSyncConfig),
    LinkSyncTimer(Option<u32>),
    StopLinkSync,
    Push(push::Delivery),
    Known(
        oneshot::Sender<Option<phones::Known>>,
        Option<phones::Known>,
    ),
    Paired(oneshot::Sender<phones::Paired>, phones::Paired),
    Scan(Homes),
    Brief(BriefJob),
    StopBriefs,
    CheckBuild,
    Stopping,
    HandingOver,
}

#[derive(Clone, Default)]
struct ClientState {
    watching: bool,
    check: Option<(ThreadId, String)>,
    confirm_close: Option<(ThreadId, RequestId)>,
    /// The original Listen id and the call still awaiting an answer (Listen, then Hear).
    listening: Option<(u64, u64)>,
    open: HashSet<ThreadId>,
    /// With the file that it comes from.
    follows: HashMap<Follow, Option<String>>,
    phone: Option<PhoneId>,
    here: bool,
}

pub struct Core {
    pub db: Connection,
    build: String,
    clients: HashMap<Client, ClientState>,
    checks: BTreeMap<ThreadId, RemoteCheck>,
    active: HashMap<ThreadId, Run>,
    suggestion_epoch: u64,
    // A brief can outlive the thread's agent and its Run.
    pending_suggestions: HashMap<ThreadId, u64>,
    starting: HashMap<RequestId, worktree::Starting>,
    arriving: HashMap<past::Which, past::Arriving>,
    next: i64,
    reserved: i64,
    now: Millis,
    out: Vec<Out>,
    stopping: bool,
    /// Stops only to make way for this program. These agents are ready for that.
    next_program: Option<PathBuf>,
    looks: u64,
    /// The newest look at each worktree that was answered.
    looked: HashMap<ThreadId, u64>,
    /// The newest look at where each agent works that was answered.
    placed: HashMap<ThreadId, u64>,
    left: HashMap<ThreadId, Option<agent::Left>>,
    deadline: bool,
    page_size: usize,
    /// The newest id when an account was last seen at its limit.
    limited: HashMap<AccountId, i64>,
    /// Whose turn ended with a daemon, until they go on or the person leaves them.
    interrupted: BTreeSet<ThreadId>,
    /// Subagents in which something happened in this batch, and whether that alone makes their entry a different one.
    touched_subagents: BTreeMap<(ThreadId, ItemId), bool>,
    /// Items whose pictures became different ones in this batch.
    touched_albums: BTreeSet<(ThreadId, ItemId)>,
    /// A missing picture should cost at most one journal read per thread in this process.
    checked_pictures: HashSet<ThreadId>,
    /// Threads whose shell runs something. Up to date whenever `interrupted` is asked or a thread closes.
    pub shells: HashSet<ThreadId>,
    pub open_shells: usize,
    /// As the shells themselves say it.
    programs: HashSet<ThreadId>,
    /// The files that calls write, until their end is kept.
    held: HashMap<ItemId, String>,
    /// Calls that are over, each with the file whose end is on its way here.
    reading: HashMap<ItemId, String>,
    door: phones::Door,
    releases: Vec<Release>,
    link_sync_status: LinkSyncStatus,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Process {
    #[default]
    None,
    Up,
    Interactive,
    Leaving,
}

#[derive(Clone)]
struct Run {
    row: Thread,
    rest: State,
    /// When something last happened here.
    touched: Millis,
    last: Option<(TurnId, Option<AccountId>)>,
    turn: Option<Turn>,
    begun: bool,
    process: Process,
    /// The session the CLI switched to, which must never be imported into this thread.
    switched: Option<interactive::Claim>,
    /// The terminal's remaining messages were sent during the current turn.
    terminal_followups: bool,
    closing: Option<Token>,
    /// The current session's advertised commands, if it sent any.
    commands: Option<(AccountId, Vec<SlashCommand>)>,
    /// Until a message carrying these words is read, only the first waiting message goes out.
    history: Option<String>,
    send_after_reload: bool,
    retire_when_idle: bool,
    live: Live,
    /// What the agent left running, in its own words.
    background: Vec<String>,
    asks: HashMap<String, AskId>,
    back: HashMap<RequestId, Vec<Token>>,
    resolved: Vec<(Token, Result<Reply, CallError>)>,
    /// Who waits for its worktree to be removed: first the agent leaves, then git does it.
    removing: Option<Token>,
    /// Where it edited a file last in this turn, as the engine writes it.
    edited: Option<String>,
    keys: HashMap<Key, ItemId>,
    streaming: BTreeMap<ItemId, Item>,
    hidden: HashMap<ItemId, ItemId>,
    change: Change,
    /// Of its subagents that somebody has open.
    inside: BTreeMap<ThreadId, Change>,
}

impl Core {
    #[cfg(test)]
    pub fn new(db: Connection, build: String, now: Millis) -> Sql<Self> {
        Self::take_over(db, build, now, Kept::default())
    }

    pub fn take_over(mut db: Connection, build: String, now: Millis, kept: Kept) -> Sql<Self> {
        let cut = db::recover(&mut db, now, &kept.threads())?;
        let interrupted = match &kept.interrupted {
            Some(before) => before.iter().copied().chain(cut).collect(),
            None => db::interrupted(&db)?,
        };
        let reserved = db.query_row("SELECT reserved FROM ids", [], |r| r.get(0))?;
        let (door, mut out) = phones::Door::new(&db)?;
        let off = db::off(&db)?;
        if off.contains(&Feature::Terminal) {
            out.push(Out::Terminal(false));
        }
        if !off.contains(&Feature::Releases) {
            out.push(Out::Releases(true));
        }
        if !off.contains(&Feature::Links) {
            let sync = db::link_sync(&db)?;
            if sync.interval_minutes > 0 {
                out.push(Out::LinkSyncTimer(Some(sync.interval_minutes)));
            }
        }
        let mut core = Self {
            db,
            build,
            clients: HashMap::new(),
            checks: BTreeMap::new(),
            active: HashMap::new(),
            suggestion_epoch: 0,
            pending_suggestions: HashMap::new(),
            starting: HashMap::new(),
            arriving: HashMap::new(),
            next: reserved,
            reserved,
            now,
            out,
            stopping: false,
            next_program: None,
            looks: 0,
            looked: HashMap::new(),
            placed: HashMap::new(),
            left: HashMap::new(),
            deadline: false,
            page_size: 200,
            limited: HashMap::new(),
            interrupted,
            touched_subagents: BTreeMap::new(),
            touched_albums: BTreeSet::new(),
            checked_pictures: HashSet::new(),
            shells: HashSet::new(),
            open_shells: 0,
            programs: HashSet::new(),
            held: HashMap::new(),
            reading: HashMap::new(),
            door,
            releases: vec![],
            link_sync_status: LinkSyncStatus::default(),
        };
        core.restore(kept)?;
        core.keep_what_is_left(None)?;
        Ok(core)
    }

    fn id(&mut self) -> Sql<i64> {
        if self.next >= self.reserved {
            // Reserve a block so a crash cannot reuse a live ask or a discarded text's id.
            self.reserved = self
                .next
                .checked_add(4096)
                .ok_or(rusqlite::Error::InvalidQuery)?;
            self.db
                .execute("UPDATE ids SET reserved=?", [self.reserved])?;
        }
        self.next += 1;
        Ok(self.next)
    }

    pub fn batch(&mut self, now: Millis, inputs: Vec<Input>) -> Sql<Vec<Out>> {
        self.now = now;
        // A meter tick alone needs no SQLite write lock.
        if let [Input::SoundLevel(token, level)] = inputs.as_slice() {
            self.sound_level(*token, *level);
            return Ok(std::mem::take(&mut self.out));
        }
        // If the power fails, nobody misses half an old conversation. Its end waits for the disk, and so for all of it.
        let half = |input: &Input| matches!(input, Input::Past(_, past::News::Told(..)));
        let level = if inputs.iter().all(half) {
            "NORMAL"
        } else {
            "FULL"
        };
        self.db.pragma_update(None, "synchronous", level)?;
        // While a session arrives, its reader brings the log into the database.
        let pages = if self.arriving.is_empty() { 1000 } else { 0 };
        self.db.pragma_update(None, "wal_autocheckpoint", pages)?;
        // A reader that becomes a writer does not wait for another program's lock.
        self.db.prepare_cached("BEGIN IMMEDIATE")?.execute([])?;
        for input in inputs {
            self.guarded(input)?;
        }
        self.publish_subagents()?;
        self.publish_albums()?;
        self.db.prepare_cached("COMMIT")?.execute([])?;
        Ok(std::mem::take(&mut self.out))
    }

    fn guarded(&mut self, input: Input) -> Sql<()> {
        let target = match &input {
            Input::Interactive(t, ..)
            | Input::Agent(t, _)
            | Input::Said(t, _)
            | Input::Exit(t, _)
            | Input::Head(t, ..)
            | Input::Looked(t, ..)
            | Input::Placed(t, ..)
            | Input::Removed(t, ..)
            | Input::Briefed { thread: t, .. } => Some(*t),
            Input::Call(
                _,
                Call::Start { .. }
                | Call::StartInteractive { .. }
                | Call::StartFor { .. }
                | Call::Interact {
                    place: Place::NewIn(_),
                    ..
                },
            )
            | Input::Made(..) => self.next.checked_add(1).map(ThreadId),
            Input::Call(_, call) => calls::thread(call),
            Input::ForwardedMessage(_, call, ..) => calls::thread(call),
            _ => None,
        };
        let caller = match &input {
            Input::Call(_, Call::Watch) => None,
            Input::Call(token, _) | Input::ForwardedMessage(token, ..) => Some(*token),
            _ => None,
        };
        let before = target
            .and_then(|id| self.active.get(&id))
            .map(|r| r.process);
        let exiting = matches!(input, Input::Exit(..) | Input::Removed(..));
        let running = self.running();
        let out = self.out.len();
        let reserved = self.reserved;
        self.db.prepare_cached("SAVEPOINT step")?.execute([])?;
        if let Err(err) = self.step(input) {
            // One conversation that another version wrote must not end the daemon, and with it every agent.
            let unreadable = matches!(err, rusqlite::Error::FromSqlConversionFailure(..));
            let refused = caller.filter(|_| unreadable && before.is_none());
            if refused.is_none()
                && err.sqlite_error_code() != Some(rusqlite::ErrorCode::ConstraintViolation)
            {
                return Err(err);
            }
            self.db.execute_batch("ROLLBACK TO step")?;
            self.out.truncate(out);
            self.reserved = reserved;
            if let Some(token) = refused {
                log!("Could not read a stored conversation");
                self.reply(
                    token,
                    Err(CallError {
                        code: ErrorCode::Internal,
                        message: "This conversation can't be read. Another version of Battlecruiser may have written it."
                            .into(),
                    }),
                );
            } else {
                for (id, _) in self.clients.drain() {
                    self.out.push(Out::Drop(id));
                }
            }
            if let Some(id) = target {
                let old = self.active.remove(&id);
                let Some(process) = before else {
                    return self.db.execute_batch("RELEASE step");
                };
                let mut restored =
                    Run::load(&self.db, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
                if let Some(old) = old {
                    restored.live.interactive = old.live.interactive;
                    restored.switched = old.switched;
                    restored.terminal_followups = old.terminal_followups;
                    restored.streaming = old.streaming;
                    restored.hidden = old.hidden;
                    restored.back = old.back;
                }
                restored.process = if exiting { Process::None } else { process };
                self.active.insert(id, restored);
                self.edit(id, |r, c| r.release(c, Outcome::Stopped, false))?;
            }
        }
        self.db.prepare_cached("RELEASE step")?.execute([])?;
        if running > 0 && !self.stopping && self.running() == 0 {
            self.out.push(Out::CheckBuild);
        }
        Ok(())
    }

    fn step(&mut self, input: Input) -> Sql<()> {
        match input {
            Input::Hello(id, proto) if proto == PROTO => {
                self.clients.insert(id, ClientState::default());
                self.welcome(id);
            }
            Input::Hello(id, _) => self.refuse(id),
            Input::Gone(id) => self.gone(id)?,
            Input::Phone(news) => self.at_door(news)?,
            Input::Releases(list) => {
                if self.releases != list && !db::off(&self.db)?.contains(&Feature::Releases) {
                    self.releases = list;
                    self.send(self.windows(), ServerMsg::Releases(self.releases.clone()));
                }
            }
            Input::LinkEnriched {
                id,
                enriched,
                content_saved,
                force_triage,
            } if !self.stopping => {
                self.link_enriched(id, enriched, content_saved, force_triage)?;
            }
            Input::LinkTriaged { id, outcome } if !self.stopping => {
                self.link_triaged(id, outcome)?;
            }
            Input::LinksSynced(result) if !self.stopping => {
                self.links_synced(result)?;
            }
            Input::LinkSyncTick if !self.stopping => {
                self.start_link_sync()?;
            }
            Input::PushDead(phone, address) => self.push_dead(phone, &address)?,
            Input::Past(session, news) => self.news(session, news)?,
            Input::Briefed {
                thread,
                turn,
                stage,
                suggestion_epoch,
                result,
            } if !self.stopping => self.briefed(thread, turn, stage, suggestion_epoch, result)?,
            Input::Call(token, call) if self.accept(token) => self.call(token, call, None)?,
            Input::ForwardedMessage(token, call, instance, ready) if self.accept(token) => {
                // Recheck the request id, account and owner after the terminal's journal poll.
                self.call(token, *call, Some((instance, ready)))?;
            }
            Input::Answer(token, result) if self.accept(token) => {
                if matches!(result, Err(_) | Ok(Reply::Heard { .. }))
                    && let Some(client) = self.clients.get_mut(&token.0)
                    && let Some((_, wait)) = client.listening
                    && wait == token.1
                {
                    client.listening = None;
                }
                self.reply(token, result);
            }
            Input::SignedIn(token, result) => {
                // An agent can take an account's credentials away for as long as this takes.
                if result.is_ok() {
                    self.out.push(Out::Scan(self.homes()?));
                }
                if self.accept(token) {
                    self.reply(token, result);
                }
            }
            Input::Project(token, result) if self.accept(token) => self.project(token, result)?,
            Input::Accounts(found) if !self.stopping => self.accounts(found)?,
            Input::Interactive(id, instance, news) => self.interactive(id, instance, news)?,
            Input::Agent(id, event)
                if self
                    .active
                    .get(&id)
                    .is_some_and(|r| r.process == Process::Up) =>
            {
                self.edit(id, |r, c| r.event(c, event))?;
            }
            Input::Said(id, text) if self.active.contains_key(&id) => {
                let warning = true;
                let said = Content::Notice(Notice::Said { warning, text });
                self.edit(id, |r, c| r.insert(c, said, None))?;
            }
            Input::Exit(id, why) if self.active.contains_key(&id) => {
                self.edit(id, |r, c| r.exit(c, why))?;
            }
            Input::Folder(id, answer) if !self.stopping => {
                if db::off(&self.db)?.contains(&Feature::Terminal) {
                    let _ = answer.send(Err(error(ErrorCode::Gone)));
                    return Ok(());
                }
                let folder = self.folder(id)?;
                if folder.is_ok() {
                    // Nothing runs in a closed one.
                    self.edit(id, |r, _| {
                        r.row.closed = None;
                        Ok(())
                    })?;
                }
                let _ = answer.send(folder);
            }
            Input::Program(thread, runs) => {
                if runs {
                    self.programs.insert(thread);
                } else {
                    self.programs.remove(&thread);
                }
                self.send(self.windows(), ServerMsg::Program { thread, runs });
            }
            Input::Printed(client, news) => self.printed(client, news),
            Input::SoundLevel(token, level) => self.sound_level(token, level),
            Input::Read(item, tail) => self.has_read(item, tail)?,
            Input::Recovered(thread, pictures) => self.recovered(thread, pictures)?,
            #[cfg(unix)]
            Input::Prepared(token, prepared) if self.accept(token) => {
                self.adopt(token, prepared)?
            }
            #[cfg(unix)]
            Input::Exported(token, job) if self.accept(token) => self.exported(token, *job)?,
            Input::Made(request, made) => self.made(request, made)?,
            Input::Head(id, head, there) => self.edit(id, |r, c| r.checked_out(c, head, there))?,
            Input::Looked(id, look, head, there) => {
                if worktree::newest(&mut self.looked, id, look) {
                    self.edit(id, |r, c| r.checked_out(c, head, there))?
                }
            }
            Input::Placed(id, look, tree) => {
                if worktree::newest(&mut self.placed, id, look) {
                    self.edit(id, |r, c| r.works_in(c, tree))?
                }
            }
            Input::Removed(id, head, result) => {
                self.edit(id, |r, c| r.worktree_removed(c, head, result))?
            }
            Input::Tick => {
                let idle = self
                    .active
                    .values()
                    .filter(|r| r.process == Process::Up && r.idle())
                    .filter(|r| self.now.saturating_sub(r.touched) >= 600_000)
                    .map(|r| r.row.id)
                    .collect::<Vec<_>>();
                for id in idle {
                    self.edit(id, |r, c| r.release(c, Outcome::Stopped, false))?;
                }
            }
            Input::HandOver(client, program) => self.hand_over(client, program),
            // Otherwise the next time that nothing runs. Whoever has a window open loads it from there.
            Input::Newer(program)
                if self.interrupted() == 0
                    && self.reading.is_empty()
                    && self.clients.values().all(|c| c.phone.is_some()) =>
            {
                self.make_way(program)
            }
            Input::Left(id, left) => {
                self.left.insert(id, Some(left));
            }
            // Whoever wants an end does not want another daemon.
            Input::Stop(client, false) if self.next_program.is_some() => {
                self.send(client.into_iter().collect(), ServerMsg::Stopping);
                self.next_program = None;
                self.end_now();
            }
            Input::Stop(client, if_idle) => {
                if if_idle && self.interrupted() > 0 {
                    if let Some(id) = client {
                        self.refuse(id);
                    }
                    return Ok(());
                }
                if let Some(id) = client {
                    self.send(vec![id], ServerMsg::Stopping);
                }
                if !self.stopping {
                    self.stopping = true;
                    self.out.push(Out::Stopping);
                    for id in self.active.keys().copied().collect::<Vec<_>>() {
                        self.edit(id, |r, c| {
                            if r.process == Process::Interactive {
                                return Ok(());
                            }
                            r.release(c, Outcome::Failed(Failure::DaemonStopped), false)
                        })?;
                    }
                }
            }
            Input::Deadline => self.end_now(),
            _ => {}
        }
        Ok(())
    }

    fn welcome(&mut self, id: Client) {
        self.send(
            vec![id],
            ServerMsg::Welcome {
                proto: PROTO,
                build: self.build.clone(),
            },
        );
    }

    fn sound_level(&mut self, Token(client, listen): Token, level: u8) {
        if !self.stopping
            && let Some(window) = self.clients.get(&client)
            && window.phone.is_none()
            && window.listening.is_some_and(|(id, _)| id == listen)
        {
            self.send(vec![client], ServerMsg::SoundLevel { listen, level });
        }
    }

    fn is_phone(&self, id: Client) -> bool {
        self.clients.get(&id).is_some_and(|c| c.phone.is_some())
    }

    /// It goes on, or the person knows and leaves it.
    fn not_interrupted(&mut self, id: ThreadId) {
        if self.interrupted.remove(&id) {
            let left = ServerMsg::Interrupted(self.interrupted.clone());
            self.send(self.windows(), left);
        }
    }

    /// Those that show the threads and are no phones.
    fn windows(&self) -> Vec<Client> {
        let all = self.clients.iter();
        all.filter(|(_, c)| c.watching && c.phone.is_none())
            .map(|(id, _)| *id)
            .collect()
    }

    fn check_changed(&mut self, thread: ThreadId, machine: String) {
        let active: BTreeSet<_> = self
            .clients
            .values()
            .filter_map(|c| c.check.as_ref())
            .filter(|(id, _)| *id == thread)
            .map(|(_, host)| host.clone())
            .collect();
        let check = if active.is_empty() {
            RemoteCheck::Last(machine)
        } else {
            RemoteCheck::Running(active)
        };
        if self.checks.get(&thread) != Some(&check) {
            self.checks.insert(thread, check.clone());
            self.send(
                self.windows(),
                ServerMsg::RemoteChecks([(thread, check)].into()),
            );
        }
    }

    fn refuse(&mut self, id: Client) {
        self.send(
            vec![id],
            ServerMsg::Refused {
                proto: PROTO,
                build: self.build.clone(),
                running: self.interrupted(),
            },
        );
    }

    /// How many threads a stop would interrupt.
    fn interrupted(&self) -> u32 {
        let shells = (self.shells.iter()).filter(|id| !self.active.get(id).is_some_and(Run::busy));
        self.running() + shells.count() as u32
    }

    /// It ends, and no next daemon goes on with the agents.
    fn goes_down(&self) -> bool {
        self.stopping && self.next_program.is_none()
    }

    fn running(&self) -> u32 {
        let busy = self.active.values().filter(|r| r.busy()).count();
        (busy + self.starting.len()) as u32
    }
    pub fn ticking(&self) -> bool {
        !self.stopping && self.active.values().any(|r| r.process == Process::Up)
    }
    pub fn finished(&self) -> bool {
        let mut agents = self.active.keys();
        let begun = self.starting.is_empty() && self.arriving.is_empty();
        let ended = begun && agents.all(|id| self.left.contains_key(id));
        // The next program reads what this one did not.
        let ended = ended && (self.reading.is_empty() || self.next_program.is_some());
        self.stopping && (ended || self.deadline)
    }

    fn edit(
        &mut self,
        id: ThreadId,
        apply: impl FnOnce(&mut Run, &mut Self) -> Sql<()>,
    ) -> Sql<()> {
        let mut r = match self.active.remove(&id) {
            Some(r) => r,
            None => Run::load(&self.db, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?,
        };
        r.touched = self.now;
        let before = r.row.clone();
        let rest = r.rest;
        let result = apply(&mut r, self).and_then(|_| r.publish(self, before, rest));
        if r.process != Process::None || result.is_err() {
            self.active.insert(id, r);
        }
        result
    }

    fn send(&mut self, clients: Vec<Client>, msg: ServerMsg) {
        if !clients.is_empty() {
            self.out.push(Out::Send(clients, Box::new(msg)));
        }
    }

    fn push(&mut self, thread: Option<ThreadId>, msg: ServerMsg) {
        let clients = self
            .clients
            .iter()
            .filter_map(|(&id, s)| {
                thread
                    .map_or(s.watching, |t| s.open.contains(&t))
                    .then_some(id)
            })
            .collect();
        self.send(clients, msg);
    }

    fn reply(&mut self, token: Token, result: Result<Reply, CallError>) {
        self.send(
            vec![token.0],
            ServerMsg::Reply {
                id: token.1,
                result,
            },
        );
    }

    fn accept(&mut self, token: Token) -> bool {
        if !self.clients.contains_key(&token.0) {
            return false;
        }
        if self.stopping {
            self.reply(token, Err(error(ErrorCode::Stopping)));
            return false;
        }
        true
    }
}

pub fn error(code: ErrorCode) -> CallError {
    let message = match code {
        ErrorCode::NotFound => "Not found.",
        ErrorCode::NotAFolder => "Not a folder.",
        ErrorCode::NotAPicture => "Not a picture.",
        ErrorCode::Denied => "Permission denied.",
        ErrorCode::Busy => "Still in use.",
        ErrorCode::Gone => "No longer available.",
        ErrorCode::OtherAccount => "This thread is using another account.",
        ErrorCode::Stopping => "The daemon was stopping, so this was not done. Try again.",
        ErrorCode::Internal => "Could not complete the request.",
    };
    CallError {
        code,
        message: message.into(),
    }
}
