use super::emulator::{Emulator, fit};
use super::shell::{self, Pty, Shell};
use super::{Caller, Command, Commands, Terminals, keys};
use crate::core::{Client, Input, error};
use bc_proto::terminal::{Call, Screen, Size, Update};
use bc_proto::{CallError, ErrorCode, Reply, ThreadId};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

pub const PACE: Duration = Duration::from_millis(8);
/// Whoever starts a program or ends it causes output or input at that moment. A program that ends sooner than this is
/// not worth a word.
const LOOK: Duration = Duration::from_millis(300);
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
    /// Whether a program is in front, as the hub knows it, and when to look again.
    runs: bool,
    look: Option<Instant>,
}

struct Viewer {
    client: Client,
    sent: Screen,
    /// Of the session, when that was sent. 0 before the first.
    version: u64,
    /// The earliest time for the next update.
    due: Instant,
    /// Waits for it.
    next: Option<Caller>,
}

/// All of the life of a shell. Ends when nothing of it is left.
pub fn run(
    terminals: &Arc<Terminals>,
    id: ThreadId,
    cwd: &Path,
    (pty, inside): (Pty, OwnedFd),
    size: Size,
    mut commands: Commands,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let started = runtime.map_err(failed).and_then(|runtime| {
        let shell =
            runtime.block_on(Shell::start(&terminals.env, cwd, inside, &terminals.silent))?;
        Ok((runtime, shell))
    });
    let (runtime, mut shell) = match started {
        Ok(started) => started,
        Err(error) => return terminals.fail(id, commands, error),
    };
    let mut session = Session {
        pty: pty.clone(),
        emulator: Emulator::new(size),
        version: 1,
        ended: false,
        input: VecDeque::new(),
        viewers: vec![],
        runs: false,
        look: None,
    };
    let hub = &terminals.hub;
    let tell = |runs| hub.try_send(Input::Program(id, runs).into()).is_ok();
    let serving = session.serve(&mut shell, &mut commands, tell);
    let serving = AssertUnwindSafe(|| runtime.block_on(serving));
    if !matches!(catch_unwind(serving), Ok(Ok(()))) {
        log!("The terminal of thread {} failed", id.0);
        session.emulator = Emulator::new(size);
    }
    if session.runs {
        let _ = hub.blocking_send(Input::Program(id, false).into());
    }
    let left = session.end();
    terminals.ended(id, cwd, commands, left);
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
        commands: &mut Commands,
        tell: impl Fn(bool) -> bool,
    ) -> io::Result<()> {
        let pty = AsyncFd::new(self.pty.clone())?;
        let mut buf = vec![0; READ];
        while !self.ended {
            self.publish();
            if self.look.is_some_and(|at| at <= Instant::now()) {
                let runs = shell::has_program(&self.pty);
                let told = runs == self.runs || tell(runs);
                self.look = (!told).then(|| Instant::now() + LOOK);
                self.runs = if told { runs } else { self.runs };
            }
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
                        self.release();
                    }
                }
            }
        }
        self.release();
        Ok(())
    }

    fn show(&mut self, bytes: &[u8]) {
        let answers = self.emulator.feed(bytes);
        self.changed(answers);
    }

    /// Shows what the program held back.
    fn release(&mut self) {
        let answers = self.emulator.release();
        self.changed(answers);
    }

    fn changed(&mut self, answers: Vec<u8>) {
        self.version += 1;
        self.look_soon();
        if self.input.len() < MAX_UNREAD {
            self.input.extend(answers);
        }
    }

    fn look_soon(&mut self) {
        self.look.get_or_insert_with(|| Instant::now() + LOOK);
    }

    /// When there is something to do although nothing happens.
    fn wake(&self) -> Option<Instant> {
        let waiting = self.viewers.iter().filter(|v| v.is_behind(self.version));
        let held = self.emulator.held_until();
        let due = waiting.map(|viewer| viewer.due);
        due.chain(held).chain(self.look).min()
    }

    fn publish(&mut self) {
        let now = Instant::now();
        let ready = |viewer: &Viewer| viewer.due <= now && viewer.is_behind(self.version);
        if !self.viewers.iter().any(ready) {
            return;
        }
        let screen = self.emulator.screen();
        for viewer in self.viewers.iter_mut().filter(|viewer| ready(viewer)) {
            viewer.version = self.version;
            if let Some(update) = screen.since(&viewer.sent)
                && let Some(caller) = viewer.next.take()
            {
                caller.reply(Ok(Reply::Terminal(update)));
                viewer.sent = screen.clone();
                // Two can follow each other at once. When more do, output floods.
                viewer.due = now.max(viewer.due + PACE);
            }
        }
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
        self.viewers.retain(|viewer| viewer.client != client);
    }

    /// Dropping a caller tells it that what it wants is gone.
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
        match self.viewer(client) {
            // The person waits for what a key does.
            Some(viewer) if matches!(call, Call::Input(_)) => {
                viewer.due = viewer.due.min(Instant::now());
            }
            None if !matches!(call, Call::Open(_) | Call::Show(_)) => return,
            _ => {}
        }
        let reply = match call {
            Call::Open(size) | Call::Show(size) => {
                self.close(client);
                self.resize(size);
                return self.viewers.push(Viewer {
                    client,
                    sent: Screen::default(),
                    version: 0,
                    due: Instant::now(),
                    next: Some(caller),
                });
            }
            Call::Next => {
                if let Some(viewer) = self.viewer(client) {
                    viewer.next = Some(caller);
                }
                return;
            }
            Call::Lines { from, to } => Reply::Lines(self.emulator.lines(from, to)),
            Call::Input(_) if self.input.len() >= MAX_UNREAD => {
                return caller.reply(Err(error(ErrorCode::Busy)));
            }
            Call::Input(input) => {
                self.look_soon();
                self.input.extend(keys::bytes(input, self.emulator.mode()));
                Reply::Done
            }
            Call::Resize(size) => {
                self.resize(size);
                Reply::Done
            }
            Call::Colors(colors) => {
                self.emulator.colors(colors);
                Reply::Done
            }
            Call::Close => {
                self.close(client);
                Reply::Done
            }
            Call::End => {
                self.ended = true;
                Reply::Done
            }
        };
        caller.reply(Ok(reply));
    }

    /// Tells those who wait, and returns the last update of the others.
    fn end(mut self) -> HashMap<Client, Update> {
        let mut screen = self.emulator.screen();
        screen.frame.ended = true;
        let mut left = HashMap::new();
        for viewer in self.viewers.drain(..) {
            match (screen.since(&viewer.sent), viewer.next) {
                (Some(update), Some(caller)) => caller.reply(Ok(Reply::Terminal(update))),
                (Some(update), None) => {
                    left.insert(viewer.client, update);
                }
                (None, _) => {}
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
