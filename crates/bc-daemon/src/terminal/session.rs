use super::emulator::{Emulator, Kept, fit};
use super::shell::{self, Pty, Shell};
use super::{Caller, Command, Commands, Left, Terminals, keys};
use crate::core::{Client, Input, error};
use crate::handover::Fd;
use crate::process::Process;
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
    /// It ended here, but the shell goes on in the next daemon.
    leaves: bool,
    /// It ended because the daemon stops.
    stops: bool,
    /// Somebody did something in it. Until then it shows no more than the one before did.
    used: bool,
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

pub enum Begin {
    New(OwnedFd, Size),
    /// From the daemon before this one.
    Taken(Box<Left>),
}

/// All of the life of a shell. Ends when nothing of it is left, or when another daemon takes it over.
pub fn run(
    terminals: &Arc<Terminals>,
    id: ThreadId,
    cwd: &Path,
    pty: Pty,
    begin: Begin,
    mut commands: Commands,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let taken = matches!(begin, Begin::Taken(_));
    let started = runtime.map_err(failed).and_then(|runtime| {
        let begun = runtime.block_on(async {
            match begin {
                Begin::New(inside, size) => {
                    let shell = Shell::start(&terminals.env, cwd, inside, &terminals.silent);
                    let shell = shell.await?;
                    let emulator = match terminals.kept(id) {
                        Some(before) => Emulator::under(before, size),
                        None => Emulator::new(size),
                    };
                    Ok((shell, emulator, VecDeque::new(), false))
                }
                Begin::Taken(left) => {
                    let shell = Shell {
                        process: Process::take(left.pid).map_err(failed)?,
                        inside: left.inside.take(),
                    };
                    let emulator = Emulator::take(left.screen);
                    Ok((shell, emulator, left.input.into(), left.used))
                }
            }
        })?;
        Ok((runtime, begun))
    });
    let (runtime, (mut shell, emulator, input, used)) = match started {
        Ok(started) => started,
        Err(error) => return terminals.fail(id, commands, error),
    };
    let mut session = Session {
        pty: pty.clone(),
        emulator,
        version: 1,
        ended: false,
        leaves: false,
        stops: false,
        used,
        input,
        viewers: vec![],
        runs: false,
        // The hub does not know what runs in one that was taken over.
        look: taken.then(Instant::now),
    };
    let hub = &terminals.hub;
    let tell = |runs| hub.try_send(Input::Program(id, runs).into()).is_ok();
    let serving = session.serve(&mut shell, &mut commands, tell);
    let serving = AssertUnwindSafe(|| runtime.block_on(serving));
    if !matches!(catch_unwind(serving), Ok(Ok(()))) {
        log!("The terminal of thread {} failed", id.0);
        session.emulator = Emulator::new(session.emulator.size());
        session.leaves = false;
    }
    if session.leaves {
        return terminals.leave_one(session.leave(id, cwd, shell));
    }
    if session.runs {
        let _ = hub.blocking_send(Input::Program(id, false).into());
    }
    let (used, stops) = (session.used, session.stops);
    let (left, screen) = session.end();
    if !stops {
        terminals.drop_kept(id);
    } else if used && let Err(error) = terminals.keep(id, &screen) {
        log!("Cannot keep the screen of thread {}: {error}", id.0);
    }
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
                _ = shell.process.wait() => {
                    self.rest(&mut buf);
                    self.ended = true;
                }
                wrote = pty.async_io(Interest::WRITABLE, |pty| (&**pty).write(self.input.as_slices().0)),
                    if !self.input.is_empty() =>
                {
                    self.input.drain(..wrote?);
                    self.input.shrink_to(READ);
                }
                n = pty.async_io(Interest::READABLE, |pty| read(pty, &mut buf)) => match n {
                    // A Mac closes the terminal of a shell that ends, an instant before the shell is gone.
                    Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                        let _ = tokio::time::timeout(shell::GRACE, shell.process.wait()).await;
                        self.ended = true;
                    }
                    n => self.show(&buf[..n?]),
                },
                _ = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now).into()), if wake.is_some() => {
                    if self.emulator.held_until().is_some_and(|until| until <= Instant::now()) {
                        self.release();
                    }
                }
            }
        }
        if self.leaves {
            // A program writes an escape sequence as a whole, so this ends between two.
            self.rest(&mut buf);
        }
        self.release();
        Ok(())
    }

    /// What there is to read already.
    fn rest(&mut self, buf: &mut [u8]) {
        let mut rest = MAX_REST;
        while let Ok(n) = read(&self.pty, buf)
            && n > 0
            && rest > 0
        {
            self.show(&buf[..n]);
            rest = rest.saturating_sub(n);
        }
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
            // Two can follow each other at once. When more do, output floods, even if it changes nothing on the screen.
            viewer.due = now.max(viewer.due + PACE);
            if let Some(update) = screen.since(&viewer.sent)
                && let Some(caller) = viewer.next.take()
            {
                caller.reply(Ok(Reply::Terminal(update)));
                viewer.sent = screen.clone();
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
            Command::Stop => {
                (self.ended, self.stops) = (true, true);
                return;
            }
            Command::HandOver => {
                (self.ended, self.leaves) = (true, true);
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
                let bytes = keys::bytes(input, self.emulator.mode());
                self.used |= !bytes.is_empty();
                self.input.extend(bytes);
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

    /// Nobody hears that it ended, for it did not. The clients ask the next daemon.
    fn leave(self, thread: ThreadId, cwd: &Path, shell: Shell) -> Left {
        for caller in self.viewers.into_iter().filter_map(|viewer| viewer.next) {
            caller.forget();
        }
        let pid = shell.process.id();
        shell.process.leave();
        Left {
            thread,
            cwd: cwd.into(),
            pid,
            pty: Fd::leave(self.pty),
            inside: Fd::leave(shell.inside),
            input: self.input.into(),
            screen: self.emulator.leave(),
            used: self.used,
        }
    }

    /// Tells those who wait, and returns the last update of the others.
    fn end(mut self) -> (HashMap<Client, Update>, Kept) {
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
        (left, self.emulator.leave())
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
