//! The shells of the threads. Each has a thread of its own, so that what it prints holds up neither the hub nor the
//! sockets.

mod attachments;
mod emulator;
mod keys;
mod session;
mod shell;
#[cfg(test)]
#[cfg(unix)]
mod tests;

use crate::core::interactive::Prepared;
use crate::core::{Client, Input, Start, Token, error};
use crate::handover::{Fd, base64};
use crate::hub::{InUse, Sender};
use crate::system::{DirBuilderExt as _, OpenOptionsExt as _};
use bc_engine::Env;
use bc_proto::terminal::{Call, Size, Update};
use bc_proto::{CallError, ErrorCode, MAX_QUEUED, Reply, RequestId, ServerMsg, ThreadId, encode};
use emulator::Kept;
use serde::{Deserialize, Serialize};
use session::Begin;
use shell::Pty;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, oneshot};

/// What another terminal says about itself and its size, if the daemon was started from one.
const OTHERS: [&str; 13] = [
    "ALACRITTY",
    "COLUMNS",
    "GHOSTTY",
    "KITTY",
    "KONSOLE",
    "LINES",
    "TERM_",
    "TILIX",
    "TMUX",
    "VTE_VERSION",
    "WEZTERM",
    "WINDOWID",
    "ZELLIJ",
];

/// The way to a window that called.
#[derive(Clone)]
pub struct Window {
    pub tx: UnboundedSender<Arc<Vec<u8>>>,
    pub queued: Arc<AtomicUsize>,
    /// Told when it reads too little. Its connection ends then.
    pub full: Arc<Notify>,
}

/// One call. It says that the shell is gone when nobody replies.
pub struct Caller {
    token: Token,
    window: Window,
    replied: bool,
}

impl Caller {
    pub fn new(token: Token, window: Window) -> Self {
        Self {
            token,
            window,
            replied: false,
        }
    }

    fn client(&self) -> Client {
        self.token.0
    }

    fn reply(mut self, result: Result<Reply, CallError>) {
        self.send(result);
    }

    /// The caller will hear from the core or see its connection end.
    fn forget(mut self) {
        self.replied = true;
    }

    fn send(&mut self, result: Result<Reply, CallError>) {
        self.replied = true;
        let id = self.token.1;
        let line = Arc::new(encode(&ServerMsg::Reply { id, result }));
        if self.window.queued.fetch_add(line.len(), Relaxed) > MAX_QUEUED {
            self.window.full.notify_one();
        } else {
            let _ = self.window.tx.send(line);
        }
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        if !self.replied {
            self.send(Err(error(ErrorCode::Gone)));
        }
    }
}

type Commands = UnboundedReceiver<Command>;

enum Command {
    Call(Caller, Call),
    ForwardedMessage(bc_proto::Prompt, oneshot::Sender<Prepared>),
    Native(Caller),
    CloseAgent(bool),
    /// The client is gone.
    Leave(Client),
    End,
    /// The daemon stops.
    Stop,
    HandOver,
}

/// A shell for the daemon that takes over. It stays, with what runs in it.
#[derive(Serialize, Deserialize)]
pub struct Left {
    thread: ThreadId,
    cwd: PathBuf,
    pid: i32,
    pty: Fd,
    inside: Fd,
    /// What the program has not read.
    #[serde(with = "base64")]
    input: Vec<u8>,
    #[serde(default, alias = "claude")]
    agent: Option<Box<session::Follow>>,
    screen: Kept,
    used: bool,
}

impl Left {
    pub fn fds(&self) -> [Fd; 2] {
        [self.pty, self.inside]
    }
}

pub struct Terminals {
    /// Of every shell.
    env: Env,
    hub: Sender,
    in_use: InUse,
    pictures: Arc<crate::pictures::Pictures>,
    /// What the shells showed when the daemon stopped. The next ones start under that.
    screens: PathBuf,
    home: PathBuf,
    /// The daemon itself, for agents that open threads.
    exe: PathBuf,
    /// Since when systemd does not answer.
    silent: Mutex<Option<tokio::time::Instant>>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    off: bool,
    stopped: bool,
    all: HashMap<ThreadId, Terminal>,
    agents: HashMap<RequestId, (ThreadId, UnboundedSender<Command>)>,
    /// Also of shells that were told to end.
    running: Vec<(ThreadId, JoinHandle<()>)>,
    left: Vec<Left>,
}

enum Terminal {
    Up {
        tell: UnboundedSender<Command>,
        pty: Pty,
    },
    /// The last update, for the clients that have not asked for it yet.
    Ended(HashMap<Client, Update>),
}

impl Inner {
    fn tell(&mut self, caller: Caller, thread: ThreadId, call: Call) {
        match self.all.get_mut(&thread) {
            Some(Terminal::Up { tell, .. }) => {
                let _ = tell.send(Command::Call(caller, call));
            }
            Some(Terminal::Ended(left)) if matches!(call, Call::Next | Call::Close) => {
                let last = left.remove(&caller.client());
                if left.is_empty() {
                    self.all.remove(&thread);
                }
                if let Some(last) = last.filter(|_| call == Call::Next) {
                    caller.reply(Ok(Reply::Terminal(last)));
                }
            }
            _ => {}
        }
    }

    fn tell_all(&self, command: impl Fn() -> Command) {
        for (_, tell) in self.agents.values() {
            let _ = tell.send(command());
        }
        for terminal in self.all.values() {
            if let Terminal::Up { tell, .. } = terminal {
                let _ = tell.send(command());
            }
        }
    }

    fn end(&self, threads: &[ThreadId]) {
        for (thread, terminal) in &self.all {
            if let Terminal::Up { tell, .. } = terminal
                && threads.contains(thread)
            {
                let _ = tell.send(Command::End);
            }
        }
    }

    fn leave(&mut self, client: Client) {
        for (_, tell) in self.agents.values() {
            let _ = tell.send(Command::Leave(client));
        }
        self.all.retain(|_, terminal| match terminal {
            Terminal::Up { tell, .. } => {
                let _ = tell.send(Command::Leave(client));
                true
            }
            Terminal::Ended(left) => {
                left.remove(&client);
                !left.is_empty()
            }
        });
    }
}

impl Terminals {
    pub fn new(
        env: Env,
        hub: Sender,
        [home, exe]: [PathBuf; 2],
        in_use: InUse,
        pictures: Arc<crate::pictures::Pictures>,
    ) -> Self {
        Self {
            env: bc_engine::clean(env, &OTHERS),
            hub,
            in_use,
            pictures,
            screens: home.join("screens"),
            home,
            exe,
            silent: Mutex::default(),
            inner: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For the clients of the socket only: nothing else may reach a shell.
    pub async fn call(self: &Arc<Self>, caller: Caller, thread: ThreadId, call: Call) {
        let size = match call {
            Call::Open(size) => size,
            Call::Show(size) if self.comes_back(thread) => size,
            _ => return self.lock().tell(caller, thread, call),
        };
        let (answer, cwd) = oneshot::channel();
        let _ = self.hub.send(Input::Folder(thread, answer).into()).await;
        match cwd.await {
            Ok(Ok(cwd)) => self.open(&mut self.lock(), caller, thread, cwd.as_ref(), size),
            Ok(Err(error)) => caller.reply(Err(error)),
            Err(_) => caller.reply(Err(error(ErrorCode::Stopping))),
        }
    }

    pub fn agent(
        self: &Arc<Self>,
        id: ThreadId,
        instance: RequestId,
        start: Start,
    ) -> Result<(), CallError> {
        let mut inner = self.lock();
        if inner.off || inner.stopped {
            return Err(error(ErrorCode::Stopping));
        }
        let cwd = bc_engine::system::native(&start.cwd);
        let size = bc_proto::terminal::AGENT_SIZE;
        let (pty, inside) = shell::open(size).map_err(session::failed)?;
        let begin = Begin::Agent(inside, size, instance, Box::new(start));
        self.run(&mut inner, id, &cwd, pty, begin)
            .map_err(session::failed)
    }

    pub fn return_to_native(&self, caller: Caller, instance: RequestId) {
        if let Some((_, tell)) = self.lock().agents.get(&instance) {
            let _ = tell.send(Command::Native(caller));
        }
    }

    pub fn close_agent(&self, instance: RequestId, force: bool) {
        if let Some((_, tell)) = self.lock().agents.get(&instance) {
            let _ = tell.send(Command::CloseAgent(force));
        }
    }

    pub fn forward_message(
        &self,
        instance: RequestId,
        prompt: bc_proto::Prompt,
    ) -> oneshot::Receiver<Prepared> {
        let (send, ready) = oneshot::channel();
        if let Some((_, tell)) = self.lock().agents.get(&instance) {
            let _ = tell.send(Command::ForwardedMessage(prompt, send));
        }
        ready
    }

    pub fn agent_call(&self, caller: Caller, instance: RequestId, call: Call) {
        if matches!(call, Call::Open(_) | Call::End) {
            return caller.reply(Err(error(ErrorCode::Denied)));
        }
        if let Some((_, tell)) = self.lock().agents.get(&instance) {
            let _ = tell.send(Command::Call(caller, call));
        }
    }

    fn open(
        self: &Arc<Self>,
        inner: &mut Inner,
        caller: Caller,
        thread: ThreadId,
        cwd: &Path,
        size: Size,
    ) {
        if inner.off {
            return;
        }
        if inner.stopped {
            return caller.reply(Err(error(ErrorCode::Stopping)));
        }
        if !matches!(inner.all.get(&thread), Some(Terminal::Up { .. })) {
            let size = emulator::fit(size);
            let started = shell::open(size).and_then(|(pty, inside)| {
                self.run(inner, thread, cwd, pty, Begin::New(inside, size))
            });
            if let Err(error) = started {
                return caller.reply(Err(session::failed(error)));
            }
        }
        inner.tell(caller, thread, Call::Open(size));
    }

    fn run(
        self: &Arc<Self>,
        inner: &mut Inner,
        thread: ThreadId,
        cwd: &Path,
        pty: Pty,
        begin: Begin,
    ) -> io::Result<()> {
        let instance = begin.instance();
        let (tell, commands) = unbounded_channel();
        let (terminals, cwd, own) = (self.clone(), cwd.to_owned(), pty.clone());
        let run = move || session::run(&terminals, thread, &cwd, own, begin, commands);
        let running = std::thread::Builder::new().name("terminal".into());
        let running = running.spawn(run)?;
        inner.running.retain(|(_, thread)| !thread.is_finished());
        inner.running.push((thread, running));
        if let Some(instance) = instance {
            inner.agents.insert(instance, (thread, tell));
        } else {
            inner.all.insert(thread, Terminal::Up { tell, pty });
        }
        Ok(())
    }

    /// Goes on with the shells of the daemon before this one.
    pub fn take(self: &Arc<Self>, shells: Vec<Left>) {
        let mut inner = self.lock();
        for left in shells {
            let (thread, cwd) = (left.thread, left.cwd.clone());
            let pty = shell::pty(left.pty.take());
            let begin = Begin::Taken(Box::new(left));
            let instance = begin.instance();
            let run = pty.and_then(|pty| self.run(&mut inner, thread, &cwd, pty, begin));
            if let Err(error) = run {
                log!("Lost the terminal of thread {}: {error}", thread.0);
                if let Some(instance) = instance {
                    let hub = self.hub.clone();
                    tokio::spawn(async move {
                        let news = crate::core::interactive::News::Ended(Some(
                            "Could not restore the agent terminal.".into(),
                        ));
                        let _ = hub
                            .send(Input::Interactive(thread, instance, news).into())
                            .await;
                    });
                }
            }
        }
    }

    /// No new one starts.
    pub fn hand_over(&self) {
        self.tell_all(|| Command::HandOver);
    }

    fn leave_one(&self, left: Left) {
        self.lock().left.push(left);
    }

    /// After `hand_over`, once all of them are ready for it.
    pub fn left(&self) -> Vec<Left> {
        self.wait();
        std::mem::take(&mut self.lock().left)
    }

    /// The shell did not start.
    fn fail(&self, thread: ThreadId, mut commands: Commands, error: CallError) {
        self.lock().all.remove(&thread);
        while let Ok(command) = commands.try_recv() {
            if let Command::Call(caller, _) = command {
                caller.reply(Err(error.clone()));
            }
        }
    }

    /// The shell ended. What was asked of it since is for the next one.
    fn ended(
        self: &Arc<Self>,
        thread: ThreadId,
        cwd: &Path,
        mut commands: Commands,
        left: HashMap<Client, Update>,
    ) {
        let mut inner = self.lock();
        if left.is_empty() {
            inner.all.remove(&thread);
        } else {
            inner.all.insert(thread, Terminal::Ended(left));
        }
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Call(caller, Call::Open(size)) => {
                    self.open(&mut inner, caller, thread, cwd, size);
                }
                Command::Call(caller, Call::Show(size)) if self.screen(thread).exists() => {
                    self.open(&mut inner, caller, thread, cwd, size);
                }
                Command::Call(caller, call) => inner.tell(caller, thread, call),
                Command::Leave(client) => inner.leave(client),
                Command::End => inner.end(&[thread]),
                Command::Stop
                | Command::HandOver
                | Command::Native(_)
                | Command::CloseAgent(_)
                | Command::ForwardedMessage(..) => {}
            }
        }
    }

    pub fn leave(&self, client: Client) {
        self.lock().leave(client);
    }

    pub fn count(&self) -> usize {
        self.lock()
            .all
            .values()
            .filter(|shell| matches!(shell, Terminal::Up { .. }))
            .count()
    }

    pub fn switch(&self, on: bool) {
        let mut inner = self.lock();
        inner.off = !on;
        if !on {
            inner.tell_all(|| Command::Stop);
        }
    }

    /// The threads whose separate shell runs something. The core tracks interactive agents.
    pub fn busy_shells(&self) -> HashSet<ThreadId> {
        let is_up = |terminal: &Terminal| matches!(terminal, Terminal::Up { .. });
        if !self.lock().all.values().any(is_up) {
            return HashSet::new();
        }
        let connected = shell::connected();
        let inner = self.lock();
        let busy = inner.all.iter().filter(|(_, terminal)| match terminal {
            Terminal::Up { pty, .. } => shell::is_busy(pty, &connected),
            Terminal::Ended(_) => false,
        });
        busy.map(|(thread, _)| *thread).collect()
    }

    fn busy(&self) -> HashSet<ThreadId> {
        let mut busy = self.busy_shells();
        busy.extend(self.lock().agents.values().map(|(thread, _)| *thread));
        busy
    }

    /// Ends all of them. No new one starts.
    pub fn stop(&self) {
        self.tell_all(|| Command::Stop);
    }

    fn tell_all(&self, command: impl Fn() -> Command) {
        let mut inner = self.lock();
        inner.stopped = true;
        inner.tell_all(command);
    }

    fn screen(&self, thread: ThreadId) -> PathBuf {
        self.screens.join(thread.0.to_string())
    }

    fn keep(&self, thread: ThreadId, screen: &Kept) -> io::Result<()> {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true).mode(0o700).create(&self.screens)?;
        let next = self.screens.join("next");
        // Two shells can end at the same time.
        let next = next.with_extension(thread.0.to_string());
        let mut file = File::options();
        let file = file.write(true).create(true).truncate(true).mode(0o600);
        let mut file = BufWriter::new(file.open(&next)?);
        serde_json::to_writer(&mut file, screen)?;
        file.flush()?;
        fs::rename(next, self.screen(thread))
    }

    /// It ran when the daemon stopped, and nobody has looked at it since.
    fn comes_back(&self, thread: ThreadId) -> bool {
        !matches!(self.lock().all.get(&thread), Some(Terminal::Up { .. }))
            && self.screen(thread).exists()
    }

    fn kept(&self, thread: ThreadId) -> Option<Kept> {
        let screen = fs::read(self.screen(thread)).ok()?;
        serde_json::from_slice(&screen).ok()
    }

    fn drop_kept(&self, thread: ThreadId) {
        let _ = fs::remove_file(self.screen(thread));
    }

    /// Until nothing of them is left.
    pub fn wait(&self) {
        self.wait_for(|_| true);
    }

    /// Ends the shells of these threads, unless one of them runs something.
    pub fn clear(&self, threads: &[ThreadId]) -> bool {
        if self.busy().iter().any(|thread| threads.contains(thread)) {
            return false;
        }
        self.close(threads);
        true
    }

    /// Ends the shells of these threads, and nothing of them comes back.
    pub fn close(&self, threads: &[ThreadId]) {
        self.lock().end(threads);
        self.wait_for(|thread| threads.contains(&thread));
        for thread in threads {
            self.drop_kept(*thread);
        }
    }

    fn wait_for(&self, which: impl Fn(ThreadId) -> bool) {
        let until = Instant::now() + 3 * shell::GRACE;
        let runs =
            |(thread, running): &(_, JoinHandle<()>)| which(*thread) && !running.is_finished();
        while self.lock().running.iter().any(runs) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
