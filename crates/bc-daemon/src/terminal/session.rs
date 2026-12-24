use super::emulator::{Emulator, fit};
use super::shell::{self, Pty, Shell};
use super::{Caller, Command, Terminals, keys};
use crate::core::{Client, error};
use bc_proto::terminal::{Call, Screen, Size, Update};
use bc_proto::{CallError, ErrorCode, Reply, ThreadId};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc::UnboundedReceiver;

const PACE: Duration = Duration::from_millis(8);
const READ: usize = 64 * 1024;
/// A program that leaves this much unread gets no more.
const MAX_UNREAD: usize = 1024 * 1024;
/// What a shell left behind is less. Something in the background can go on writing.
const MAX_REST: usize = 4 * 1024 * 1024;

struct Session {
    pty: Pty,
    emulator: Emulator,
    /// Goes up when the screen may have changed.
    version: u64,
    ended: bool,
    /// What the program has not read.
    input: VecDeque<u8>,
    viewers: Vec<Viewer>,
}

struct Viewer {
    client: Client,
    sent: Screen,
    version: u64,
    /// The earliest time for the next update.
    due: Instant,
    /// Waits for it.
    next: Option<Caller>,
}

/// All of the life of a shell. Ends when nothing of it is left.
pub fn run(
    terminals: &Terminals,
    id: ThreadId,
    cwd: &Path,
    (pty, inside): (Pty, OwnedFd),
    size: Size,
    mut commands: UnboundedReceiver<Command>,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let started = runtime.map_err(failed).and_then(|runtime| {
        let within = runtime.enter();
        let shell = Shell::start(&terminals.env, cwd, inside)?;
        drop(within);
        Ok((runtime, shell))
    });
    let (runtime, mut shell) = match started {
        Ok(started) => started,
        Err(error) => {
            return terminals.part(id, || {
                while let Ok(command) = commands.try_recv() {
                    if let Command::Call(caller, _) = command {
                        caller.reply(Err(error.clone()));
                    }
                }
                HashMap::new()
            });
        }
    };
    let mut session = Session {
        pty: pty.clone(),
        emulator: Emulator::new(size),
        version: 0,
        ended: false,
        input: VecDeque::new(),
        viewers: vec![],
    };
    let serving = AssertUnwindSafe(|| runtime.block_on(session.serve(&mut shell, &mut commands)));
    if !matches!(catch_unwind(serving), Ok(Ok(()))) {
        log!("The terminal of thread {} failed", id.0);
        session.emulator = Emulator::new(size);
    }
    session.ended = true;
    terminals.part(id, || {
        while let Ok(command) = commands.try_recv() {
            session.obey(command);
        }
        session.part()
    });
    drop(session);
    runtime.block_on(shell.end(pty));
}

pub fn failed(error: io::Error) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: format!("Could not open a terminal: {error}."),
    }
}

impl Session {
    async fn serve(
        &mut self,
        shell: &mut Shell,
        commands: &mut UnboundedReceiver<Command>,
    ) -> io::Result<()> {
        let pty = AsyncFd::new(self.pty.clone())?;
        let mut buf = vec![0; READ];
        while !self.ended {
            let wake = self.wake();
            tokio::select! {
                biased;
                Some(command) = commands.recv() => self.obey(command),
                _ = shell.child.wait() => {
                    let mut rest = MAX_REST;
                    while let Ok(n) = read(&self.pty, &mut buf) && n > 0 && rest > 0 {
                        self.show(&buf[..n]);
                        rest = rest.saturating_sub(n);
                    }
                    self.ended = true;
                }
                wrote = pty.async_io(Interest::WRITABLE, |pty| (&**pty).write(self.input.as_slices().0)),
                    if !self.input.is_empty() =>
                {
                    self.input.drain(..wrote?);
                    self.input.shrink_to(READ);
                }
                n = pty.async_io(Interest::READABLE, |pty| read(pty, &mut buf)) => {
                    self.show(&buf[..n?]);
                }
                _ = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now).into()), if wake.is_some() => {
                    if self.emulator.held_until().is_some_and(|until| until <= Instant::now()) {
                        self.emulator.release();
                        self.version += 1;
                    }
                }
            }
            self.publish();
        }
        Ok(())
    }

    fn show(&mut self, bytes: &[u8]) {
        self.emulator.feed(bytes);
        self.version += 1;
        let answers = self.emulator.answers();
        if self.input.len() < MAX_UNREAD {
            self.input.extend(answers);
        }
    }

    /// When there is something to do although nothing happens.
    fn wake(&self) -> Option<Instant> {
        let waiting = self.viewers.iter().filter(|v| v.is_behind(self.version));
        let held = self.emulator.held_until();
        waiting.map(|viewer| viewer.due).chain(held).min()
    }

    fn publish(&mut self) {
        let now = Instant::now();
        let ready = |viewer: &Viewer| viewer.due <= now && viewer.is_behind(self.version);
        if !self.viewers.iter().any(ready) {
            return;
        }
        let screen = self.screen();
        for viewer in self.viewers.iter_mut().filter(|viewer| ready(viewer)) {
            viewer.version = self.version;
            if let Some(update) = screen.since(&viewer.sent)
                && let Some(caller) = viewer.next.take()
            {
                caller.reply(Ok(Reply::Terminal(update)));
                viewer.sent = screen.clone();
                viewer.due = now + PACE;
            }
        }
    }

    fn screen(&self) -> Screen {
        let mut screen = self.emulator.screen();
        screen.frame.ended = self.ended;
        screen
    }

    fn resize(&mut self, size: Size) {
        let size = fit(size);
        if size != self.emulator.size() && shell::resize(&self.pty, size).is_ok() {
            self.emulator.resize(size);
            self.version += 1;
        }
    }

    fn viewer(&mut self, client: Client) -> Option<&mut Viewer> {
        self.viewers.iter_mut().find(|v| v.client == client)
    }

    fn close(&mut self, client: Client) {
        for viewer in self.viewers.extract_if(.., |v| v.client == client) {
            if let Some(next) = viewer.next {
                next.reply(Err(error(ErrorCode::Gone)));
            }
        }
    }

    fn obey(&mut self, command: Command) {
        let (caller, call) = match command {
            Command::Call(caller, call) => (caller, call),
            Command::Leave(client) => return self.close(client),
            Command::End => {
                self.ended = true;
                return;
            }
        };
        let client = caller.client();
        let result = match call {
            Call::Open(size) => {
                self.close(client);
                self.resize(size);
                let screen = self.screen();
                let all = Update {
                    frame: screen.frame,
                    rows: vec![],
                };
                let all = screen.since(&Screen::default()).unwrap_or(all);
                self.viewers.push(Viewer {
                    client,
                    sent: screen,
                    version: self.version,
                    due: Instant::now() + PACE,
                    next: None,
                });
                Ok(Reply::Terminal(all))
            }
            Call::Next => match self.viewer(client) {
                Some(viewer) => match viewer.next.replace(caller) {
                    Some(before) => return before.reply(Err(error(ErrorCode::Gone))),
                    None => return,
                },
                None => Err(error(ErrorCode::Gone)),
            },
            Call::Lines { from, to } => Ok(Reply::Lines(self.emulator.lines(from, to))),
            Call::Input(_) if self.input.len() >= MAX_UNREAD => Err(error(ErrorCode::Busy)),
            Call::Input(input) => {
                self.input.extend(keys::bytes(input, self.emulator.mode()));
                Ok(Reply::Done)
            }
            Call::Resize(size) => {
                self.resize(size);
                Ok(Reply::Done)
            }
            Call::Close => {
                self.close(client);
                Ok(Reply::Done)
            }
            Call::End => {
                self.ended = true;
                Ok(Reply::Done)
            }
        };
        caller.reply(result);
    }

    /// The last answers. What it returns is for clients that have not asked for theirs yet.
    fn part(&mut self) -> HashMap<Client, Update> {
        let screen = self.screen();
        let mut left = HashMap::new();
        for viewer in self.viewers.drain(..) {
            match (screen.since(&viewer.sent), viewer.next) {
                (Some(update), Some(caller)) => caller.reply(Ok(Reply::Terminal(update))),
                (Some(update), None) => {
                    left.insert(viewer.client, update);
                }
                (None, Some(caller)) => caller.reply(Err(error(ErrorCode::Gone))),
                (None, None) => {}
            }
        }
        left
    }
}

impl Viewer {
    fn is_behind(&self, version: u64) -> bool {
        self.next.is_some() && self.version != version
    }
}

/// As much as there is and fits.
fn read(mut pty: &std::fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match pty.read(&mut buf[n..]) {
            Ok(0) if n == 0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(0) => break,
            Ok(more) => n += more,
            Err(_) if n > 0 => break,
            Err(error) => return Err(error),
        }
    }
    Ok(n)
}
