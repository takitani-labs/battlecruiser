//! What the window knows, as the daemon last said it. Views read it here and ask for changes with `call`.

use crate::format::now;
use crate::link::{self, Daemon, Down, Event};
use crate::names;
use crate::output::Output;
use crate::transcript::SignIn;
use bc_proto::{
    Access, Account, AccountId, Albums, Append, Call, CallError, Change, ClientMsg, Content, Draft,
    ErrorCode, Feature, Follow, Item, ItemId, LinkSyncStatus, Millis, Page, PhoneCall, Phones,
    Place, Project, ProjectId, Recent, Release, Reply, SavedLink, ServerMsg, Shell, SkillSetup,
    Status, Subagent, Subagents, Thread, ThreadId, Transcript, TranslationFlags, Version, encode,
};
use gpui::{AppContext as _, Context, Entity, EventEmitter, Subscription, Task, WeakEntity};
use smol::channel::{Receiver, Sender, bounded};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

mod pictures;

/// While messages keep coming they are applied together this often. The first one after a pause is applied at once.
const BEAT: Duration = Duration::from_millis(8);

pub struct Store {
    pub(crate) foreground: bool,
    #[cfg(unix)]
    pub(crate) placement_revision: u64,
    #[cfg(unix)]
    pub(crate) search_revision: u64,
    link: Link,
    remote: Option<String>,
    /// The first snapshot is here. Losing the connection keeps what it said.
    known: bool,
    off: BTreeSet<Feature>,
    translation: TranslationFlags,
    releases: Vec<Release>,
    accounts: BTreeMap<AccountId, Account>,
    /// What this window began. Without its task nobody hears the answer.
    sign_ins: HashMap<AccountId, (SignIn, Option<Task<()>>)>,
    search: Option<bool>,
    in_worktrees: bool,
    skills: Vec<SkillSetup>,
    projects: BTreeMap<ProjectId, Project>,
    tints: HashMap<ProjectId, usize>,
    several: bool,
    threads: HashMap<ThreadId, Thread>,
    interrupted: BTreeSet<ThreadId>,
    /// The threads in whose shell a program is in front.
    programs: HashSet<ThreadId>,
    checks: BTreeMap<ThreadId, bc_proto::RemoteCheck>,
    removing: HashSet<ThreadId>,
    /// Until the daemon has looked, nothing.
    recent: Option<Vec<Recent>>,
    /// Without a connection nobody is here.
    phones: Option<Phones>,
    links_inbox: u64,
    links: Option<Vec<SavedLink>>,
    link_sync: LinkSyncStatus,
    open: HashMap<ThreadId, WeakEntity<Conversation>>,
    outputs: HashMap<Follow, WeakEntity<Output>>,

    /// Of the daemon that was there last.
    build: String,
    /// It stayed when ours was to take over from it, and this is where it says why.
    log: Option<String>,

    send: Option<Sender<Vec<u8>>>,
    waiting: BTreeMap<u64, Waiting>,
    listening: Option<u64>,
    /// They are asked for as soon as there is room.
    wanted: VecDeque<pictures::Wanted>,
    last_call: u64,
    away: Option<Option<Millis>>,
    lookout: Option<Lookout>,
    restart: Sender<()>,
    _link: Task<()>,
    _apply: Task<()>,
    _away: Option<Task<()>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Connecting,
    Online,
    Down(Down),
}

/// Whether the connection to the daemon is gone. Nothing that the window waits for comes until there is a new one.
pub struct Unplugged(pub bool);
impl gpui::Global for Unplugged {}

/// Something changed: read it again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StoreEvent {
    Link,
    Features,
    QuickRepliesChanged,
    Accounts,
    /// The person did that from this window.
    SignedIn(AccountId),
    Projects,
    Threads,
    Programs,
    Recent,
    Phones,
    Links,
    SoundLevel(u8),
    Draft(Place, Box<DraftNews>),
    Removal {
        thread: ThreadId,
        from_tab: bool,
        why: Option<String>,
    },
}

/// In the order in which the daemon says it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DraftNews {
    /// Another window wrote this.
    Changed(Draft),
    Loaded(Answered),
    Saved(Answered),
    Kept(u64, Answered),
    Sent(Answered),
}

impl EventEmitter<StoreEvent> for Store {}

/// Who gets the answer. What has to be in place before the next message is applied does not go through a task.
enum Waiting {
    Watch,
    Recent,
    Phones,
    Open(ThreadId),
    Older(ThreadId),
    Draft(Place, Box<dyn FnOnce(Answered) -> DraftNews>),
    Caller(Sender<Answered>),
    /// A cancelled recording can finish after the next Listen.
    Hear(u64, Sender<Answered>),
    /// How many bytes the answer has at most.
    Picture(u64, Sender<Answered>),
}

pub type Answered = Result<Reply, CallFailed>;

/// Begins to look and says `None` when somebody is at the computer, or since when nobody is.
pub type Lookout = Box<dyn Fn() -> Receiver<Option<Millis>>>;

#[derive(Clone, Debug, PartialEq)]
pub enum CallFailed {
    Refused(CallError),
    /// Not sent.
    Offline,
    /// The connection was lost before the answer. It may have happened.
    Unanswered,
}

impl fmt::Display for CallFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Refused(error) => &error.message,
            Self::Offline => "There was no connection to the daemon.",
            Self::Unanswered => "The connection was lost before the daemon answered.",
        })
    }
}

fn chosen(a: &Account) -> Option<AccountId> {
    (a.used == Some(true)).then_some(a.id)
}

impl Store {
    /// Find the daemon (including reading its build) on the worker that connects to it.
    pub fn beside(exe: PathBuf, home: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::connect(None, move || Daemon::beside(&exe, &home), cx)
    }

    pub fn new(daemon: Daemon, cx: &mut Context<Self>) -> Self {
        Self::connect(daemon.remote_label(), move || daemon, cx)
    }

    #[cfg(unix)]
    pub(crate) fn for_machine(daemon: Daemon, name: String, cx: &mut Context<Self>) -> Self {
        let mut store = Self::connect(Some(name), move || daemon, cx);
        store.foreground = false;
        store
    }

    fn connect(
        remote: Option<String>,
        daemon: impl FnOnce() -> Daemon + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let (events, incoming) = link::events();
        let (terminal, shown) = link::events();
        let (restart, told) = bounded(1);
        let link = async move { link::run(daemon(), events, terminal, told).await };
        let link = cx.background_spawn(link);
        // Ends with the link.
        cx.spawn(async move |this, cx| {
            while let Ok(event) = shown.recv().await {
                let _ = this.update(cx, |this, cx| this.receive(vec![event], cx));
            }
        })
        .detach();
        let apply = cx.spawn(async move |this, cx| {
            while let Ok(first) = incoming.recv().await {
                let mut batch = vec![first];
                while let Ok(next) = incoming.try_recv() {
                    batch.push(next);
                }
                if this.update(cx, |this, cx| this.receive(batch, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(BEAT).await;
            }
        });
        Self::with(remote, restart, link, apply)
    }

    fn with(remote: Option<String>, restart: Sender<()>, link: Task<()>, apply: Task<()>) -> Self {
        Self {
            foreground: true,
            #[cfg(unix)]
            placement_revision: 0,
            #[cfg(unix)]
            search_revision: 0,
            link: Link::Connecting,
            remote,
            known: false,
            off: BTreeSet::new(),
            translation: TranslationFlags::default(),
            releases: vec![],
            accounts: BTreeMap::new(),
            sign_ins: HashMap::new(),
            projects: BTreeMap::new(),
            tints: HashMap::new(),
            several: false,
            threads: HashMap::new(),
            interrupted: BTreeSet::new(),
            programs: HashSet::new(),
            checks: BTreeMap::new(),
            removing: HashSet::new(),
            recent: None,
            search: None,
            in_worktrees: false,
            skills: vec![],
            phones: None,
            links_inbox: 0,
            links: None,
            link_sync: LinkSyncStatus::default(),
            open: HashMap::new(),
            outputs: HashMap::new(),
            build: String::new(),
            log: None,
            send: None,
            waiting: BTreeMap::new(),
            listening: None,
            wanted: VecDeque::new(),
            last_call: 0,
            away: None,
            lookout: None,
            restart,
            _link: link,
            _apply: apply,
            _away: None,
        }
    }

    /// Looks for the person only while phones may come in, because nothing else depends on it.
    pub fn watch_away(&mut self, lookout: Lookout, cx: &mut Context<Self>) {
        self.lookout = Some(lookout);
        self.check_away(cx);
    }

    fn check_away(&mut self, cx: &mut Context<Self>) {
        let Some(phones) = &self.phones else {
            return;
        };
        if phones.access == Access::Off {
            (self.away, self._away) = (None, None);
        } else if self._away.is_none()
            && let Some(lookout) = &self.lookout
        {
            let incoming = lookout();
            self._away = Some(cx.spawn(async move |this, cx| {
                while let Ok(since) = incoming.recv().await {
                    if this.update(cx, |this, _| this.set_away(since)).is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |this, _| {
                    if this.away == Some(None) {
                        this.set_away(Some(now()));
                    }
                });
            }));
        }
    }

    fn set_away(&mut self, since: Option<Millis>) {
        if self.away != Some(since) {
            self.away = Some(since);
            drop(self.call(Call::Away { since }));
        }
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    pub(crate) fn daemon_build(&self) -> &str {
        &self.build
    }

    /// Where the daemon wrote why ours could not take over from it.
    pub(crate) fn why_it_stayed(&self) -> Option<&str> {
        self.log.as_deref()
    }

    /// `false` until the first snapshot: an empty list means nothing before it.
    pub fn is_known(&self) -> bool {
        self.known
    }

    pub(crate) fn waiting_for_watch(&self) -> bool {
        self.waiting.values().any(|w| matches!(w, Waiting::Watch))
    }

    pub fn has(&self, feature: Feature) -> bool {
        self.known && !self.off.contains(&feature)
    }

    pub fn links_inbox(&self) -> u64 {
        if self.has(Feature::Links) {
            self.links_inbox
        } else {
            0
        }
    }

    pub fn links(&self) -> Option<&[SavedLink]> {
        self.links.as_deref()
    }

    pub fn link_sync(&self) -> &LinkSyncStatus {
        &self.link_sync
    }

    pub fn set_links(
        &mut self,
        list: Vec<SavedLink>,
        status: LinkSyncStatus,
        cx: &mut Context<Self>,
    ) {
        self.links_inbox = list.iter().filter(|l| !l.archived).count() as u64;
        self.links = Some(list);
        self.link_sync = status;
        cx.emit(StoreEvent::Links);
        cx.notify();
    }

    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub fn remote_label(&self) -> Option<&str> {
        self.remote.as_deref()
    }

    pub fn releases(&self) -> &[Release] {
        if !self.has(Feature::Releases) {
            return &[];
        }
        let newer = self.releases.partition_point(|r| r.version > Version::OURS);
        &self.releases[..newer]
    }

    pub fn translation(&self) -> TranslationFlags {
        self.translation
    }

    pub fn search(&self) -> Option<bool> {
        self.search
    }

    /// Whether new threads start in a worktree when their project has no choice of its own.
    pub fn in_worktrees(&self) -> bool {
        self.in_worktrees
    }

    /// Also those that are switched off. None while agents cannot open threads.
    pub fn skills(&self) -> &[SkillSetup] {
        if self.has(Feature::Agents) {
            &self.skills
        } else {
            &[]
        }
    }

    pub fn starts_in_worktree(&self, project: ProjectId) -> bool {
        let own = self.project(project).and_then(|p| p.in_worktree);
        own.unwrap_or(self.in_worktrees)
    }

    /// In the order they were found, which is also the order of their ids.
    pub fn accounts(&self) -> impl Iterator<Item = &Account> {
        self.accounts.values()
    }

    pub(crate) fn account(&self, id: AccountId) -> Option<&Account> {
        self.accounts.get(&id)
    }

    pub(crate) fn sign_in(&self, account: &Account) -> SignIn {
        if account.used != Some(true) || !account.signs_in {
            return SignIn::InTerminal;
        }
        let begun = self.sign_ins.get(&account.id);
        begun.map_or(SignIn::Here, |(state, _)| state.clone())
    }

    /// Opens the page in the browser, also when it was open before. `StoreEvent::Accounts` says when something changed.
    pub(crate) fn start_sign_in(&mut self, account: AccountId, cx: &mut Context<Self>) {
        let answer = self.call(Call::SignIn { account });
        let task = cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let state = match answer {
                    Ok(_) => SignIn::Done(now()),
                    // Another window began it again.
                    Err(CallFailed::Refused(error)) if error.code == ErrorCode::Gone => {
                        SignIn::Here
                    }
                    Err(error) => SignIn::Failed(error.to_string()),
                };
                let done = matches!(state, SignIn::Done(_));
                this.sign_ins.insert(account, (state, None));
                cx.emit(StoreEvent::Accounts);
                if done {
                    cx.emit(StoreEvent::SignedIn(account));
                }
            });
        });
        self.sign_ins.insert(account, (SignIn::Waiting, Some(task)));
        cx.emit(StoreEvent::Accounts);
    }

    pub fn projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.values()
    }

    pub(crate) fn project(&self, id: ProjectId) -> Option<&Project> {
        self.projects.get(&id)
    }

    /// What people read where an account is named.
    pub(crate) fn label(&self, account: &Account) -> String {
        names::label(account, self.several)
    }

    /// Which of the colours for projects it has.
    pub(crate) fn tint(&self, id: ProjectId) -> usize {
        self.tints.get(&id).copied().unwrap_or_default()
    }

    /// The thread that somebody or its agent used last, of those that are open.
    pub(crate) fn newest(&self, project: Option<ProjectId>) -> Option<&Thread> {
        let threads = self.threads.values();
        let threads = threads.filter(|t| t.is_open());
        let threads = threads.filter(|t| project.is_none_or(|id| t.project == id));
        threads.max_by_key(|t| (t.returned, t.id))
    }

    fn name_again(&mut self) {
        self.tints = names::tints(self.projects.values());
        self.several = names::several(self.accounts.values());
    }

    /// In no order: sort by `Thread::order`.
    pub fn threads(&self) -> impl ExactSizeIterator<Item = &Thread> {
        self.threads.values()
    }

    pub fn thread(&self, id: ThreadId) -> Option<&Thread> {
        self.threads.get(&id)
    }

    /// The threads whose turn ended because a daemon went down, while the person has not said what becomes of them.
    pub fn interrupted(&self) -> impl Iterator<Item = &Thread> {
        let asks = self.has(Feature::Resume);
        let all = self.interrupted.iter().filter(move |_| asks);
        all.filter_map(|id| self.threads.get(id))
    }

    pub(crate) fn runs_program(&self, id: ThreadId) -> bool {
        self.programs.contains(&id)
    }

    pub(crate) fn running_checks(&self, id: ThreadId) -> Option<String> {
        let bc_proto::RemoteCheck::Running(hosts) = self.checks.get(&id)? else {
            return None;
        };
        Some(
            hosts
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", "),
        )
    }

    pub(crate) fn last_check(&self, id: ThreadId) -> Option<&str> {
        let bc_proto::RemoteCheck::Last(host) = self.checks.get(&id)? else {
            return None;
        };
        Some(host)
    }

    pub(crate) fn removing(&self, thread: ThreadId) -> bool {
        self.removing.contains(&thread)
    }

    pub(crate) fn remove_worktree(
        &mut self,
        thread: ThreadId,
        from_tab: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.removing.insert(thread) {
            return;
        }
        cx.emit(StoreEvent::Removal {
            thread,
            from_tab,
            why: None,
        });
        let answer = self.call(Call::RemoveWorktree { thread });
        cx.spawn(async move |this, cx| {
            let why = answer.await.err().map(|error| error.to_string());
            let _ = this.update(cx, |store, cx| {
                store.removing.remove(&thread);
                cx.emit(StoreEvent::Removal {
                    thread,
                    from_tab,
                    why,
                });
            });
        })
        .detach();
    }

    /// Nothing is kept for later: offline it fails at once, so that no old message is sent after a reconnect.
    pub fn call(&mut self, call: Call) -> impl Future<Output = Answered> + Send + use<> {
        let (tell, answer) = bounded(1);
        let waiting = match (&call, self.listening) {
            (Call::Hear, Some(listen)) => Waiting::Hear(listen, tell),
            _ => Waiting::Caller(tell),
        };
        let sent = self.ask(call, waiting);
        async move {
            match sent {
                true => answer.recv().await.unwrap_or(Err(CallFailed::Unanswered)),
                false => Err(CallFailed::Offline),
            }
        }
    }

    pub(crate) fn keep_picture<F: FnOnce() -> Call + Send + 'static>(
        &mut self,
        make: F,
        cx: &Context<Self>,
    ) -> impl Future<Output = Answered> + use<F> {
        let (tell, answer) = bounded(1);
        if let Some(send) = self.send.clone() {
            self.last_call += 1;
            let id = self.last_call;
            self.waiting.insert(id, Waiting::Caller(tell));
            cx.background_spawn(async move {
                let line = encode(&ClientMsg::Call { id, call: make() });
                let _ = send.send(line).await;
            })
            .detach();
        }
        async move { answer.recv().await.unwrap_or(Err(CallFailed::Offline)) }
    }

    /// Where agents worked lately, as of the last look.
    pub(crate) fn recent(&self) -> Option<&[Recent]> {
        if self.search == Some(true) {
            self.recent.as_deref()
        } else {
            Some(&[])
        }
    }

    /// `StoreEvent::Recent` says when it is done.
    pub(crate) fn look_for_projects(&mut self) {
        if self.search == Some(true) {
            self.ask(Call::Recent, Waiting::Recent);
        }
    }

    /// Whether an answer to that is still to come.
    pub(crate) fn is_looking(&self) -> bool {
        self.waiting.values().any(|w| matches!(w, Waiting::Recent))
    }

    fn reset_recent(&mut self) {
        self.waiting.retain(|_, w| !matches!(w, Waiting::Recent));
        self.recent = None;
    }

    /// `None` until the daemon said something about them.
    pub fn phones(&self) -> Option<&Phones> {
        self.phones.as_ref()
    }

    /// The only watch of this window: the daemon ends the one before when another comes. It answers when something is
    /// different from what is known here.
    fn watch_phones(&mut self) {
        let known = self.phones.clone();
        let call = PhoneCall::Watch { known };
        self.ask(Call::Phone { call }, Waiting::Phones);
    }

    /// `StoreEvent::Draft` brings the answer. `false`: there is no connection, so none comes.
    pub(crate) fn draft(
        &mut self,
        place: Place,
        call: Call,
        news: impl FnOnce(Answered) -> DraftNews + 'static,
    ) -> bool {
        self.ask(call, Waiting::Draft(place, Box::new(news)))
    }

    /// The person agreed to stop what runs under an older daemon, and to the upgrade of its data.
    pub fn restart_daemon(&self) {
        let _ = self.restart.try_send(());
    }

    #[cfg(unix)]
    pub(crate) fn retry_remote(&self) {
        if self.is_remote() && matches!(self.link, Link::Down(_)) {
            let _ = self.restart.try_send(());
        }
    }

    /// The thread's transcript, kept up to date for as long as somebody holds it.
    pub fn conversation(
        &mut self,
        thread: ThreadId,
        cx: &mut Context<Self>,
    ) -> Entity<Conversation> {
        if let Some(open) = self.open.get(&thread).and_then(WeakEntity::upgrade) {
            return open;
        }
        let store = cx.weak_entity();
        let conversation = cx.new(|cx| Conversation::new(thread, store, cx));
        self.open.insert(thread, conversation.downgrade());
        self.ask(Call::Open { thread }, Waiting::Open(thread));
        conversation
    }

    /// What the program of a call that runs prints, for as long as somebody holds it.
    pub fn output(&mut self, of: Follow, cx: &mut Context<Self>) -> Entity<Output> {
        if let Some(output) = self.outputs.get(&of).and_then(WeakEntity::upgrade) {
            return output;
        }
        let store = cx.weak_entity();
        let output = cx.new(|cx| Output::new(of, store, cx));
        self.outputs.insert(of, output.downgrade());
        drop(self.call(Call::Follow(of)));
        output
    }

    /// Nobody holds it any more.
    pub(crate) fn unfollow(&mut self, of: Follow) {
        let output = self.outputs.get(&of);
        if output.is_some_and(|output| output.upgrade().is_none()) {
            self.outputs.remove(&of);
            drop(self.call(Call::Unfollow(of)));
        }
    }

    fn ask(&mut self, call: Call, waiting: Waiting) -> bool {
        let Some(send) = &self.send else {
            return false;
        };
        self.last_call += 1;
        let id = self.last_call;
        let listening = match call {
            Call::Listen => self.listening.or(Some(id)),
            Call::StopListening { .. } => None,
            _ => self.listening,
        };
        if send
            .try_send(encode(&ClientMsg::Call { id, call }))
            .is_err()
        {
            return false;
        }
        self.listening = listening;
        self.waiting.insert(id, waiting);
        true
    }

    pub(crate) fn receive(&mut self, batch: Vec<Event>, cx: &mut Context<Self>) {
        let mut changed = Vec::new();
        for event in batch {
            let what = match event {
                Event::Met { build, log } => {
                    (self.build, self.log) = (build, log);
                    None
                }
                Event::Up { send } => {
                    self.send = Some(send);
                    self.link = Link::Online;
                    if self.foreground {
                        cx.set_global(Unplugged(false));
                    }
                    self.programs.clear();
                    self.checks.clear();
                    self.ask(Call::Watch, Waiting::Watch);
                    self.watch_phones();
                    if let Some(since) = self.away {
                        drop(self.call(Call::Away { since }));
                    }
                    let open: Vec<ThreadId> = self.open.keys().copied().collect();
                    for thread in open {
                        self.ask(Call::Open { thread }, Waiting::Open(thread));
                        // What comes before the old snapshot may not come before the new one.
                        self.with_open(thread, cx, |open, _| open.asked_older = true);
                    }
                    let outputs: Vec<Follow> = self.outputs.keys().copied().collect();
                    for of in outputs {
                        drop(self.call(Call::Follow(of)));
                    }
                    Some(StoreEvent::Link)
                }
                Event::Down(down) => {
                    if self.is_remote() && matches!(&self.link, Link::Down(last) if *last == down) {
                        continue;
                    }
                    self.send = None;
                    self.checks.clear();
                    self.listening = None;
                    self.wanted.clear();
                    self.link = Link::Down(down);
                    if self.foreground {
                        cx.set_global(Unplugged(true));
                    }
                    // A new connection asks for the rest again.
                    for waiting in std::mem::take(&mut self.waiting).into_values() {
                        match waiting {
                            Waiting::Draft(place, news) => {
                                let news = news(Err(CallFailed::Unanswered));
                                cx.emit(StoreEvent::Draft(place, Box::new(news)));
                            }
                            Waiting::Caller(tell)
                            | Waiting::Hear(_, tell)
                            | Waiting::Picture(_, tell) => {
                                let _ = tell.try_send(Err(CallFailed::Unanswered));
                            }
                            Waiting::Watch
                            | Waiting::Recent
                            | Waiting::Phones
                            | Waiting::Open(_)
                            | Waiting::Older(_) => {}
                        }
                    }
                    self.phones = None;
                    Some(StoreEvent::Link)
                }
                Event::Message(msg) => self.apply(*msg, &mut changed, cx),
            };
            changed.extend(what);
        }
        if changed.contains(&StoreEvent::Accounts) {
            self.name_again();
        }
        #[cfg(unix)]
        if changed.contains(&StoreEvent::Accounts) || changed.contains(&StoreEvent::Projects) {
            self.search_revision += 1;
        }
        #[cfg(unix)]
        if changed.contains(&StoreEvent::Link) || changed.contains(&StoreEvent::Features) {
            self.placement_revision += 1;
        }
        if changed.contains(&StoreEvent::Recent) && self.recent.is_none() {
            self.look_for_projects();
        }
        for event in [
            StoreEvent::Link,
            StoreEvent::Features,
            StoreEvent::Accounts,
            StoreEvent::Projects,
            StoreEvent::Threads,
            StoreEvent::Programs,
            StoreEvent::QuickRepliesChanged,
            StoreEvent::Recent,
            StoreEvent::Phones,
        ] {
            if changed.contains(&event) {
                cx.emit(event);
            }
        }
        if !changed.is_empty() {
            cx.notify();
        }
    }

    fn apply(
        &mut self,
        msg: ServerMsg,
        changed: &mut Vec<StoreEvent>,
        cx: &mut Context<Self>,
    ) -> Option<StoreEvent> {
        match msg {
            ServerMsg::QuickRepliesChanged => Some(StoreEvent::QuickRepliesChanged),
            ServerMsg::Off(off) => {
                if off.contains(&Feature::NextPrompt) {
                    for thread in self.threads.values_mut() {
                        thread.suggestion = None;
                    }
                }
                self.off = off;
                Some(StoreEvent::Features)
            }
            ServerMsg::Releases(list) => {
                if list == self.releases {
                    return None;
                }
                self.releases = list;
                Some(StoreEvent::Features)
            }
            ServerMsg::TranslationFlags(flags) => {
                self.translation = flags;
                Some(StoreEvent::Features)
            }
            ServerMsg::Search(search) => {
                self.search = Some(search);
                self.reset_recent();
                Some(StoreEvent::Recent)
            }
            ServerMsg::InWorktrees(on) => {
                self.in_worktrees = on;
                Some(StoreEvent::Projects)
            }
            ServerMsg::Skills(skills) => {
                self.skills = skills;
                Some(StoreEvent::Features)
            }
            ServerMsg::Account(account) => {
                if self.search == Some(true)
                    && chosen(&account) != self.accounts.get(&account.id).and_then(chosen)
                {
                    self.reset_recent();
                    changed.push(StoreEvent::Recent);
                }
                self.accounts.insert(account.id, account);
                Some(StoreEvent::Accounts)
            }
            ServerMsg::Project(project) => {
                self.projects.insert(project.id, project);
                self.name_again();
                Some(StoreEvent::Projects)
            }
            ServerMsg::ProjectGone(project) => {
                self.projects.remove(&project);
                self.name_again();
                Some(StoreEvent::Projects)
            }
            ServerMsg::Thread(thread) => {
                #[cfg(unix)]
                if self.threads.get(&thread.id).is_none_or(|old| {
                    old.order() != thread.order()
                        || old.title != thread.title
                        || old.project != thread.project
                        || old.config.account != thread.config.account
                }) {
                    self.search_revision += 1;
                }
                self.threads.insert(thread.id, thread);
                Some(StoreEvent::Threads)
            }
            ServerMsg::Interrupted(left) => {
                self.interrupted = left;
                Some(StoreEvent::Threads)
            }
            ServerMsg::Program { thread, runs } => {
                if runs {
                    self.programs.insert(thread);
                } else {
                    self.programs.remove(&thread);
                }
                Some(StoreEvent::Programs)
            }
            ServerMsg::RemoteChecks(checks) => {
                self.checks.extend(checks);
                Some(StoreEvent::Programs)
            }
            ServerMsg::SoundLevel { listen, level } => {
                if self.listening == Some(listen) {
                    cx.emit(StoreEvent::SoundLevel(level));
                }
                None
            }
            ServerMsg::Draft { place, prompt } => {
                #[cfg(unix)]
                if matches!(place, Place::NewIn(_)) {
                    self.placement_revision += 1;
                }
                cx.emit(StoreEvent::Draft(
                    place,
                    Box::new(DraftNews::Changed(prompt)),
                ));
                None
            }
            ServerMsg::Change(change) => {
                self.with_open(change.thread, cx, |open, cx| open.apply(change, cx));
                None
            }
            ServerMsg::Append(append) => {
                let thread = append.thread;
                if self.with_open(thread, cx, |open, cx| open.append(append, cx)) == Some(false) {
                    self.ask(Call::Open { thread }, Waiting::Open(thread));
                }
                None
            }
            ServerMsg::Subagents(news) => {
                self.with_open(news.thread, cx, |open, cx| open.subagents(news, cx));
                None
            }
            ServerMsg::Printed(news) => {
                if let Some(output) = self.outputs.get(&news.of) {
                    let _ = output.update(cx, |output, cx| output.printed(&news, cx));
                }
                None
            }
            ServerMsg::Unsent(news) => {
                self.with_open(news.thread, cx, |_, cx| {
                    cx.emit(ConversationEvent::Unsent(news))
                });
                None
            }
            ServerMsg::Albums(news) => {
                self.with_open(news.thread, cx, |open, cx| open.albums(news, cx));
                None
            }
            ServerMsg::Link(saved) => {
                if let Some(list) = &mut self.links {
                    if let Some(slot) = list.iter_mut().find(|l| l.id == saved.id) {
                        *slot = saved;
                    } else {
                        list.insert(0, saved);
                    }
                    list.sort_by(|a, b| {
                        a.archived
                            .cmp(&b.archived)
                            .then_with(|| b.updated_at.cmp(&a.updated_at))
                            .then_with(|| b.id.cmp(&a.id))
                    });
                    self.links_inbox = list.iter().filter(|l| !l.archived).count() as u64;
                }
                Some(StoreEvent::Links)
            }
            ServerMsg::LinkGone(id) => {
                if let Some(list) = &mut self.links {
                    list.retain(|l| l.id != id);
                    self.links_inbox = list.iter().filter(|l| !l.archived).count() as u64;
                }
                Some(StoreEvent::Links)
            }
            ServerMsg::LinksInbox(count) => {
                self.links_inbox = count;
                Some(StoreEvent::Links)
            }
            ServerMsg::LinkSync(status) => {
                self.link_sync = status;
                Some(StoreEvent::Links)
            }
            ServerMsg::Reply { id, result } => {
                match (self.waiting.remove(&id)?, result) {
                    (Waiting::Watch, Ok(Reply::Shell(shell))) => {
                        self.replace(shell, changed);
                        changed.extend([StoreEvent::Accounts, StoreEvent::Projects]);
                        return Some(StoreEvent::Threads);
                    }
                    (Waiting::Recent, Ok(Reply::Recent(found))) => {
                        self.recent = Some(found);
                        return Some(StoreEvent::Recent);
                    }
                    (Waiting::Phones, Ok(Reply::Phones(phones))) => {
                        self.phones = Some(phones);
                        self.watch_phones();
                        self.check_away(cx);
                        return Some(StoreEvent::Phones);
                    }
                    (Waiting::Open(thread), Ok(Reply::Opened(transcript))) => {
                        self.with_open(thread, cx, |open, cx| open.opened(Ok(transcript), cx));
                    }
                    (Waiting::Open(thread), Err(error)) => {
                        self.with_open(thread, cx, |open, cx| open.opened(Err(error), cx));
                    }
                    (Waiting::Older(thread), Ok(Reply::Older(page))) => {
                        self.with_open(thread, cx, |open, cx| open.prepend(page, cx));
                    }
                    (Waiting::Older(thread), Err(error)) => {
                        self.with_open(thread, cx, |open, cx| open.refused_older(error, cx));
                    }
                    (Waiting::Draft(place, news), result) => {
                        let news = news(result.map_err(CallFailed::Refused));
                        cx.emit(StoreEvent::Draft(place, Box::new(news)));
                    }
                    (Waiting::Caller(tell), result) => {
                        if result.is_err() && self.listening == Some(id) {
                            self.listening = None;
                        }
                        let _ = tell.try_send(result.map_err(CallFailed::Refused));
                    }
                    (Waiting::Hear(listen, tell), result) => {
                        if self.listening == Some(listen) {
                            self.listening = None;
                        }
                        let _ = tell.try_send(result.map_err(CallFailed::Refused));
                    }
                    (Waiting::Picture(_, tell), result) => {
                        let _ = tell.try_send(result.map_err(CallFailed::Refused));
                        self.ask_for_pictures();
                    }
                    (
                        Waiting::Watch
                        | Waiting::Recent
                        | Waiting::Phones
                        | Waiting::Open(_)
                        | Waiting::Older(_),
                        _,
                    ) => {}
                }
                None
            }
            // Only the link sees these.
            ServerMsg::Welcome { .. } | ServerMsg::Refused { .. } | ServerMsg::Stopping => None,
        }
    }

    fn replace(&mut self, shell: Shell, changed: &mut Vec<StoreEvent>) {
        let accounts: BTreeMap<_, _> = shell.accounts.into_iter().map(|a| (a.id, a)).collect();
        let before = self.accounts.values().filter_map(chosen);
        let after = accounts.values().filter_map(chosen);
        if self.search != shell.search
            || (shell.search == Some(true) && (self.recent.is_none() || before.ne(after)))
        {
            self.reset_recent();
            changed.push(StoreEvent::Recent);
        }
        self.off = shell.off;
        self.translation = shell.translation;
        self.releases = shell.releases;
        changed.push(StoreEvent::Features);
        self.search = shell.search;
        self.in_worktrees = shell.in_worktrees;
        self.skills = shell.skills;
        self.accounts = accounts;
        self.projects = shell.projects.into_iter().map(|p| (p.id, p)).collect();
        self.threads = shell.threads.into_iter().map(|t| (t.id, t)).collect();
        self.interrupted = shell.interrupted;
        self.links_inbox = shell.links_inbox;
        self.known = true;
    }

    fn with_open<R>(
        &mut self,
        thread: ThreadId,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Conversation, &mut Context<Conversation>) -> R,
    ) -> Option<R> {
        self.open.get(&thread)?.update(cx, act).ok()
    }

    fn closed(&mut self, thread: ThreadId) {
        // Somebody else may have opened it again in the meantime.
        if self
            .open
            .get(&thread)
            .is_some_and(|open| open.upgrade().is_none())
        {
            self.open.remove(&thread);
            drop(self.call(Call::Close { thread }));
        }
    }
}

/// One open thread. Hold it for as long as it is shown.
pub struct Conversation {
    thread: ThreadId,
    loaded: Loaded,
    /// Or all of it.
    asked_older: bool,
    missing: Option<String>,
    store: WeakEntity<Store>,
    /// `None` for a document.
    _closed: Option<Subscription>,
}

pub(crate) enum Loaded {
    /// Also after the connection is lost before the answer.
    Not,
    Ready(Box<Transcript>),
    Failed(CallError),
}

/// What to draw again. The new state is already in the conversation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ConversationEvent {
    /// Anything can be different, or it could not be opened.
    Reset,
    /// Exactly what the daemon said, live state aside.
    Changed(Change),
    /// The end of a running text.
    Appended(Append),
    /// What became different in the list of subagents.
    Subagents(Subagents),
    /// What became different in the list of pictures, which is in the conversation already.
    Albums,
    Unsent(bc_proto::Unsent),
    /// Older turns came in front of the ones that were there.
    Prepended {
        turns: usize,
        items: usize,
    },
}

impl EventEmitter<ConversationEvent> for Conversation {}

impl Conversation {
    fn new(thread: ThreadId, store: WeakEntity<Store>, cx: &mut Context<Self>) -> Self {
        let closed = cx.on_release(|this, cx| {
            let thread = this.thread;
            let _ = this.store.update(cx, |store, _| store.closed(thread));
        });
        Self {
            thread,
            loaded: Loaded::Not,
            asked_older: false,
            missing: None,
            store,
            _closed: Some(closed),
        }
    }

    /// No thread, but a text that reads as an answer does.
    pub fn document() -> Self {
        Self {
            thread: ThreadId(0),
            loaded: Loaded::Not,
            asked_older: false,
            missing: None,
            store: WeakEntity::new_invalid(),
            _closed: None,
        }
    }

    pub fn set_document(&mut self, text: String, cx: &mut Context<Self>) {
        let item = Item {
            id: ItemId(1),
            turn: None,
            at: 0,
            ended: None,
            status: Status::Done,
            content: Content::Text(text),
            parts: vec![],
        };
        if self
            .transcript()
            .is_some_and(|old| old.page.items == [item.clone()])
        {
            return;
        }
        let mut document = Transcript::default();
        document.page.items.push(item);
        self.opened(Ok(document), cx);
    }

    pub fn thread(&self) -> ThreadId {
        self.thread
    }

    /// Why the turns before the first one are not shown.
    pub fn missing(&self) -> Option<&str> {
        self.missing.as_deref()
    }

    pub(crate) fn loaded(&self) -> &Loaded {
        &self.loaded
    }

    pub fn transcript(&self) -> Option<&Transcript> {
        match &self.loaded {
            Loaded::Ready(transcript) => Some(transcript),
            Loaded::Not | Loaded::Failed(_) => None,
        }
    }

    /// Asks for the turns before the first one. Does nothing when there are none, or after it asked once.
    pub fn load_older(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.transcript().and_then(|t| t.page.more) else {
            return;
        };
        if !std::mem::replace(&mut self.asked_older, true) {
            let thread = self.thread;
            let call = Call::Older { thread, before };
            let asked = self
                .store
                .update(cx, |store, _| store.ask(call, Waiting::Older(thread)));
            self.asked_older = asked.unwrap_or(false);
        }
    }

    fn opened(&mut self, result: Result<Transcript, CallError>, cx: &mut Context<Self>) {
        self.loaded = result.map_or_else(Loaded::Failed, |t| Loaded::Ready(t.into()));
        self.asked_older = false;
        self.missing = None;
        self.tell(ConversationEvent::Reset, cx);
    }

    fn refused_older(&mut self, error: CallError, cx: &mut Context<Self>) {
        self.missing = Some(error.message);
        self.tell(ConversationEvent::Reset, cx);
    }

    fn apply(&mut self, change: Change, cx: &mut Context<Self>) {
        if let Loaded::Ready(transcript) = &mut self.loaded {
            transcript.apply(change.clone());
            self.tell(ConversationEvent::Changed(change), cx);
        }
    }

    fn subagents(&mut self, news: Subagents, cx: &mut Context<Self>) {
        let Loaded::Ready(transcript) = &mut self.loaded else {
            return;
        };
        let status = |s: &Subagent| Subagent::find(&transcript.subagents, s.id).map(|s| s.status);
        let counts = !news.removed.is_empty()
            || (news.changed.iter()).any(|new| status(new) != Some(new.status));
        news.clone().apply(&mut transcript.subagents);
        cx.emit(ConversationEvent::Subagents(news));
        // Many at work change their lines all the time. Only who shows them draws that, and hears it as an event.
        if counts {
            cx.notify();
        }
    }

    fn albums(&mut self, news: Albums, cx: &mut Context<Self>) {
        if let Loaded::Ready(transcript) = &mut self.loaded {
            news.apply(&mut transcript.albums);
            self.tell(ConversationEvent::Albums, cx);
        }
    }

    /// `false` when it does not continue what is here.
    fn append(&mut self, append: Append, cx: &mut Context<Self>) -> bool {
        let Loaded::Ready(transcript) = &mut self.loaded else {
            // The snapshot on its way has this text too.
            return true;
        };
        let continues = transcript.append(&append).is_ok();
        if continues {
            self.tell(ConversationEvent::Appended(append), cx);
        } else {
            self.loaded = Loaded::Not;
        }
        continues
    }

    fn prepend(&mut self, page: Page, cx: &mut Context<Self>) {
        self.asked_older = false;
        if let Loaded::Ready(transcript) = &mut self.loaded {
            let (turns, items) = (page.turns.len(), page.items.len());
            transcript.prepend(page);
            self.tell(ConversationEvent::Prepended { turns, items }, cx);
        }
    }

    fn tell(&mut self, event: ConversationEvent, cx: &mut Context<Self>) {
        cx.emit(event);
        cx.notify();
    }
}

#[cfg(test)]
impl Store {
    pub(crate) fn fake_connecting() -> (Self, smol::channel::Receiver<()>) {
        let (restart, requests) = bounded(1);
        (
            Self::with(None, restart, Task::ready(()), Task::ready(())),
            requests,
        )
    }

    pub(crate) fn fake_remote(&mut self, label: &str) {
        self.remote = Some(label.into());
    }

    /// Connected to nobody. Returns what it sends, apart from what it asks at once. Answer with `reply`, push with `push`.
    pub(crate) fn fake(
        shell: Shell,
        cx: &mut Context<Self>,
    ) -> (Self, smol::channel::Receiver<Vec<u8>>) {
        let (send, sent) = smol::channel::unbounded();
        let (mut store, _) = Self::fake_connecting();
        store.receive(vec![Event::Up { send }], cx);
        let (id, call) = next_call(&sent);
        assert_eq!(call, Call::Watch);
        assert_eq!(next_watch(&sent), None);
        store.reply(id, Ok(Reply::Shell(shell)), cx);
        if store.search == Some(true) {
            let (id, call) = next_call(&sent);
            assert_eq!(call, Call::Recent);
            store.reply(id, Ok(Reply::Recent(vec![])), cx);
        }
        (store, sent)
    }

    pub(crate) fn push(&mut self, msg: ServerMsg, cx: &mut Context<Self>) {
        self.receive(vec![Event::Message(Box::new(msg))], cx);
    }

    /// Answers the one watch of phones that there has to be.
    pub(crate) fn say_phones(&mut self, phones: Phones, cx: &mut Context<Self>) {
        let watches = self.waiting.iter();
        let mut watches = watches.filter(|(_, waiting)| matches!(waiting, Waiting::Phones));
        let (Some((&id, _)), None) = (watches.next(), watches.next()) else {
            panic!("not one watch");
        };
        self.reply(id, Ok(Reply::Phones(phones)), cx);
    }

    pub(crate) fn reply(
        &mut self,
        id: u64,
        result: Result<Reply, CallError>,
        cx: &mut Context<Self>,
    ) {
        self.push(ServerMsg::Reply { id, result }, cx);
    }
}

/// The next call that a `Store::fake` made, apart from background requests for phones and quick replies.
#[cfg(test)]
pub(crate) fn next_call(sent: &smol::channel::Receiver<Vec<u8>>) -> (u64, Call) {
    loop {
        match any_call(sent) {
            (_, Call::QuickReplies { .. }) => {}
            (
                _,
                Call::Phone {
                    call: PhoneCall::Watch { .. },
                },
            ) => {}
            other => return other,
        }
    }
}

/// What a `Store::fake` knew of phones when it next asked for news of them.
#[cfg(test)]
pub(crate) fn next_watch(sent: &smol::channel::Receiver<Vec<u8>>) -> Option<Phones> {
    loop {
        if let Call::Phone {
            call: PhoneCall::Watch { known },
        } = any_call(sent).1
        {
            return known;
        }
    }
}

#[cfg(test)]
pub(crate) fn any_call(sent: &smol::channel::Receiver<Vec<u8>>) -> (u64, Call) {
    match serde_json::from_slice(&sent.try_recv().unwrap()).unwrap() {
        ClientMsg::Call { id, call } => (id, call),
        other => panic!("not a call: {other:?}"),
    }
}

#[cfg(test)]
mod tests;
