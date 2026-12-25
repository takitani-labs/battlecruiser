//! The shells of the threads. Each has a thread of its own, so that what it prints holds up neither the hub nor the
//! sockets.

mod emulator;
mod keys;
mod session;
mod shell;
#[cfg(test)]
mod tests;

use crate::core::{Client, Input, Token, error};
use crate::hub::Sender;
use bc_engine::Env;
use bc_proto::terminal::{Call, Size, Update};
use bc_proto::{CallError, ErrorCode, Reply, ServerMsg, ThreadId, encode};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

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

/// One call of a window, and the way back to it.
pub struct Caller {
    pub token: Token,
    pub tx: UnboundedSender<Arc<Vec<u8>>>,
    pub queued: Arc<AtomicUsize>,
}

impl Caller {
    fn client(&self) -> Client {
        self.token.0
    }

    fn reply(&self, result: Result<Reply, CallError>) {
        let id = self.token.1;
        let line = Arc::new(encode(&ServerMsg::Reply { id, result }));
        self.queued.fetch_add(line.len(), Relaxed);
        let _ = self.tx.send(line);
    }
}

enum Command {
    Call(Caller, Call),
    /// The client is gone.
    Leave(Client),
    End,
}

pub struct Terminals {
    /// Of every shell.
    env: Env,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    stopped: bool,
    all: HashMap<ThreadId, Terminal>,
    /// Also of shells that were told to end.
    running: Vec<JoinHandle<()>>,
}

enum Terminal {
    Up {
        tell: UnboundedSender<Command>,
        pty: Weak<File>,
    },
    /// The last update, for the clients that have not asked for it yet.
    Ended(HashMap<Client, Update>),
}

impl Inner {
    fn tell(&mut self, caller: Caller, thread: ThreadId, call: Call) {
        let result = match self.all.get_mut(&thread) {
            Some(Terminal::Up { tell, .. }) => {
                let _ = tell.send(Command::Call(caller, call));
                return;
            }
            Some(Terminal::Ended(left)) if call == Call::Next => {
                let last = left.remove(&caller.client());
                if left.is_empty() {
                    self.all.remove(&thread);
                }
                last.map(Reply::Terminal)
            }
            _ => matches!(call, Call::Close | Call::End).then_some(Reply::Done),
        };
        caller.reply(result.ok_or_else(|| error(ErrorCode::Gone)));
    }
}

impl Terminals {
    pub fn new(env: Env) -> Self {
        Self {
            env: bc_engine::clean(env, &OTHERS),
            inner: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For the clients of the socket only: nothing else may reach a shell.
    pub async fn call(
        self: &Arc<Self>,
        hub: &Sender,
        caller: Caller,
        thread: ThreadId,
        call: Call,
    ) {
        let Call::Open(size) = call else {
            return self.lock().tell(caller, thread, call);
        };
        let (answer, cwd) = oneshot::channel();
        let _ = hub.send(Input::Folder(thread, answer).into()).await;
        match cwd.await {
            Ok(Some(cwd)) => self.open(caller, thread, cwd.into(), size),
            Ok(None) => caller.reply(Err(error(ErrorCode::NotFound))),
            Err(_) => caller.reply(Err(error(ErrorCode::Stopping))),
        }
    }

    fn open(self: &Arc<Self>, caller: Caller, thread: ThreadId, cwd: PathBuf, size: Size) {
        let mut inner = self.lock();
        if inner.stopped {
            return caller.reply(Err(error(ErrorCode::Stopping)));
        }
        if !matches!(inner.all.get(&thread), Some(Terminal::Up { .. })) {
            let size = emulator::fit(size);
            let (tell, commands) = unbounded_channel();
            let terminals = self.clone();
            let started = shell::open(size).and_then(|(pty, inside)| {
                let weak = Arc::downgrade(&pty);
                let run = move || {
                    session::run(&terminals, thread, &cwd, (pty, inside), size, commands);
                };
                let running = std::thread::Builder::new().name("terminal".into());
                Ok((weak, running.spawn(run)?))
            });
            match started {
                Ok((pty, running)) => {
                    inner.running.retain(|thread| !thread.is_finished());
                    inner.running.push(running);
                    inner.all.insert(thread, Terminal::Up { tell, pty });
                }
                Err(error) => return caller.reply(Err(session::failed(error))),
            }
        }
        // Before a shell that could not start is forgotten.
        inner.tell(caller, thread, Call::Open(size));
    }

    /// The end of a session. Nobody can call it while `last` runs, and afterwards they are told that it is gone.
    fn part(&self, thread: ThreadId, last: impl FnOnce() -> HashMap<Client, Update>) {
        let mut inner = self.lock();
        let left = last();
        if left.is_empty() {
            inner.all.remove(&thread);
        } else {
            inner.all.insert(thread, Terminal::Ended(left));
        }
    }

    pub fn leave(&self, client: Client) {
        self.lock().all.retain(|_, terminal| match terminal {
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

    /// The threads whose shell runs something.
    pub fn busy(&self) -> HashSet<ThreadId> {
        let inner = self.lock();
        let all = inner
            .all
            .iter()
            .filter_map(|(thread, terminal)| match terminal {
                Terminal::Up { pty, .. } => pty.upgrade().map(|pty| (*thread, pty)),
                Terminal::Ended(_) => None,
            });
        let busy = all.filter(|(_, pty)| shell::is_busy(pty));
        busy.map(|(thread, _)| thread).collect()
    }

    /// Ends all of them. No new one starts.
    pub fn stop(&self) {
        let mut inner = self.lock();
        inner.stopped = true;
        for terminal in inner.all.values() {
            if let Terminal::Up { tell, .. } = terminal {
                let _ = tell.send(Command::End);
            }
        }
    }

    /// Until nothing of them is left.
    pub fn wait(&self) {
        let until = Instant::now() + 3 * shell::GRACE;
        while self.lock().running.iter().any(|t| !t.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
