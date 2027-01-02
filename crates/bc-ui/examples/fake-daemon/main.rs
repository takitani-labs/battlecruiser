//! Stands in for the daemon while working on the window: made-up threads that show every kind of row, and an agent
//! that answers with canned text. It keeps nothing.
//!
//! BATTLECRUISER_HOME=/some/empty/dir cargo run -p bc-ui --example fake-daemon -- [--threads N] [--rows N]
//!     [--folders N] [--subagents N] [--pictures N] [--bare] [--no-accounts] [--agents] [--hurry] [--busy] [--picture FILE]
//!     [--first-run] [--new-accounts N] [--phone on|blocked] [--phones N] [--here N] [--visits SECONDS]
//!     [--code-lasts SECONDS] [--sessions N] [--sessions-take SECONDS] [--closed N] [--snoozed N] [--tabs N] [--tabs-take SECONDS]
//!     [--mute] [--newer N] [--stopped N] [--project-grid PROJECTSxTHREADS]
//!
//! `--threads 0` leaves the projects, `--bare` only the accounts. With `--agents` there are fifteen accounts of eight
//! agents, and threads of Codex in every state. Thread 11 stops only by force. A message with "full disk" can't start
//! in a worktree. With `--hurry` the agent answers in a second. Thread 12 has a subagent in each state. Thread 13 has a
//! hundred, or as many as `--subagents` says, of which 50 run. With `--busy` those that run go on: one of thread 12 is
//! taken back after 10 seconds, and one ends after 20. Thread 4 has work that runs on, in every state, and with
//! `--busy` its last command ends after 40. `--picture` only writes a screenshot to paste. The message
//! "refuse" is refused. `--phones` are paired, and 12 seconds after a pairing code was asked for one more is, unless the
//! code lasts less. With `--phone on` the first of them are connected, as many as `--here` says, and with `--visits` the
//! last one comes and goes that often. With `--first-run` the person has chosen nothing yet. `--new-accounts N` adds N
//! undecided accounts across the agents. Thread 8 has a picture of every kind, and all that can be wrong with one. The
//! agent of thread 21 took 700, or as many as `--pictures` says, and with `--busy` one more every two seconds.
//! Thread 22 has several pages of prompts, including pictures and unsent text.
//! The agent of thread 3 opened threads 19, 28 and 37.
//! There are 40 sessions to continue, or as many as `--sessions` says, and to list them or to read one takes as long as
//! `--sessions-take` says. `--closed` threads were closed, the ones used longest ago, and the `--snoozed` ones after them
//! were snoozed.
//!
//! `--project-grid 200x50` adds 200 projects with 50 threads each, all older than the other threads. With `200x0` the
//! projects are empty.
//!
//! Chrome lists 24 tabs or `--tabs N`, after `--tabs-take SECONDS`. The archive is slow and the blank tab has no text.
//!
//! The microphone always hears the same words. With `--mute` no program is there to write them down.
//!
//! `--newer N` gives the window notes for N newer versions. Without it there are none.
//!
//! With `--stopped N` a daemon went down while N agents worked, and the window asks which of them go on. The first of them
//! can't.
//!
//! Thread 9 names a file of each kind.
//! Thread 1 has a shell, thread 2 an editor in its shell, and the folder of thread 4 is gone. A shell knows `colors`,
//! `vim`, `flood`, which draws all the time until Ctrl+C, and `exit`.

mod albums;
mod busy;
mod changes;
mod data;
mod documents;
mod links;
mod phones;
mod pictures;
mod sent;
mod shells;
mod tabs;
mod voice;

use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::*;
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, sleep};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct World {
    off: BTreeSet<Feature>,
    releases: Vec<Release>,
    replies: Vec<QuickReply>,
    search: Option<bool>,
    in_worktrees: bool,
    skills: Vec<SkillSetup>,
    accounts: Vec<Account>,
    /// Somebody tried to.
    signed_in: BTreeSet<AccountId>,
    projects: Vec<Project>,
    threads: HashMap<ThreadId, Thread>,
    interrupted: BTreeSet<ThreadId>,
    transcripts: HashMap<ThreadId, Transcript>,
    /// The text behind `Item::parts`, by item.
    bodies: HashMap<ItemId, Vec<String>>,
    /// What still runs and prints.
    programs: HashMap<ItemId, data::work::Program>,
    drafts: HashMap<Place, Draft>,
    unsent: HashMap<Place, Vec<PromptEntry>>,
    shells: HashMap<ThreadId, shells::Shell>,
    /// The file and its version for lists, in base64.
    pictures: HashMap<PictureId, (String, Option<String>)>,
    last_id: i64,
    /// What `ListFolder` pretends to find, besides what is there.
    folders: usize,
    /// The versions for lists that a window handed over later.
    small: HashMap<PictureId, String>,
    /// How many thread 13 has.
    subagents: usize,
    /// How many thread 21 has.
    shots: usize,
    hurry: bool,
    clients: HashMap<thread::ThreadId, Client>,
    door: phones::Door,
    past: data::past::Past,
    tabs: tabs::Tabs,
    links: links::Links,
    voice: voice::Voice,
    agent_hint: AgentHint,
    translation: Translation,
}

struct Client {
    send: Sender<Vec<u8>>,
    watches: bool,
    open: BTreeSet<ThreadId>,
    /// With what it was sent last.
    follows: HashMap<Follow, Option<(u64, String)>>,
}

/// Turns in one page.
const PAGE: usize = 20;

fn releases(count: usize) -> Vec<Release> {
    let Version(major, minor, _) = Version::OURS;
    let sample = r#"## Reading files

- Click a path like src/main.rs to read it beside the conversation.
- Press `Esc` to go back.

See [the guide](https://github.com/takitani-labs/battlecruiser) for details.

```rust
fn main() {
    println!("Hello");
}
```
"#;
    (1..=count)
        .rev()
        .map(|n| {
            let mut notes = sample.to_owned();
            if n == 1 {
                notes.push_str("\n## Keyboard shortcuts\n\n");
                for key in 'A'..='Z' {
                    let idea =
                        format!("- Press `{key}` to jump to the next file starting with {key}.\n");
                    notes.push_str(&idea);
                }
            }
            Release {
                version: Version(major, minor + n as u32, 0),
                notes,
            }
        })
        .collect()
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1)?.parse().ok()
    };
    if let Some(at) = args.iter().position(|a| a == "--picture") {
        let (Some(file), Some(png)) = (args.get(at + 1), pictures::draw(1, false)) else {
            eprintln!("--picture needs a file");
            std::process::exit(1);
        };
        return std::fs::write(file, png);
    }
    let Some(home) = std::env::var_os(home::HOME_VAR).map(std::path::PathBuf::from) else {
        eprintln!("set {} to a directory of your own", home::HOME_VAR);
        std::process::exit(1);
    };
    let has = |name: &str| args.iter().any(|a| a == name);
    // One of them is continued from a session.
    let threads = number("--threads").unwrap_or(40);
    let mut world = data::world(
        threads - usize::from(threads > 1),
        number("--rows").unwrap_or(400),
        number("--folders").unwrap_or(0),
        number("--subagents").unwrap_or(100),
        number("--pictures").unwrap_or(700),
        has("--bare"),
        has("--agents"),
    );
    data::setup(
        &mut world,
        has("--first-run"),
        number("--new-accounts").unwrap_or(0),
    );
    if has("--no-accounts") {
        world.accounts.clear();
    }
    if has("--agents") && !world.threads.is_empty() {
        data::acp::add(&mut world, number("--rows").unwrap_or(400));
    }
    world.tabs = tabs::Tabs::new(
        number("--tabs").unwrap_or(24),
        number("--tabs-take").unwrap_or(0) as u64,
    );
    world.links = links::Links::sample(now());
    world.past = data::past::Past::new(
        &world.accounts,
        number("--sessions").unwrap_or(40),
        number("--sessions-take").unwrap_or(0) as u64,
    );
    if !world.threads.is_empty() {
        data::past::some(&mut world);
    }
    if let Some(at) = args.iter().position(|a| a == "--project-grid") {
        let Some((projects, threads)) = args.get(at + 1).and_then(|size| data::grid::size(size))
        else {
            eprintln!("--project-grid needs a size such as 200x50");
            std::process::exit(1);
        };
        if world.accounts.is_empty() {
            eprintln!("--project-grid needs accounts, so leave out --no-accounts");
            std::process::exit(1);
        }
        data::grid::add(&mut world, projects, threads);
    }
    tuck_away(
        &mut world,
        number("--closed").unwrap_or(0),
        number("--snoozed").unwrap_or(0),
    );
    let idle = world.threads.values_mut();
    let idle = idle.filter(|t| t.state == State::Idle && t.is_open());
    let mut idle: Vec<_> = idle.collect();
    idle.sort_by_key(|t| t.id);
    for thread in idle.into_iter().take(number("--stopped").unwrap_or(0)) {
        thread.state = State::Failed;
        thread.unseen = true;
        world.interrupted.insert(thread.id);
    }
    world.releases = releases(number("--newer").unwrap_or(0));
    world.hurry = has("--hurry");
    world.voice.mute = has("--mute");
    let access = args.iter().skip_while(|a| *a != "--phone").nth(1);
    world.door = phones::Door::new(
        access.map_or("off", String::as_str),
        number("--phones").unwrap_or(0) as i64,
        number("--here").unwrap_or(0) as i64,
        number("--code-lasts").unwrap_or(300) as Millis * 1000,
    );
    let world = Arc::new(Mutex::new(world));
    if let Some(seconds) = number("--visits") {
        let world = world.clone();
        let every = Duration::from_secs(seconds.max(1) as u64);
        thread::spawn(move || phones::visit(&world, every));
    }
    if has("--busy") {
        let world = world.clone();
        thread::spawn(move || busy::go_on(&world));
    }
    thread::spawn({
        let world = world.clone();
        move || data::acp::last_words(&world)
    });
    let ends = has("--busy");
    thread::spawn({
        let world = world.clone();
        move || data::work::go_on(&world, ends)
    });
    let socket = home::socket(&home);
    std::fs::create_dir_all(&home)?;
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    println!("listening on {}", socket.display());
    for stream in listener.incoming() {
        let world = world.clone();
        let stream = stream?;
        thread::spawn(move || serve(stream, &world));
    }
    Ok(())
}

/// The oldest of those that rest are closed, and the next ones snoozed.
fn tuck_away(world: &mut World, closed: usize, snoozed: usize) {
    let mut oldest: Vec<_> = world.threads.values_mut().collect();
    oldest.sort_by_key(|t| (t.state != State::Idle, t.returned));
    let mut oldest = oldest.into_iter();
    for (n, thread) in oldest.by_ref().take(closed).enumerate() {
        thread.unseen = false;
        let at = now() - 47 * 60_000 * (n as Millis + 1);
        thread.closed = Some(at);
        thread.highlights = [
            "Merged the fix, and every check passed on both machines after the second run",
            "Found that the retry ignored the header and waited twice",
            "Wrote a test that fails without the fix",
        ]
        .into_iter()
        .zip(1..)
        .take(n % 4)
        .map(|(text, ago)| Highlight {
            at: at - ago * 9 * 60_000,
            text: text.into(),
        })
        .collect();
        // As when one agent hands work to others: five of seven are not the person's own.
        if n % 7 > 1 {
            thread.opened_by = Some(ThreadId(1 + (n / 10 % 5) as i64));
        }
    }
    for (n, thread) in oldest.take(snoozed).enumerate() {
        thread.unseen = false;
        thread.snoozed = Some(now() - 11 * 60_000 * (n as Millis + 1));
    }
}

fn lock(world: &Arc<Mutex<World>>) -> MutexGuard<'_, World> {
    world.lock().unwrap_or_else(PoisonError::into_inner)
}

fn serve(stream: UnixStream, world: &Arc<Mutex<World>>) {
    let (send, outgoing) = channel::<Vec<u8>>();
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    thread::spawn(move || {
        for line in outgoing {
            if writer.write_all(&line).is_err() {
                break;
            }
        }
    });
    let client = thread::current().id();
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str(&line) else {
            break;
        };
        match message {
            // Repeating the build keeps the window from replacing us.
            ClientMsg::Hello { build, .. } => {
                let _ = send.send(encode(&ServerMsg::Welcome {
                    proto: PROTO,
                    build,
                }));
                let mut world = lock(world);
                let (watches, open) = (false, BTreeSet::new());
                world.clients.insert(
                    client,
                    Client {
                        send: send.clone(),
                        watches,
                        open,
                        follows: HashMap::new(),
                    },
                );
            }
            ClientMsg::Stop { .. } => std::process::exit(0),
            ClientMsg::HandOver { .. } => return,
            ClientMsg::Call {
                id,
                call: Call::Terminal { thread, call },
            } => shells::call(world, &send, id, thread, call),
            ClientMsg::Call {
                id,
                call: Call::Phone { call },
            } => phones::call(world, id, call),
            ClientMsg::Call {
                id,
                call:
                    call @ (Call::Listen
                    | Call::Hear
                    | Call::StopListening { .. }
                    | Call::WriteDown { .. }),
            } => {
                let mut world = lock(world);
                if world.off.contains(&Feature::Dictation) {
                    let result = Err(error(ErrorCode::Denied, "Dictation is off."));
                    let _ = send.send(encode(&ServerMsg::Reply { id, result }));
                } else {
                    voice::call(&mut world.voice, &send, id, call);
                }
            }
            ClientMsg::Call { id, call } => {
                let (world, send) = (world.clone(), send.clone());
                let pause = match &call {
                    Call::Tabs => lock(&world).tabs.delay,
                    Call::Sessions | Call::Continue { .. } => lock(&world).past.takes,
                    Call::SignIn { .. } => Duration::from_secs(4),
                    _ => changes::pause(&call),
                };
                let work = move || {
                    sleep(pause);
                    let mut state = lock(&world);
                    let slow = matches!(&call,Call::KeepTab {id} if id == tabs::ARCHIVE);
                    let (result, then) = state.call(client, call);
                    let line = encode(&ServerMsg::Reply { id, result });
                    if slow {
                        thread::spawn(move || {
                            sleep(Duration::from_secs(4));
                            let _ = send.send(line);
                        });
                    } else {
                        let _ = send.send(line);
                    }
                    drop(state);
                    if let Some((thread, prompt)) = then {
                        thread::spawn(move || answer(&world, thread, &prompt));
                    }
                };
                match pause.is_zero() {
                    true => work(),
                    false => drop(thread::spawn(work)),
                }
            }
        }
    }
    let mut world = lock(world);
    world.voice.stop(client);
    world.clients.remove(&client);
}

fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as Millis
}

/// A message that the agent will answer.
type Then = Option<(ThreadId, Prompt)>;

impl World {
    fn next_id(&mut self) -> i64 {
        self.last_id += 1;
        self.last_id
    }

    fn call(&mut self, client: thread::ThreadId, call: Call) -> (Result<Reply, CallError>, Then) {
        let Some(client) = self.clients.get_mut(&client) else {
            return (Err(not_found("client")), None);
        };
        let mut then = None;
        let result = match call {
            Call::MachineLoad => Ok(Reply::MachineLoad(bc_proto::machines::Load { cpus: 8, busy: 25., available: 8 << 30, total: 16 << 30 })),
            Call::TestDocker { .. } => Err(error(ErrorCode::Denied, "The sample daemon has no Docker connection.")),
            Call::CheckOn { .. } | Call::ExportThread { .. } | Call::ImportThread { .. } => Err(error(ErrorCode::Denied, "The sample daemon has no working tree.")),
            Call::Watch => {
                client.watches = true;
                for (thread, shell) in &self.shells {
                    let (thread, runs) = (*thread, shell.runs());
                    let line = encode(&ServerMsg::Program { thread, runs });
                    let _ = client.send.send(line);
                }
                Ok(Reply::Shell(Shell {
                    off: self.off.clone(),
                    translation: self.translation.flags(),
                    releases: self.releases.clone(),
                    accounts: self.accounts.clone(),
                    search: self.search,
                    in_worktrees: self.in_worktrees,
                    skills: self.skills.clone(),
                    projects: self.projects.clone(),
                    threads: self.threads.values().cloned().collect(),
                    interrupted: self.interrupted.clone(),
                    links_inbox: self.links.inbox_count(),
}))
            }
            Call::Switch { feature, on, stop } => {
                if feature == Feature::Terminal
                    && !on
                    && !self.off.contains(&feature)
                    && let Err(error) = self.end_shells(stop)
                {
                    return (Err(error), None);
                }
                let changed = if on {
                    self.off.remove(&feature)
                } else {
                    self.off.insert(feature)
                };
                if changed {
                    if !on && feature == Feature::Dictation {
                        self.voice.off();
                    }
                    if !on && feature == Feature::NextPrompt {
                        for thread in self.threads.values_mut() {
                            thread.suggestion = None;
                        }
                    }
                    if !on && feature == Feature::Phone {
                        self.allow_phones(false);
                    }
                    self.tell(ServerMsg::Off(self.off.clone()), None);
                }
                Ok(Reply::Done)
            }
            Call::QuickReplies { .. } => {
                let replies = if self.off.contains(&Feature::QuickReplies) {
                    vec![]
                } else {
                    self.replies.clone()
                };
                Ok(Reply::QuickReplies(replies))
            }
            Call::QuickReply { norm, action } => {
                if action == QuickReplyAction::Hide {
                    self.replies.retain(|r| r.norm != norm);
                } else if let Some(r) = self.replies.iter_mut().find(|r| r.norm == norm) {
                    r.pinned = action == QuickReplyAction::Pin;
                    self.replies.sort_by_key(|r| !r.pinned);
                }
                self.tell(ServerMsg::QuickRepliesChanged, None);
                Ok(Reply::Done)
            }
            Call::LookForAccounts => Ok(Reply::Done),
            // The first time nobody goes on in the browser.
            Call::SignIn { account } => match self.signed_in.insert(account) {
                true => Err(error(
                    ErrorCode::Internal,
                    "Nobody finished it in the browser.",
                )),
                false => Ok(Reply::Done),
            },
            Call::Choose { accounts, search } => {
                let mut choices: HashMap<_, _> = accounts.into_iter().collect();
                let changes: Vec<_> = self
                    .accounts
                    .iter()
                    .enumerate()
                    .filter_map(|(i, a)| {
                        let used = choices.remove(&a.id)?;
                        (a.used != Some(used)).then_some((i, used))
                    })
                    .collect();
                if !choices.is_empty() {
                    return (Err(not_found("account")), None);
                }
                for (i, used) in changes {
                    self.accounts[i].used = Some(used);
                    self.tell(ServerMsg::Account(self.accounts[i].clone()), None);
                }
                if self.search != Some(search) {
                    self.search = Some(search);
                    self.tell(ServerMsg::Search(search), None);
                }
                Ok(Reply::Done)
            }
            Call::SetDefault { account, choice } => {
                let Some(a) = self.accounts.iter_mut().find(|a| a.id == account && a.in_use()) else {
                    return (Err(not_found("account")), None);
                };
                match choice.apply(a) {
                    Err(error) => Err(error),
                    Ok(changed) => {
                        if changed {
                            let msg = ServerMsg::Account(a.clone());
                            self.tell(msg, None);
                        }
                        Ok(Reply::Done)
                    }
                }
            }
            Call::Start { ref config, .. } | Call::StartInteractive { ref config, .. } | Call::Configure { ref config, .. }
                if !self
                    .accounts
                    .iter()
                    .any(|a| a.id == config.account && a.in_use()) =>
            {
                Err(error(
                    ErrorCode::NotFound,
                    "This account is not in use. Choose it under Accounts first.",
                ))
            }
            Call::StartFor { .. } | Call::AnswerFor { .. } => Err(error(ErrorCode::Denied, "No agent runs here.")),
            Call::Open { thread } => match self.transcripts.get(&thread) {
                None => Err(not_found("thread")),
                Some(all) => {
                    client.open.insert(thread);
                    let page = match self.threads.contains_key(&thread) {
                        true => page(&all.page, i64::MAX),
                        false => Page {
                            turns: all.page.turns.clone(),
                            ..inside(&all.page, i64::MAX)
                        },
                    };
                    Ok(Reply::Opened(Transcript {
                        page,
                        live: all.live.clone(),
                        subagents: all.subagents.clone(),
                        albums: all.albums.clone(),
                    }))
                }
            },
            Call::Close { thread } => {
                client.open.remove(&thread);
                Ok(Reply::Done)
            }
            Call::Older { thread, before } => self
                .transcripts
                .get(&thread)
                .map(|t| match self.threads.contains_key(&thread) {
                    true => Reply::Older(page(&t.page, before)),
                    false => Reply::Older(inside(&t.page, before)),
                })
                .ok_or_else(|| not_found("thread")),
            Call::Body { item, part } => self
                .bodies
                .get(&item)
                .and_then(|parts| parts.get(part as usize))
                .cloned()
                .map(Reply::Body)
                .ok_or_else(|| {
                    data::work::no_body(self, item).unwrap_or_else(|| not_found("part"))
                }),
            Call::Follow(of) => {
                self.follow(thread::current().id(), of);
                Ok(Reply::Done)
            }
            Call::Unfollow(of) => {
                client.follows.remove(&of);
                Ok(Reply::Done)
            }
            Call::Start { request, project, config, prompt, was, worktree, approach }
            | Call::StartInteractive { request, project, config, prompt, was, worktree, approach } => {
                if worktree && let Err(error) = changes::cannot_start(&prompt) {
                    return (Err(error), None);
                }
                let Some(known) = self.projects.iter_mut().find(|p| p.id == project) else {
                    return (Err(not_found("project")), None);
                };
                known.config = Some(config.clone());
                let known = known.clone();
                self.save(Place::NewIn(project), was, Draft::default());
                let id = ThreadId(self.next_id());
                let words = prompt.words();
                let title = words.trim().lines().next().unwrap_or("Picture");
                let thread = Thread {
                    id,
                    project,
                    title: title.into(),
                    config,
                    state: State::Idle,
                    since: now(),
                    returned: now(),
                    unseen: false,
                    worktree: worktree.then(|| changes::new(title, &known.path)),
                    elsewhere: None,
                    closed: None,
                    snoozed: None,
                    highlights: vec![],
                    highlights_more: 0,
                    suggestion: None,
                    opened_by: None,
                    approach: approach.unwrap_or_else(|| self.skills[0].approach()),
                };
                self.threads.insert(id, thread);
                self.transcripts.insert(id, Transcript::default());
                self.tell(ServerMsg::Project(known), None);
                if let Some(unsent) = self.unsent.remove(&Place::NewIn(project)) {
                    self.unsent.insert(Place::Thread(id), unsent);
                }
                self.receive(id, request, &prompt);
                then = Some((id, prompt));
                Ok(Reply::Thread(id))
            }
            Call::Send {
                by: _,
                request,
                thread,
                prompt,
                account,
                was,
            } => {
                if self
                    .accounts
                    .iter()
                    .any(|a| a.id == account && a.used != Some(true))
                    && self.threads.get(&thread).is_some_and(|t| {
                        !matches!(t.state, State::Working | State::Approval | State::Question)
                    })
                {
                    return (
                        Err(error(
                            ErrorCode::NotFound,
                            "The account of this thread is not in use any more. Choose another one in the window.",
                        )),
                        None,
                    );
                }
                if prompt.text == "refuse" {
                    let why = "There is no room left on the disk.";
                    return (Err(error(ErrorCode::Internal, why)), None);
                }
                if self
                    .threads
                    .get(&thread)
                    .is_some_and(|t| t.config.account == account)
                {
                    self.save(Place::Thread(thread), was, Draft::default());
                    if self.receive(thread, request, &prompt) {
                        then = Some((thread, prompt));
                    }
                    Ok(Reply::Done)
                } else {
                    Err(error(
                        ErrorCode::OtherAccount,
                        "The thread runs on another account.",
                    ))
                }
            }
            Call::Resume { thread, go_on } => {
                if go_on && self.interrupted.len() > 1 && self.interrupted.first() == Some(&thread)
                {
                    let why = "The account of this thread is not in use any more. Choose another one in the window.";
                    return (Err(error(ErrorCode::NotFound, why)), None);
                }
                if !self.interrupted.remove(&thread) {
                    return (Err(error(ErrorCode::Gone, "No longer available.")), None);
                }
                if go_on {
                    let prompt = Prompt::from("Your turn was cut. Go on from there.".to_owned());
                    if self.receive(thread, RequestId::new_v4(), &prompt) {
                        then = Some((thread, prompt));
                    }
                }
                self.tell(ServerMsg::Interrupted(self.interrupted.clone()), None);
                Ok(Reply::Done)
            }
            Call::TakeBack { thread, request } => {
                let Some(t) = self.transcripts.get_mut(&thread) else {
                    return (Err(not_found("thread")), None);
                };
                let pending = &mut t.live.pending;
                let before = pending.len();
                pending.retain(|p| p.request != request);
                let gone = pending.len() == before;
                self.change(thread, |_| {});
                if gone {
                    Err(error(ErrorCode::Gone, "The agent has read it."))
                } else {
                    Ok(Reply::Done)
                }
            }
            Call::Stop { thread, force } => {
                if thread == data::DEAF && !force {
                    let since = now();
                    self.change(thread, |t| t.live.activity = Activity::Stopping { since });
                } else {
                    self.end(thread, Outcome::Stopped);
                    self.stop_the_others(thread);
                }
                Ok(Reply::Done)
            }
            Call::Answer { thread, ask, .. } => {
                self.change(thread, |t| t.live.asks.retain(|open| open.id != ask));
                if self.begin(thread) {
                    then = Some((thread, Prompt::default()));
                }
                self.set_state(thread, State::Working);
                Ok(Reply::Done)
            }
            Call::Configure { thread, config } => {
                let Some(thread) = self.threads.get_mut(&thread) else {
                    return (Err(not_found("thread")), None);
                };
                thread.config = config;
                let thread = thread.clone();
                self.tell(ServerMsg::Thread(thread), None);
                Ok(Reply::Done)
            }
            Call::CloseThread { thread, stop } => {
                let Some(state) = self.threads.get(&thread).map(|t| t.state) else {
                    return (Err(not_found("thread")), None);
                };
                let rests = matches!(state, State::Idle | State::Failed | State::Limited { .. });
                if !rests && !stop {
                    return (Err(error(ErrorCode::Busy, "Its agent still works.")), None);
                }
                if !rests {
                    self.end(thread, Outcome::Stopped);
                    self.stop_the_others(thread);
                }
                self.set_closed(thread, true);
                Ok(Reply::Done)
            }
            Call::ReopenThread { thread } => {
                self.set_closed(thread, false);
                Ok(Reply::Done)
            }
            Call::SnoozeThread { thread } => {
                self.set_snoozed(thread, true);
                Ok(Reply::Done)
            }
            Call::UnsnoozeThread { thread } => {
                self.set_snoozed(thread, false);
                Ok(Reply::Done)
            }
            Call::Rename { thread, title } => {
                let Some(thread) = self.threads.get_mut(&thread) else {
                    return (Err(not_found("thread")), None);
                };
                thread.title = title;
                let thread = thread.clone();
                self.tell(ServerMsg::Thread(thread), None);
                Ok(Reply::Done)
            }
            Call::Seen { thread, .. } => {
                let Some(thread) = self.threads.get_mut(&thread) else {
                    return (Err(not_found("thread")), None);
                };
                thread.unseen = false;
                let thread = thread.clone();
                self.tell(ServerMsg::Thread(thread), None);
                Ok(Reply::Done)
            }
            Call::Draft { place } => Ok(Reply::Draft(
                self.drafts.get(&place).cloned().unwrap_or_default(),
            )),
            Call::SaveDraft { place, was, prompt } => Ok(self.save(place, was, prompt)),
            Call::Sent { place, .. } | Call::KeepUnsent { place, .. }
                if self.project_of(place).is_none() =>
            {
                Err(not_found("place"))
            }
            Call::KeepUnsent { place, prompt } => {
                self.update_unsent(place, &prompt, true);
                Ok(Reply::Done)
            }
            Call::Prompts { thread, .. } | Call::DeleteUnsent { thread, .. }
                if !self.threads.contains_key(&thread) =>
            {
                Err(not_found("thread"))
            }
            Call::Prompts { thread, before } => Ok(Reply::Prompts(self.prompts(thread, before))),
            Call::DeleteUnsent { thread, id } => {
                if let Some(all) = self.unsent.get_mut(&Place::Thread(thread))
                    && let Some(at) = all.iter().position(|row| row.id == id)
                {
                    all.remove(at);
                    let news = Unsent {
                        thread,
                        added: None,
                        removed: vec![id],
                    };
                    self.tell(ServerMsg::Unsent(news), Some(thread));
                }
                Ok(Reply::Done)
            }
            Call::Sent { place, after } => Ok(Reply::Sent(self.sent(place, after))),
            Call::KeepPicture {
                data,
                small,
                width,
                height,
            } => {
                let Ok(file) = BASE64_STANDARD.decode(&data) else {
                    return (Err(error(ErrorCode::NotAPicture, "Invalid picture.")), None);
                };
                let picture = Picture {
                    id: PictureId(Sha256::digest(&file).into()),
                    width,
                    height,
                    bytes: file.len() as u64,
                };
                self.pictures.insert(picture.id, (data, small));
                Ok(Reply::Picture(picture))
            }
            Call::Picture { id, small } => match (self.pictures.get(&id), self.small.get(&id)) {
                (Some((_, Some(data))), _) | (_, Some(data)) if small => {
                    Ok(Reply::Data(data.clone()))
                }
                (Some((data, _)), _) => Ok(Reply::Data(data.clone())),
                _ => pictures::file(id, small)
                    .map(Reply::Data)
                    .ok_or_else(|| error(ErrorCode::NotFound, "This picture is no longer there.")),
            },
            Call::KeepSmall { id, small } => {
                self.small.entry(id).or_insert(small);
                Ok(Reply::Done)
            }
            Call::ListFolder { path } => list(&path, self.folders),
            Call::Commands { .. } => Ok(Reply::Commands(commands())),
            Call::InRepository { project } => Ok(changes::in_repository(project)),
            Call::StartInWorktree {
                project: None,
                worktree,
            } => {
                self.in_worktrees = worktree.unwrap_or(true);
                self.tell(ServerMsg::InWorktrees(self.in_worktrees), None);
                Ok(Reply::Done)
            }
            Call::StartInWorktree {
                project: Some(id),
                worktree,
            } => match self.projects.iter_mut().find(|p| p.id == id) {
                None => Err(not_found("project")),
                Some(project) => {
                    project.in_worktree = worktree;
                    let project = project.clone();
                    self.tell(ServerMsg::Project(project), None);
                    Ok(Reply::Done)
                }
            },
            Call::Worktrees { thread } => match self.threads.get(&thread) {
                None => Err(not_found("thread")),
                Some(known) => {
                    let project = self.projects.iter().find(|p| p.id == known.project);
                    let threads = self.threads.values().filter(|t| t.project == known.project);
                    Ok(Reply::Worktrees(
                        project.and_then(|project| changes::trees(project, threads)),
                    ))
                }
            },
            Call::RemoveWorktree { thread } => match self.threads.get(&thread) {
                None => Err(not_found("thread")),
                Some(known) => changes::keeps(known).map_or(Ok(Reply::Done), Err),
            }
            .inspect(|_| self.set_removed(thread, true)),
            Call::Changes { thread } => match self.threads.get(&thread) {
                None => Err(not_found("thread")),
                Some(known) => changes::list(known, self.turns(thread)).map(Reply::Changes),
            },
            Call::Diff { thread, path, .. } => match self.threads.get(&thread) {
                None => Err(not_found("thread")),
                Some(known) => changes::diff(known, self.turns(thread), &path),
            },
            Call::Tabs => Ok(self.tabs.reply()),
            Call::KeepTab { id } => self.tabs.keep(&id),
            Call::Links => Ok(Reply::Links {
                list: self.links.list.clone(),
                status: self.links.status.clone(),
            }),
            Call::SaveLink {
                url,
                title,
                note,
                source,
                project,
            } => {
                let saved = self.links.save(url, title, note, source, project, now());
                self.tell(ServerMsg::Link(saved.clone()), None);
                self.tell(ServerMsg::LinksInbox(self.links.inbox_count()), None);
                Ok(Reply::Link(saved))
            }
            Call::UpdateLink {
                id,
                note,
                archived,
                project,
                clear_project,
                noise,
            } => match self
                .links
                .update(id, note, archived, project, clear_project, noise)
            {
                Ok(saved) => {
                    self.tell(ServerMsg::Link(saved.clone()), None);
                    self.tell(ServerMsg::LinksInbox(self.links.inbox_count()), None);
                    Ok(Reply::Link(saved))
                }
                Err(err) => Err(err),
            },
            Call::DeleteLink { id } => match self.links.delete(id) {
                Ok(()) => {
                    self.tell(ServerMsg::LinkGone(id), None);
                    self.tell(ServerMsg::LinksInbox(self.links.inbox_count()), None);
                    Ok(Reply::Done)
                }
                Err(err) => Err(err),
            },
            Call::AttachLink { id, thread } => self.links.attach(id, thread),
            Call::LinkSyncSettings => Ok(Reply::LinkSyncSettings {
                config: self.links.config.clone(),
                status: self.links.status.clone(),
            }),
            Call::ConfigureLinkSync(config) => {
                self.links.config = config;
                Ok(Reply::Done)
            }
            Call::SyncLinks => {
                let saved = self.links.sync_sample(now());
                self.tell(ServerMsg::Link(saved), None);
                self.tell(ServerMsg::LinksInbox(self.links.inbox_count()), None);
                self.tell(ServerMsg::LinkSync(self.links.status.clone()), None);
                Ok(Reply::Done)
            }
            Call::TriageLink { id } => {
                for saved in self.links.triage(id) {
                    self.tell(ServerMsg::Link(saved), None);
                }
                Ok(Reply::Done)
            }
            Call::Find { path, beside, .. } => {
                if self.tabs.file(&path).is_some() {
                    Ok(Reply::Found {
                        path,
                        kind: FileKind::Text,
                    })
                } else {
                    documents::find(&path, beside.as_deref())
                }
            }
            Call::File { path, beside, .. } => self
                .tabs
                .file(&path)
                .map(Ok)
                .unwrap_or_else(|| documents::read(&path, beside.as_deref())),
            Call::Sessions => {
                let mut sessions = self.past.left();
                sessions.retain(|s| {
                    self.accounts
                        .iter()
                        .any(|a| a.engine == s.engine && a.in_use())
                });
                let unused = self
                    .accounts
                    .iter()
                    .filter(|a| {
                        a.present && !a.in_use() && !matches!(a.engine.as_str(), "codex" | "gemini")
                    })
                    .count();
                let mut failed = vec![];
                if self
                    .accounts
                    .iter()
                    .any(|a| a.engine == "kimi" && a.in_use())
                {
                    failed.push((
                        "Kimi".into(),
                        "One account has an unreadable state file.".into(),
                    ));
                }
                let sources = self.past.sources(&self.accounts);
                Ok(Reply::Sessions(Sessions {
                    sessions,
                    unused,
                    failed,
                    sources,
                }))
            }
            Call::Continue {
                engine,
                session,
                title,
                ..
            } => data::past::go_on(self, &engine, &session, title.as_deref()).map(Reply::Thread),
            Call::Recent
                if self.search == Some(true) && self.accounts.iter().any(Account::in_use) =>
            {
                Ok(Reply::Recent(data::recent()))
            }
            Call::Recent => Ok(Reply::Recent(vec![])),
            Call::AddProject { path } => {
                let known = self.projects.iter().find(|p| p.path == path).map(|p| p.id);
                let id = known.unwrap_or_else(|| {
                    let id = ProjectId(self.next_id());
                    let name = path.rsplit('/').next().unwrap_or("").into();
                    let project = Project {
                        id,
                        path,
                        name,
                        config: None,
                        in_worktree: None,
                    };
                    self.projects.push(project.clone());
                    self.tell(ServerMsg::Project(project), None);
                    id
                });
                Ok(Reply::Project(id))
            }
            Call::RemoveProject { project } => {
                if self.threads.values().any(|t| t.project == project) {
                    Err(error(ErrorCode::Busy, "It has threads."))
                } else {
                    self.unsent.remove(&Place::NewIn(project));
                    self.projects.retain(|p| p.id != project);
                    self.tell(ServerMsg::ProjectGone(project), None);
                    Ok(Reply::Done)
                }
            }
            Call::Interact { .. } | Call::ReturnToNative { .. } | Call::AgentTerminal { .. } => Err(error(ErrorCode::Denied, "No interactive agents run in this demo.")),
            Call::Terminal { .. } => Err(error(ErrorCode::Gone, "There are no shells here.")),
            // It may be answered later, so it never comes here.
            Call::Phone { .. } => Err(not_found("phone")),
            Call::Listen
            | Call::Hear
            | Call::StopListening { .. }
            | Call::WriteDown { .. } => Err(not_found("microphone")),
            Call::SetSkill(setup) => setup.check().map(|()| {
                self.skills = vec![setup];
                self.tell(ServerMsg::Skills(self.skills.clone()), None);
                Reply::Done
            }),
            Call::SetApproach { thread, approach } => {
                if let Some(thread) = self.threads.get_mut(&thread) {
                    thread.approach = approach;
                    let thread = thread.clone();
                    self.tell(ServerMsg::Thread(thread), None);
                }
                Ok(Reply::Done)
            }
            Call::AgentHint => Ok(Reply::AgentHint(self.agent_hint.clone())),
            Call::SetAgentHint(hint) => {
                self.agent_hint = hint.clone();
                Ok(Reply::AgentHint(hint))
            }
            Call::Dictation => Ok(self.voice.found()),
            Call::DictateWith(dictation) => {
                self.voice.choose(dictation);
                Ok(Reply::Done)
            }
            Call::Translate { text } => Ok(Reply::Translated(format!("[EN] {text}"))),
            Call::Translation => Ok(Reply::Translation {
                translation: self.translation.clone(),
                models: vec!["gemma4:e4b".into(), "qwen2.5:7b-instruct".into()],
            }),
            Call::TranslateWith(next) => {
                let was = self.translation.flags();
                self.translation = next;
                let now = self.translation.flags();
                if now != was {
                    self.tell(ServerMsg::TranslationFlags(now), None);
                }
                Ok(Reply::Done)
            }
            Call::Away { .. } => Ok(Reply::Done),
            Call::Push { call } => match call {
                PushCall::Read => Ok(Reply::Push(Push {
                    key: "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8".into(),
                    wants: self.door.wants,
                    lost: false,
                })),
                PushCall::Set { wants, .. } => {
                    self.door.wants = wants;
                    Ok(Reply::Done)
                }
            },
        };
        (result, then)
    }

    fn save(&mut self, place: Place, was: Prompt, prompt: Draft) -> Reply {
        let stored = self.drafts.entry(place).or_default();
        if stored.prompt != was {
            return Reply::Draft(stored.clone());
        }
        if *stored != prompt {
            *stored = prompt.clone();
            let line = encode(&ServerMsg::Draft { place, prompt });
            for (id, client) in &self.clients {
                if *id != thread::current().id() && client.watches {
                    let _ = client.send.send(line.clone());
                }
            }
        }
        Reply::Done
    }

    /// To every client that watches, or to those that have the thread open.
    fn tell(&mut self, msg: ServerMsg, thread: Option<ThreadId>) {
        let line = encode(&msg);
        for client in self.clients.values() {
            if thread.map_or(client.watches, |thread| client.open.contains(&thread)) {
                let _ = client.send.send(line.clone());
            }
        }
    }

    /// Changes a transcript and sends all of what is running in it.
    fn change(&mut self, thread: ThreadId, act: impl FnOnce(&mut Transcript)) {
        let Some(transcript) = self.transcripts.get_mut(&thread) else {
            return;
        };
        let before = transcript.page.clone();
        act(transcript);
        let new = |i: &&Item| !before.items.contains(i);
        let sent = |i: &Item| matches!(&i.content, Content::User(p) if !p.pictures.is_empty());
        let pictures = transcript.page.items.iter().any(|i| sent(i) && new(&i));
        let change = Change {
            thread,
            turns: transcript
                .page
                .turns
                .iter()
                .filter(|t| !before.turns.contains(t))
                .cloned()
                .collect(),
            items: transcript.page.items.iter().filter(new).cloned().collect(),
            removed: vec![],
            live: Some(transcript.live.clone()),
        };
        self.tell(ServerMsg::Change(change), Some(thread));
        if pictures {
            self.list_pictures(thread);
        }
    }

    fn set_state(&mut self, thread: ThreadId, state: State) {
        let Some(thread) = self.threads.get_mut(&thread) else {
            return;
        };
        let was_asking = thread.needs_you();
        thread.state = state;
        thread.since = now();
        if thread.needs_you() && !was_asking {
            thread.snoozed = None;
        }
        let thread = thread.clone();
        self.tell(ServerMsg::Thread(thread), None);
    }

    fn set_closed(&mut self, thread: ThreadId, closed: bool) {
        let Some(thread) = self.threads.get_mut(&thread) else {
            return;
        };
        thread.unseen &= !closed;
        if closed {
            thread.snoozed = None;
        }
        thread.closed = closed.then(now);
        thread.suggestion = None;
        let thread = thread.clone();
        self.tell(ServerMsg::Thread(thread), None);
    }

    fn set_snoozed(&mut self, thread: ThreadId, snoozed: bool) {
        let Some(thread) = self.threads.get_mut(&thread) else {
            return;
        };
        if thread.closed.is_some() {
            return;
        }
        thread.unseen &= !snoozed;
        thread.snoozed = snoozed.then(now);
        let thread = thread.clone();
        self.tell(ServerMsg::Thread(thread), None);
    }

    fn turns(&self, thread: ThreadId) -> usize {
        let transcript = self.transcripts.get(&thread);
        transcript.map_or(0, |t| t.page.turns.len())
    }

    fn set_removed(&mut self, thread: ThreadId, removed: bool) {
        if let Some(thread) = self.threads.get_mut(&thread)
            && let Some(worktree) = &mut thread.worktree
        {
            worktree.removed = removed;
            let thread = thread.clone();
            self.tell(ServerMsg::Thread(thread), None);
        }
    }

    /// Whether the agent has to be woken up for it.
    fn begin(&mut self, thread: ThreadId) -> bool {
        let idle = self.transcripts[&thread].live.activity == Activity::Resting;
        let account = self.threads[&thread].config.account;
        let id = TurnId(self.next_id());
        let turn = Turn {
            id,
            account: Some(account),
            by_agent: false,
            at: now(),
            end: None,
        };
        if idle {
            let accounts = self.accounts.clone();
            self.change(thread, |t| {
                t.page.turns.push(turn);
                data::talks(&mut t.live.sessions, account, &accounts);
                t.live.activity = Activity::Starting;
            });
        }
        idle
    }

    fn receive(&mut self, thread: ThreadId, request: RequestId, prompt: &Prompt) -> bool {
        self.update_unsent(Place::Thread(thread), prompt, false);
        let prompt = prompt.clone();
        self.change(thread, |t| {
            let state = PendingState::Waiting;
            t.live.pending.push(Pending {
                request,
                prompt,
                state,
            });
        });
        self.past.goes_on(thread);
        let idle = self.begin(thread);
        if let Some(thread) = self.threads.get_mut(&thread) {
            thread.returned = now();
            thread.closed = None;
            thread.snoozed = None;
            thread.suggestion = None;
        }
        self.set_removed(thread, false);
        self.set_state(thread, State::Working);
        idle
    }

    fn end(&mut self, thread: ThreadId, outcome: Outcome) {
        let mut completed = None;
        self.change(thread, |t| {
            let end = End {
                at: now(),
                outcome: outcome.clone(),
            };
            if let Some(turn) = t.page.turns.last_mut().filter(|t| t.end.is_none()) {
                turn.end = Some(end);
                if outcome == Outcome::Completed {
                    completed = Some(turn.id);
                }
            }
            for item in t
                .page
                .items
                .iter_mut()
                .filter(|i| i.status == Status::Running)
            {
                item.status = Status::Stopped;
                item.ended = Some(now());
            }
            t.live.activity = Activity::Resting;
            t.live.asks.clear();
            for pending in &mut t.live.pending {
                pending.state = PendingState::NotSent;
            }
        });
        let suggestion = completed
            .filter(|_| !self.off.contains(&Feature::NextPrompt))
            .map(|turn| {
                const SAMPLES: [&str; 4] = [
                    "Run the full test suite",
                    "Show the git diff",
                    "Commit and open a PR",
                    "Test the handshake with an older client",
                ];
                let text = SAMPLES[(turn.0.unsigned_abs() as usize) % SAMPLES.len()];
                Suggestion {
                    turn,
                    text: text.into(),
                }
            });
        if let Some(thread) = self.threads.get_mut(&thread) {
            thread.returned = now();
            thread.unseen = outcome != Outcome::Stopped;
            thread.suggestion = suggestion;
        }
        self.set_state(thread, State::Idle);
    }

    /// The turn that goes on.
    fn turn(&self, thread: ThreadId) -> Option<TurnId> {
        let last = self.transcripts[&thread].page.turns.last();
        last.filter(|t| t.end.is_none()).map(|t| t.id)
    }

    fn add(&mut self, thread: ThreadId, content: Content, status: Status) -> ItemId {
        let id = ItemId(self.next_id());
        self.change(thread, |t| {
            let turn = t.page.turns.last().map(|t| t.id);
            let ended = (status != Status::Running).then(now);
            t.page.items.push(Item {
                id,
                turn,
                at: now(),
                ended,
                status,
                content,
                parts: vec![],
            });
        });
        id
    }

    /// Everything the agent has not read becomes part of the transcript.
    fn read(&mut self, thread: ThreadId) {
        let Some(t) = self.transcripts.get_mut(&thread) else {
            return;
        };
        let waiting = |p: &mut Pending| p.state == PendingState::Waiting;
        let read: Vec<Pending> = t.live.pending.extract_if(.., waiting).collect();
        for message in read {
            self.add(thread, Content::User(message.prompt), Status::Done);
        }
    }
}

/// The agent: a sentence, a command, a longer text, and a second one for what was said in the meantime.
fn answer(world: &Arc<Mutex<World>>, thread: ThreadId, prompt: &Prompt) {
    let (turn, hurry) = {
        let world = lock(world);
        (world.turn(thread), world.hurry)
    };
    let pause = |ms| sleep(Duration::from_millis(if hurry { ms / 10 } else { ms }));
    let goes_on = |world: &World| turn.is_some() && world.turn(thread) == turn;
    let words = |world: &Arc<Mutex<World>>, text: &str| {
        let item = lock(world).add(thread, Content::Text(String::new()), Status::Running);
        let mut at = 0;
        for word in text.split_inclusive(' ') {
            pause(25);
            let mut world = lock(world);
            if !goes_on(&world) {
                return false;
            }
            let Some(t) = world.transcripts.get_mut(&thread) else {
                return false;
            };
            let items = &mut t.page.items;
            if let Some(Content::Text(so_far)) = items
                .iter_mut()
                .find(|i| i.id == item)
                .map(|i| &mut i.content)
            {
                so_far.push_str(word);
            }
            let append = Append {
                thread,
                item,
                at,
                text: word.into(),
            };
            at += word.len() as u64;
            world.tell(ServerMsg::Append(append), Some(thread));
        }
        lock(world).change(thread, |t| finish(t, item, Status::Done));
        true
    };
    pause(400);
    {
        let mut world = lock(world);
        if !goes_on(&world) {
            return;
        }
        world.change(thread, |t| t.live.activity = Activity::Working);
        world.read(thread);
        data::acp::runs(&mut world, thread);
    }
    if !words(
        world,
        "I will look at how it is used before I change anything.",
    ) {
        return;
    }
    let call = data::tool(
        "Bash",
        ToolKind::Command,
        "Count the lines",
        "wc -l *.rs",
        "",
    );
    let command = lock(world).add(thread, Content::Tool(call), Status::Running);
    pause(4000);
    {
        let mut world = lock(world);
        if !goes_on(&world) {
            return;
        }
        let parts = data::parts(&[
            (Format::Command, "wc -l *.rs".into()),
            (
                Format::Output,
                "  120 main.rs\n   84 lib.rs\n  204 total".into(),
            ),
        ]);
        world.bodies.insert(
            command,
            vec![
                "wc -l *.rs".into(),
                "  120 main.rs\n   84 lib.rs\n  204 total".into(),
            ],
        );
        world.change(thread, |t| {
            finish(t, command, Status::Done);
            if let Some(item) = t.page.items.iter_mut().find(|i| i.id == command) {
                item.parts = parts;
            }
        });
        world.read(thread);
    }
    let reply = format!(
        "You wrote {} characters and attached {} pictures.\n\n{}",
        prompt.text.chars().count(),
        prompt.pictures.len(),
        data::RICH
    );
    if words(world, &reply) {
        lock(world).end(thread, Outcome::Completed);
    }
}

fn finish(transcript: &mut Transcript, item: ItemId, status: Status) {
    if let Some(item) = transcript.page.items.iter_mut().find(|i| i.id == item) {
        item.status = status;
        item.ended = Some(now());
    }
}

/// The last turns before `before`, with everything from the first of them on.
fn page(all: &Page, before: i64) -> Page {
    let turns: Vec<Turn> = all
        .turns
        .iter()
        .filter(|t| t.id.0 < before)
        .cloned()
        .collect();
    let skipped = turns.len().saturating_sub(PAGE);
    let from = if skipped == 0 { 0 } else { turns[skipped].id.0 };
    let items = all
        .items
        .iter()
        .filter(|i| i.id.0 >= from && i.id.0 < before);
    Page {
        turns: turns[skipped..].to_vec(),
        items: items.cloned().collect(),
        more: (skipped > 0).then_some(from),
    }
}

/// The last items of a subagent before `before`. It is one turn, which comes with the newest of them.
fn inside(all: &Page, before: i64) -> Page {
    let end = all.items.partition_point(|i| i.id.0 < before);
    let from = end.saturating_sub(200);
    Page {
        turns: vec![],
        items: all.items[from..end].to_vec(),
        more: (from > 0).then(|| all.items[from].id.0),
    }
}

fn list(path: &str, extra: usize) -> Result<Reply, CallError> {
    let dir = std::fs::read_dir(path).map_err(|e| {
        let code = match e.kind() {
            std::io::ErrorKind::NotFound => ErrorCode::NotFound,
            std::io::ErrorKind::NotADirectory => ErrorCode::NotAFolder,
            std::io::ErrorKind::PermissionDenied => ErrorCode::Denied,
            _ => ErrorCode::Internal,
        };
        error(code, &e.to_string())
    })?;
    let mut folders = Vec::new();
    for entry in dir.flatten().filter(|e| e.path().is_dir()) {
        folders.push(Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            link: entry.file_type().is_ok_and(|t| t.is_symlink()),
            garbled: entry.file_name().to_str().is_none(),
            repo: entry.path().join(".git").exists(),
        });
    }
    folders.extend((0..extra).map(|i| {
        let name = format!("{}-{i}", data::NAMES[i % data::NAMES.len()]);
        Entry {
            name,
            link: false,
            garbled: false,
            repo: i % 4 != 0,
        }
    }));
    Ok(Reply::Folder(Folder {
        path: path.trim_end_matches('/').into(),
        repo: std::path::Path::new(path).join(".git").exists(),
        folders,
    }))
}

fn not_found(what: &str) -> CallError {
    error(ErrorCode::NotFound, &format!("There is no such {what}."))
}

fn error(code: ErrorCode, message: &str) -> CallError {
    CallError {
        code,
        message: message.into(),
    }
}

fn commands() -> Vec<SlashCommand> {
    let command = |name: &str, description: &str| SlashCommand {
        name: format!("/{name}"),
        description: description.into(),
        aliases: vec![],
    };
    let named = [
        (
            "review-pr",
            "Review a pull request and write down what to change",
        ),
        (
            "code-review",
            "Review the current diff for bugs, broken rules and code that can be simpler, at the effort you name",
        ),
        (
            "team-tools:release-notes",
            "Write the release notes from the merged pull requests",
        ),
        (
            "compact",
            "Free up context by summarizing the conversation so far",
        ),
    ];
    let many = (1..=2000).map(|n| command(&format!("skill-{n}"), "One of very many"));
    named
        .map(|(name, does)| command(name, does))
        .into_iter()
        .chain(many)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_sample_sessions_have_an_account() {
        for agents in [false, true] {
            let world = data::world(0, 0, 0, 0, 0, false, agents);
            let sessions = data::past::Past::new(&world.accounts, 40, 0).left();
            assert_eq!(sessions.len(), 40);
            assert_eq!(sessions.iter().any(|s| s.agent != "Claude"), agents);
            assert!(sessions.iter().all(|s| {
                world
                    .accounts
                    .iter()
                    .any(|a| a.engine == s.engine && a.in_use())
            }));
        }
    }

    #[test]
    fn first_run_and_new_accounts_work_with_or_without_projects() {
        for bare in [true, false] {
            for agents in [true, false] {
                for first in [true, false] {
                    let mut world = data::world(0, 0, 0, 0, 0, bare, agents);
                    let before = world.accounts.len();
                    assert!(world.accounts.iter().all(|a| a.used == Some(true)));
                    assert_eq!(
                        world
                            .accounts
                            .iter()
                            .filter(|a| !a.present)
                            .map(|a| a.name.as_str())
                            .collect::<Vec<_>>(),
                        ["team-max"]
                    );
                    data::setup(&mut world, first, 30);
                    assert_eq!(world.search, (!first).then_some(true));
                    assert_eq!(world.projects.is_empty(), bare);
                    assert!(world.threads.is_empty());
                    assert_eq!(world.accounts.len(), before + 30);
                    assert!(
                        world.accounts[..before]
                            .iter()
                            .all(|a| a.used == world.search)
                    );
                    let new = &world.accounts[before..];
                    assert!(new.iter().all(|a| a.present && a.used.is_none()));
                    assert_eq!(new[0].agent != new[1].agent, agents);
                    let id = thread::current().id();
                    let (send, heard) = channel();
                    world.clients.insert(
                        id,
                        Client {
                            send,
                            watches: true,
                            open: BTreeSet::new(),
                            follows: HashMap::new(),
                        },
                    );
                    let accounts = world.accounts.iter().map(|a| (a.id, true)).collect();
                    let choose = Call::Choose {
                        accounts,
                        search: false,
                    };
                    assert_eq!(world.call(id, choose).0, Ok(Reply::Done));
                    assert!(world.accounts.iter().all(|a| a.used == Some(true)));
                    assert_eq!(
                        heard.try_iter().last().unwrap(),
                        encode(&ServerMsg::Search(false))
                    );
                    assert_eq!(world.call(id, Call::Recent).0, Ok(Reply::Recent(vec![])));
                    assert_eq!(world.call(id, Call::LookForAccounts).0, Ok(Reply::Done));
                }
            }
        }
    }

    #[test]
    fn a_project_grid_comes_beside_the_sample_threads() {
        assert_eq!(data::grid::size("200x50"), Some((200, 50)));
        assert_eq!(data::grid::size("200x0"), Some((200, 0)));
        for wrong in ["", "200", "x50", "200x", "200x50x2", "-1x5"] {
            assert_eq!(data::grid::size(wrong), None, "{wrong}");
        }
        let plain = data::world(40, 400, 0, 100, 0, false, false);
        let mut world = data::world(40, 400, 0, 100, 0, false, false);
        data::grid::add(&mut world, 60, 30);
        assert_eq!(world.projects.len(), plain.projects.len() + 60);
        assert_eq!(world.threads.len(), 40 + 60 * 30);
        let shape = |world: &World, id: &ThreadId| {
            let thread = &world.threads[id];
            let page = &world.transcripts[id].page;
            (
                thread.title.clone(),
                thread.needs_you(),
                thread.opened_by,
                page.turns.len(),
                page.more,
            )
        };
        for id in plain.threads.keys() {
            assert_eq!(shape(&world, id), shape(&plain, id), "{id:?}");
        }
        for child in [19, 28, 37] {
            assert_eq!(world.threads[&ThreadId(child)].opened_by, Some(ThreadId(3)));
        }

        let mut ids: BTreeSet<i64> = world.projects.iter().map(|p| p.id.0).collect();
        assert_eq!(ids.len(), world.projects.len());
        // A thread and a project may share a number only where the samples already do.
        let grid = world.threads.keys().filter(|id| id.0 > 1000);
        assert!(grid.clone().all(|id| ids.insert(id.0)));
        assert_eq!(grid.count(), 60 * 30);
        let paths: BTreeSet<_> = world.projects.iter().map(|p| &p.path).collect();
        assert_eq!(paths.len(), world.projects.len());
        let names: BTreeSet<_> = world.projects.iter().map(|p| &p.name).collect();
        assert_eq!(names.len(), world.projects.len() - 1);

        let items = |of: &World, generated: bool| -> Vec<i64> {
            let all = of.transcripts.iter();
            let some =
                all.filter(|(id, _)| of.threads.contains_key(id) && (id.0 > 1000) == generated);
            some.flat_map(|(_, t)| t.page.items.iter().map(|i| i.id.0))
                .collect()
        };
        let made = items(&world, true);
        let unique: BTreeSet<_> = made.iter().collect();
        assert_eq!(unique.len(), made.len());
        assert!(items(&world, false).iter().all(|id| !unique.contains(id)));
    }

    #[test]
    fn every_thread_of_a_project_grid_opens() {
        let mut world = data::world(13, 20, 0, 60, 0, false, false);
        data::grid::add(&mut world, 12, 11);
        let (send, _heard) = channel();
        let id = thread::current().id();
        world.clients.insert(
            id,
            Client {
                send,
                watches: true,
                open: BTreeSet::new(),
                follows: HashMap::new(),
            },
        );
        let made: Vec<_> = world
            .threads
            .keys()
            .copied()
            .filter(|t| t.0 > 1000)
            .collect();
        assert_eq!(made.len(), 12 * 11);
        for thread in made {
            let Ok(Reply::Opened(open)) = world.call(id, Call::Open { thread }).0 else {
                panic!("{thread:?}");
            };
            assert_eq!((open.page.turns.len(), open.live.asks.len()), (1, 0));
            assert!(open.page.items.len() >= 3);
            assert_eq!(world.call(id, Call::Close { thread }).0, Ok(Reply::Done));
        }

        let mut empty = data::world(13, 20, 0, 60, 0, false, false);
        data::grid::add(&mut empty, 200, 0);
        assert_eq!((empty.projects.len(), empty.threads.len()), (209, 13));
    }

    #[test]
    fn closing_and_snoozing_start_with_the_oldest_of_a_project_grid() {
        let mut world = data::world(40, 20, 0, 60, 0, false, false);
        data::grid::add(&mut world, 20, 30);
        tuck_away(&mut world, 177, 3);
        let all = || world.threads.values();
        assert_eq!(all().filter(|t| t.closed.is_some()).count(), 177);
        assert_eq!(all().filter(|t| t.snoozed.is_some()).count(), 3);
        assert!(all().filter(|t| !t.is_open()).all(|t| t.id.0 > 1000));

        let mut world = data::world(40, 20, 0, 60, 0, false, false);
        tuck_away(&mut world, 5, 2);
        let mut closed: Vec<_> = world
            .threads
            .values()
            .filter(|t| t.closed.is_some())
            .map(|t| t.id.0)
            .collect();
        closed.sort();
        assert_eq!(closed, [36, 37, 38, 39, 40]);
    }

    #[test]
    fn the_threads_of_every_agent_keep_their_numbers() {
        for agents in [false, true] {
            let world = data::world(40, 400, 0, 3000, 0, false, agents);
            let subagents = |id| world.transcripts[&ThreadId(id)].subagents.len();
            assert_eq!((subagents(12), subagents(13)), (11, 3000));
            let of = |id| {
                let account = world.threads[&ThreadId(id)].config.account;
                let account = world.accounts.iter().find(|a| a.id == account);
                account.unwrap().agent.as_str()
            };
            assert!((1..14).all(|id| of(id) == "Claude"));
            assert!((14..=20).all(|id| (of(id) == "Codex") == agents));
        }
    }

    #[test]
    fn the_terminal_asks_before_ending_both_shells() {
        use terminal::{Call as Do, Size};
        let client = thread::current().id();
        let (send, answers) = channel();
        let mut state = data::world(2, 0, 0, 0, 0, false, false);
        state.clients.insert(
            client,
            Client {
                send: send.clone(),
                watches: true,
                open: BTreeSet::new(),
                follows: HashMap::new(),
            },
        );
        let world = Arc::new(Mutex::new(state));
        let switch = |on, stop| {
            lock(&world)
                .call(
                    client,
                    Call::Switch {
                        feature: Feature::Terminal,
                        on,
                        stop,
                    },
                )
                .0
        };
        let message = || serde_json::from_slice::<ServerMsg>(&answers.try_recv().unwrap()).unwrap();
        let size = Size {
            columns: 80,
            rows: 24,
        };
        let thread = ThreadId(2);
        let ask = |call| shells::call(&world, &send, 1, thread, call);
        ask(Do::Show(size));
        assert!(matches!(
            message(),
            ServerMsg::Reply {
                result: Ok(Reply::Terminal(_)),
                ..
            }
        ));
        ask(Do::Next);
        let why = switch(false, false).unwrap_err();
        assert_eq!(why.code, ErrorCode::Busy);
        assert!(why.message.starts_with("2 threads"));
        assert!(answers.try_recv().is_err());
        assert_eq!(switch(false, true), Ok(Reply::Done));
        let mut ended = false;
        let mut stopped = BTreeSet::new();
        loop {
            match message() {
                ServerMsg::Program {
                    thread,
                    runs: false,
                } => {
                    stopped.insert(thread);
                }
                ServerMsg::Reply {
                    result: Ok(Reply::Terminal(update)),
                    ..
                } => ended = update.frame.ended,
                ServerMsg::Off(_) => break,
                other => panic!("{other:?}"),
            }
        }
        assert!(ended);
        assert_eq!(stopped, [ThreadId(1), thread].into());
        assert_eq!(switch(false, false), Ok(Reply::Done));
        for call in [Do::Open(size), Do::Show(size)] {
            ask(call);
            assert!(
                matches!(message(), ServerMsg::Reply {result: Err(e), ..} if e.code == ErrorCode::Gone)
            );
        }
        assert_eq!(switch(true, false), Ok(Reply::Done));
        assert!(matches!(message(), ServerMsg::Off(off) if off.is_empty()));
        ask(Do::Open(size));
        assert!(
            matches!(message(), ServerMsg::Reply {result: Ok(Reply::Terminal(u)), ..} if !u.frame.ended)
        );
    }

    #[test]
    fn disabled_dictation_refuses_every_recording_call() {
        let mut world = data::world(0, 0, 0, 0, 0, true, false);
        world.off.insert(Feature::Dictation);
        let (socket, mut peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let reader = thread::spawn(move || serve(socket, &Arc::new(Mutex::new(world))));
        let calls = [
            Call::Listen,
            Call::Hear,
            Call::StopListening { keep: false },
            Call::WriteDown {
                samples: String::new(),
            },
        ];
        for (id, call) in (1..).zip(calls) {
            peer.write_all(&encode(&ClientMsg::Call { id, call }))
                .unwrap();
        }
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        let replies = BufReader::new(peer).lines().map(|line| {
            let msg: ServerMsg = serde_json::from_str(&line.unwrap()).unwrap();
            let ServerMsg::Reply {
                id,
                result: Err(error),
            } = msg
            else {
                panic!("{msg:?}");
            };
            assert_eq!(error.code, ErrorCode::Denied);
            id
        });
        assert_eq!(replies.collect::<Vec<_>>(), [1, 2, 3, 4]);
        reader.join().unwrap();
    }

    #[test]
    fn a_departing_client_closes_its_writer() {
        let world = Arc::new(Mutex::new(data::world(0, 0, 0, 0, 0, true, false)));
        let (socket, mut peer) = UnixStream::pair().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let server = world.clone();
        let reader = thread::spawn(move || serve(socket, &server));
        peer.write_all(&encode(&ClientMsg::Hello {
            proto: PROTO,
            build: String::new(),
        }))
        .unwrap();
        peer.shutdown(std::net::Shutdown::Write).unwrap();
        let mut input = BufReader::new(peer);
        let mut line = String::new();
        assert!(input.read_line(&mut line).unwrap() > 0);
        reader.join().unwrap();
        assert!(lock(&world).clients.is_empty());
        assert_eq!(input.read_line(&mut line).unwrap(), 0);
    }
}
