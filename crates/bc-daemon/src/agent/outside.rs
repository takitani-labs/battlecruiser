//! The agents that the commands of an agent start. Nobody tells the daemon of them. It looks for their programs below
//! the agent, and reads the sessions that they write.

use super::{Known, children};
use crate::hub::{Engines, InUse};
use bc_engine::{
    Cx, Engine, Event, Key, Program, Reader,
    rows::{self, Paths},
    written,
};
use bc_proto::{Content, Failure, Format, Millis, Outcome, Sort, Status, Tool, ToolKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::future::pending;
use std::io::{self, BufRead as _, BufReader, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{Instant, sleep_until};

/// Most commands are over before that, and nobody looks at them.
const OFTEN: Duration = Duration::from_secs(1);
/// For more agents, when no command is new.
const SELDOM: Duration = Duration::from_secs(5);
const NEW: Duration = Duration::from_secs(30);
/// Something else can write down how it ended.
const LATE: Duration = Duration::from_millis(300);
/// What lives shorter and says nothing had nothing to do, such as `codex --version`.
const SHORT: Duration = Duration::from_secs(4);
/// A command that goes on for longer than its last agent is work of its own again. Most end with it.
const AFTER: Duration = Duration::from_secs(3);
/// Of one session, before the others have their turn.
const MOST: u64 = 16 * 1024 * 1024;

/// The keys of an agent begin here and of the next one a `ROOM` further. An engine counts its own from 1.
const FIRST: u64 = 1 << 63;
const ROOM: u64 = 1 << 40;

/// A command that runs.
#[derive(Clone, Serialize, Deserialize)]
struct Call {
    parent: Option<Key>,
    label: String,
    command: String,
    /// Where its output goes.
    file: Option<String>,
    began: u64,
    left: Option<Sort>,
}

/// For the daemon that takes over.
#[derive(Default, Serialize, Deserialize)]
pub struct Kept {
    calls: BTreeMap<Key, Call>,
    agents: Vec<One>,
    taken: Vec<Key>,
    next: u64,
}

pub struct Outside {
    calls: BTreeMap<Key, Call>,
    /// The calls that an agent stands for, and when one was last seen to.
    taken: HashMap<Key, Instant>,
    /// `None` while it looks.
    watch: Option<Watch>,
    looking: Option<JoinHandle<(Watch, Vec<Event>)>>,
    due: Instant,
    /// When it looks for more agents again.
    search: Instant,
    /// When the newest command began.
    newest: Instant,
}

impl Outside {
    pub fn new(known: &Known, pid: i32, kept: Kept) -> Self {
        let now = Instant::now();
        let engines = known.engines.clone();
        let mut agents = kept.agents;
        for one in &mut agents {
            let saved = std::mem::take(&mut one.saved);
            let engine = engines.iter().find(|e| e.name() == one.engine);
            one.reader = engine.and_then(|e| e.read_on(saved));
        }
        let watch = Watch {
            engines,
            in_use: known.in_use.clone(),
            person: std::env::var_os("HOME").map(PathBuf::from),
            pid,
            agents,
            next: kept.next.max(FIRST),
        };
        Self {
            calls: kept.calls,
            taken: kept.taken.into_iter().map(|key| (key, now)).collect(),
            watch: Some(watch),
            looking: None,
            due: now,
            search: now,
            newest: now,
        }
    }

    /// Only right after `settle`.
    pub fn leave(&mut self) -> Kept {
        let Some(watch) = &mut self.watch else {
            return Kept::default();
        };
        for one in &mut watch.agents {
            let saved = one.reader.as_ref().and_then(|reader| reader.save().ok());
            one.saved = saved.unwrap_or_default();
        }
        Kept {
            calls: std::mem::take(&mut self.calls),
            agents: std::mem::take(&mut watch.agents),
            taken: self.taken.drain().map(|(key, _)| key).collect(),
            next: watch.next,
        }
    }

    /// Whether the event goes on to the thread.
    pub fn hear(&mut self, event: &Event) -> bool {
        match event {
            Event::Item {
                key,
                parent,
                status,
                content: Content::Tool(tool),
                parts,
            } if key.0 < FIRST => {
                if *status != Status::Running || tool.kind != ToolKind::Command {
                    self.calls.remove(key);
                    return true;
                }
                let file = parts.iter().flatten().find_map(|part| part.file.clone());
                if let Some(call) = self.calls.get_mut(key) {
                    call.label.clone_from(&tool.label);
                    call.command.clone_from(&tool.detail);
                    call.file = file.or(call.file.take());
                    return true;
                }
                let now = Instant::now();
                if self.is_idle() {
                    self.due = now + OFTEN;
                }
                self.newest = now;
                self.due = self.due.min(now + OFTEN);
                self.search = self.due;
                let call = Call {
                    parent: *parent,
                    label: tool.label.clone(),
                    command: tool.detail.clone(),
                    file,
                    began: ticks(),
                    left: None,
                };
                self.calls.insert(*key, call);
            }
            Event::Removed(key) => {
                self.calls.remove(key);
            }
            Event::LeftRunning { key, sort } => {
                if let Some(call) = self.calls.get_mut(key) {
                    call.left = Some(sort.clone());
                    return !self.taken.contains_key(key);
                }
            }
            _ => {}
        }
        true
    }

    fn is_idle(&self) -> bool {
        let agents = self.watch.as_ref().is_none_or(|w| !w.agents.is_empty());
        self.calls.is_empty() && !agents
    }

    /// What became of the agents. It can be dropped at any time, and goes on with the next call.
    pub async fn news(&mut self) -> Vec<Event> {
        loop {
            if self.looking.is_none() {
                if self.is_idle() {
                    return pending().await;
                }
                sleep_until(self.due).await;
                self.look();
            }
            let news = self.settle().await;
            if !news.is_empty() {
                return news;
            }
        }
    }

    fn see(&mut self, watch: &Watch) {
        let shown = watch.agents.iter().filter(|one| one.is_shown);
        let now = Instant::now();
        self.taken.extend(shown.map(|one| (one.call, now)));
    }

    fn look(&mut self) {
        let Some(mut watch) = self.watch.take() else {
            return;
        };
        self.see(&watch);
        let now = Instant::now();
        let search = self.search <= now;
        if search {
            let is_new = now.saturating_duration_since(self.newest) < NEW;
            self.search = now + if is_new { OFTEN } else { SELDOM };
        }
        let calls = self.calls.clone();
        self.looking = Some(spawn_blocking(move || {
            let mut news = vec![];
            if search {
                watch.search(&calls);
            }
            watch.read(&mut news);
            (watch, news)
        }));
    }

    /// Waits until nothing is read.
    pub async fn settle(&mut self) -> Vec<Event> {
        let Some(looking) = &mut self.looking else {
            return vec![];
        };
        let looked = looking.await;
        self.looking = None;
        let (watch, mut news) = match looked {
            Ok(looked) => looked,
            Err(error) => {
                // The agent itself goes on. Its rows end with it.
                log!("Stopped looking for the agents of commands: {error}");
                self.calls.clear();
                return vec![];
            }
        };
        self.see(&watch);
        let now = Instant::now();
        let is_over = |_: &Key, last: &mut Instant| now.saturating_duration_since(*last) > AFTER;
        for (key, _) in self.taken.extract_if(is_over) {
            if let Some(sort) = self.calls.get(&key).and_then(|call| call.left.clone()) {
                news.push(Event::LeftRunning { key, sort });
            }
        }
        let late = watch.agents.iter().any(|one| one.is_late);
        let more = watch.agents.iter().any(|one| one.more);
        let has_agents = !watch.agents.is_empty();
        self.due = match () {
            () if more => now,
            () if late => now + LATE,
            () if has_agents => now + OFTEN,
            () => self.search,
        };
        self.watch = Some(watch);
        news
    }
}

struct Watch {
    engines: Engines,
    in_use: InUse,
    person: Option<PathBuf>,
    /// Of the agent whose commands these are.
    pid: i32,
    agents: Vec<One>,
    next: u64,
}

/// A process below the agent.
struct Place {
    pid: i32,
    from: Option<usize>,
    /// The agent that it belongs to.
    of: Option<usize>,
    /// It is that agent, or what only started its program.
    is_agent: bool,
}

impl Watch {
    fn search(&mut self, calls: &BTreeMap<Key, Call>) {
        let agents = self.agents.iter().enumerate();
        let mut tree: Vec<_> = agents
            .map(|(n, one)| Place {
                pid: one.pid,
                from: None,
                of: Some(n),
                is_agent: true,
            })
            .collect();
        // Everything else that the agent has started runs for as long as it does. The clock can be ahead of a program
        // that is there before anybody hears of the command.
        if let Some(oldest) = calls.values().map(|call| call.began).min() {
            for pid in children(self.pid) {
                let start = Program::started(pid);
                if start.is_some_and(|start| start + 5 * second() >= oldest) {
                    self.place(pid, None, calls, &mut tree);
                }
            }
        }
        let mut at = 0;
        while let Some(place) = tree.get(at) {
            for pid in children(place.pid) {
                self.place(pid, Some(at), calls, &mut tree);
            }
            at += 1;
        }
    }

    fn place(
        &mut self,
        pid: i32,
        from: Option<usize>,
        calls: &BTreeMap<Key, Call>,
        tree: &mut Vec<Place>,
    ) {
        if tree.iter().any(|place| place.pid == pid) {
            return;
        }
        let above = from.and_then(|at| tree.get(at));
        let mut place = Place {
            pid,
            from,
            of: above.and_then(|above| above.of),
            is_agent: false,
        };
        let words = |pid| Program::running(pid).map(|program| program.line());
        let program = Program::running(pid);
        if let Some(program) = &program
            && words(above.map_or(self.pid, |above| above.pid)) == Some(program.line())
        {
            // It is not what it will be: it still has the words of whoever starts it.
            place.is_agent = above.is_some_and(|above| above.is_agent);
        } else if let Some(program) = program
            && let Some((engine, home)) = at_work(&self.engines, &program)
        {
            place.is_agent = true;
            let outer = place.of.and_then(|n| self.agents.get(n));
            let script = |pid| Program::running(pid).is_some_and(|p| p.is_script());
            let is_same = above.is_some_and(|above| above.is_agent && script(above.pid));
            if !is_same || outer.is_none_or(|outer| outer.engine != engine.name()) {
                let (call, parent) = match outer {
                    Some(outer) => (Some(outer.call), Some(outer.key())),
                    None => {
                        let mut chain = vec![program];
                        let mut at = from;
                        while let Some(place) = at.and_then(|at| tree.get(at)) {
                            chain.extend(Program::running(place.pid));
                            at = place.from;
                        }
                        let call = call_of(calls, &chain);
                        let parent = call.and_then(|key| calls.get(&key)?.parent);
                        (call, parent)
                    }
                };
                let label = match (outer, call.and_then(|key| calls.get(&key))) {
                    (_, Some(call)) => call.title(),
                    (Some(outer), None) => outer.label.clone(),
                    (None, None) => return,
                };
                let (Some(call), Some(start)) = (call, Program::started(pid)) else {
                    return;
                };
                let one = One {
                    base: self.next,
                    call,
                    parent,
                    label,
                    engine: engine.name().into(),
                    title: engine.title().into(),
                    home: self.account(engine, home),
                    pid,
                    start,
                    since: since(start),
                    file: None,
                    at: 0,
                    more: false,
                    reader: None,
                    saved: Value::Null,
                    asked: None,
                    model: String::new(),
                    is_shown: false,
                    is_open: false,
                    is_late: false,
                    outcome: None,
                };
                self.next += ROOM;
                place.of = Some(self.agents.len());
                self.agents.push(one);
            }
        }
        tree.push(place);
    }

    /// This home as the accounts have it, which can be the name of a link.
    fn account(&self, engine: &dyn Engine, home: PathBuf) -> PathBuf {
        let accounts = self.person.as_deref().map(|p| engine.accounts(p));
        let mut homes = accounts.into_iter().flatten().map(|account| account.home);
        let real = home.canonicalize().ok();
        let same = |other: &PathBuf| *other == home || other.canonicalize().ok() == real;
        homes.find(same).unwrap_or(home)
    }

    fn read(&mut self, news: &mut Vec<Event>) {
        let (engines, person, in_use) = (&self.engines, &self.person, &self.in_use);
        self.agents.retain_mut(|one| {
            let engine = engines.iter().find(|e| e.name() == one.engine);
            let Some(engine) = engine else { return false };
            if one.file.is_none() {
                let all = in_use.borrow();
                let homes = all.iter().filter(|(engine, _)| *engine == one.engine);
                let homes: Vec<_> = homes.map(|(_, home)| PathBuf::from(home)).collect();
                drop(all);
                // What is not in use is not read.
                if homes.contains(&one.home) {
                    one.find(&**engine, &homes, person.as_deref());
                }
            }
            one.go_on(news)
        });
    }
}

fn at_work<'a>(engines: &'a Engines, program: &Program) -> Option<(&'a dyn Engine, PathBuf)> {
    let mut found = engines
        .iter()
        .filter_map(|e| Some((&**e, e.outside(program)?)));
    found.next()
}

/// The session of an agent, whose program can be behind one that only started it.
fn session(engine: &dyn Engine, pid: i32, homes: &[PathBuf]) -> Option<PathBuf> {
    let mut behind = vec![pid];
    while let Some(pid) = behind.pop() {
        let Some(program) = Program::running(pid).filter(|p| engine.outside(p).is_some()) else {
            continue;
        };
        if let Some(session) = engine.session_of(&program, homes) {
            return Some(session);
        }
        if program.is_script() {
            behind.extend(children(pid));
        }
    }
    None
}

impl Call {
    /// What an agent in it is called.
    fn title(&self) -> String {
        let says_nothing = matches!(&*self.label, "" | "Run");
        rows::agent_label(if says_nothing {
            &self.command
        } else {
            &self.label
        })
    }
}

/// The command that led to a process. `chain` goes up from there to the program that the agent started.
fn call_of(calls: &BTreeMap<Key, Call>, chain: &[Program]) -> Option<Key> {
    let files: HashSet<_> = chain.iter().flat_map(Program::files).collect();
    let writes = |call: &Call| {
        let file = call.file.as_ref();
        file.is_some_and(|file| files.contains(Path::new(file)))
    };
    // A shell gets the command quoted once more.
    let bare = |text: &str| {
        let quotes = |c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '\\' | '…');
        text.replace(quotes, "")
    };
    let lines: Vec<_> = chain.iter().map(|program| bare(&program.line())).collect();
    let says = |call: &Call| {
        let command = bare(&call.command);
        !command.is_empty() && lines.iter().any(|line| line.contains(&command))
    };
    let find = |is: &dyn Fn(&Call) -> bool| {
        let mut newest = calls.iter().rev().filter(|(_, call)| is(call));
        newest.next().map(|(key, _)| *key)
    };
    find(&writes).or(find(&says)).or(find(&|_| true))
}

/// One agent that a command started.
#[derive(Serialize, Deserialize)]
struct One {
    base: u64,
    call: Key,
    parent: Option<Key>,
    label: String,
    engine: String,
    title: String,
    home: PathBuf,
    pid: i32,
    start: u64,
    /// What its session has from before is not its work.
    since: Millis,
    file: Option<PathBuf>,
    /// How much of that is read, and whether there was more.
    at: u64,
    more: bool,
    #[serde(skip)]
    reader: Option<Box<dyn Reader>>,
    saved: Value,
    asked: Option<String>,
    model: String,
    is_shown: bool,
    /// In the middle of its work, as far as its session says.
    is_open: bool,
    is_late: bool,
    outcome: Option<Outcome>,
}

impl One {
    fn key(&self) -> Key {
        Key(self.base)
    }

    fn find(&mut self, engine: &dyn Engine, homes: &[PathBuf], person: Option<&Path>) {
        self.file = session(engine, self.pid, homes);
        if self.file.is_some() {
            let cwd = Program::running(self.pid).and_then(|program| program.cwd());
            self.reader = engine.reader(Paths {
                cwd: cwd.unwrap_or_default(),
                person: person.map(Path::to_owned),
            });
        }
    }

    /// False when it is over.
    fn go_on(&mut self, news: &mut Vec<Event>) -> bool {
        // What it wrote before its end is in the file by now.
        let runs = Program::started(self.pid) == Some(self.start);
        let mut cx = Cx::default();
        if let Err(error) = self.read(&mut cx) {
            log!("Could not read the session of an agent: {error}");
            self.reader = None;
        }
        let before = std::mem::take(&mut self.model);
        self.model = self.reader.as_ref().map_or(before.clone(), |r| r.model());
        let shown = news.len();
        self.tell(cx, news);
        if runs || self.more {
            let is_old = ticks().saturating_sub(self.start) >= SHORT.as_secs() * second();
            let is_new = self.model != before && news.len() == shown;
            if (is_old && !self.is_shown) || (is_new && self.is_shown) {
                self.show(Status::Running, news);
            }
            return true;
        }
        if self.is_open && !std::mem::replace(&mut self.is_late, true) {
            return true;
        }
        if let Some(reader) = &mut self.reader {
            let mut cx = Cx::default();
            reader.end(&mut cx);
            self.tell(cx, news);
        }
        if self.is_shown {
            let status = match &self.outcome {
                Some(Outcome::Completed) => Status::Done,
                Some(Outcome::Failed(_)) => Status::Failed,
                Some(Outcome::Stopped) => Status::Stopped,
                // Nothing says how it went.
                None if self.reader.is_none() => Status::Done,
                None => Status::Stopped,
            };
            self.show(status, news);
        }
        false
    }

    fn read(&mut self, cx: &mut Cx) -> io::Result<()> {
        self.more = false;
        let (Some(path), Some(reader)) = (&self.file, &mut self.reader) else {
            return Ok(());
        };
        let mut file = File::open(path)?;
        let end = file.metadata()?.len();
        if end <= self.at {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.at))?;
        let mut file = BufReader::with_capacity(1 << 16, file);
        let from = self.at;
        let mut line = vec![];
        loop {
            line.clear();
            let bytes = file.read_until(b'\n', &mut line)? as u64;
            // The last one can still be on its way into the file.
            if line.pop() != Some(b'\n') {
                return Ok(());
            }
            self.at += bytes;
            if written(&line).is_none_or(|at| at >= self.since) {
                reader.line(&line, cx);
            }
            if self.at - from > MOST {
                self.more = true;
                return Ok(());
            }
        }
    }

    /// Its events as those of a subagent.
    fn tell(&mut self, cx: Cx, news: &mut Vec<Event>) {
        let base = self.base;
        let own = |key: Key| Key(base + key.0 % ROOM);
        for event in cx.events {
            let event = match event {
                Event::TurnStarted { .. } => {
                    (self.is_open, self.outcome) = (true, None);
                    continue;
                }
                Event::TurnEnded(outcome) => {
                    (self.is_open, self.outcome) = (false, Some(outcome));
                    continue;
                }
                Event::Item {
                    parent: None,
                    content: Content::User(prompt),
                    ..
                } if self.asked.is_none() => {
                    self.asked = Some(prompt.text);
                    self.show(Status::Running, news);
                    continue;
                }
                Event::Item {
                    key,
                    parent,
                    status,
                    content,
                    parts,
                } => Event::Item {
                    key: own(key),
                    parent: Some(parent.map_or(Key(base), own)),
                    status,
                    content,
                    parts,
                },
                Event::Append { key, text } => Event::Append {
                    key: own(key),
                    text,
                },
                Event::Removed(key) => Event::Removed(own(key)),
                Event::Progress { key, calls, line } => Event::Progress {
                    key: own(key),
                    calls,
                    line,
                },
                _ => continue,
            };
            if !self.is_shown {
                self.show(Status::Running, news);
            }
            news.push(event);
        }
    }

    fn show(&mut self, status: Status, news: &mut Vec<Event>) {
        let mut parts = vec![];
        let asked = self.asked.clone().unwrap_or_default();
        rows::add(&mut parts, Format::Markdown, asked);
        let mut note = String::new();
        if status == Status::Failed {
            note = "failed".into();
            if let Some(Outcome::Failed(failure)) = &self.outcome {
                rows::add(&mut parts, Format::Plain, words(failure));
            }
        }
        let on = if self.model.is_empty() {
            &self.title
        } else {
            &self.model
        };
        let tool = Tool {
            name: self.engine.clone(),
            kind: ToolKind::Agent,
            label: self.label.clone(),
            detail: on.clone(),
            note,
            changed: None,
            outside: Some(bc_proto::Outside {
                engine: self.engine.clone(),
                account: None,
            }),
        };
        news.push(Event::Item {
            key: self.key(),
            parent: self.parent,
            status,
            content: Content::Tool(tool),
            parts: Some(parts),
        });
        if !std::mem::replace(&mut self.is_shown, true) {
            news.push(Event::Outside {
                key: self.key(),
                call: self.call,
                home: self.home.clone(),
            });
        }
    }
}

fn words(failure: &Failure) -> String {
    match failure {
        Failure::Agent { message } | Failure::Exited { error: message, .. } => message.clone(),
        Failure::Limit { name, .. } => format!("It reached the {name}."),
        Failure::SignedOut { .. } => "Its account is signed out.".into(),
        _ => String::new(),
    }
}

fn second() -> u64 {
    let hertz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    u64::try_from(hertz).unwrap_or(100).max(1)
}

/// Now, as `Program::started` says it.
fn ticks() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) };
    let (seconds, nanos) = (now.tv_sec.max(0) as u64, now.tv_nsec.max(0) as u64);
    seconds * second() + nanos * second() / 1_000_000_000
}

/// When it was `start`. Rather a bit before than after, because both ends of the time between are rounded down.
fn since(start: u64) -> Millis {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |now| now.as_millis() as Millis);
    let age = (ticks() + 2).saturating_sub(start).saturating_mul(1000) / second();
    now.saturating_sub(age as Millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_engine::{Found, Protocol, Session, Spec};
    use std::io::{Read as _, Write as _, pipe};
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;
    use std::sync::Arc;

    /// Every program is one.
    struct All;

    impl Engine for All {
        fn name(&self) -> &'static str {
            "all"
        }
        fn title(&self) -> &'static str {
            "All"
        }
        fn shares(&self) -> bool {
            false
        }
        fn mode(&self) -> bc_proto::Mode {
            bc_engine::mode_in_words("all", "all")
        }
        fn accounts(&self, _: &Path) -> Vec<Found> {
            vec![]
        }
        fn outside(&self, _: &Program) -> Option<PathBuf> {
            Some("/home".into())
        }
        fn session(&self, _: Spec) -> Result<Session, Failure> {
            Err(Failure::NoSession)
        }
        fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>> {
            Err(serde::de::Error::custom(saved))
        }
    }

    #[test]
    fn a_program_is_not_taken_for_the_one_that_starts_it() -> io::Result<()> {
        let mut watch = Watch {
            engines: Arc::new(vec![Box::new(All)]),
            in_use: tokio::sync::watch::channel(Arc::default()).1,
            person: None,
            pid: std::process::id() as i32,
            agents: vec![],
            next: FIRST,
        };
        let call = Call {
            parent: None,
            label: "Ask".into(),
            command: "sleep 60".into(),
            file: None,
            began: ticks(),
            left: None,
        };
        let calls = BTreeMap::from([(Key(1), call)]);
        let (mut its_pid, mut tell) = pipe()?;
        let (mut wait, mut go_on) = pipe()?;
        let mut command = Command::new("sleep");
        command.arg("60");
        unsafe {
            command.pre_exec(move || {
                tell.write_all(&libc::getpid().to_ne_bytes())?;
                wait.read_exact(&mut [0])
            });
        }
        // It returns once the program is there.
        let starts = std::thread::spawn(move || command.spawn());
        let mut pid = [0; 4];
        its_pid.read_exact(&mut pid)?;
        let pid = i32::from_ne_bytes(pid);
        let mut is_found = || {
            watch.search(&calls);
            watch.agents.iter().any(|one| one.pid == pid)
        };
        let before = is_found();
        go_on.write_all(&[0])?;
        let mut program = starts
            .join()
            .map_err(|_| io::Error::other("no program"))??;
        // For a moment after that the kernel has no words of it.
        let after = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            is_found()
        });
        program.kill()?;
        program.wait()?;
        assert_eq!((before, after), (false, true));
        Ok(())
    }

    #[test]
    fn a_program_began_no_later_than_it_did() -> io::Result<()> {
        for _ in 0..40 {
            let mut program = Command::new("sleep").arg("60").spawn()?;
            let there = SystemTime::now().duration_since(UNIX_EPOCH);
            let there = there.map_or(0, |now| now.as_millis() as Millis);
            let began = Program::started(program.id() as i32).map(since);
            program.kill()?;
            program.wait()?;
            assert!(began.is_some_and(|began| began <= there && began + 1000 > there));
            std::thread::sleep(Duration::from_millis(3));
        }
        Ok(())
    }
}
