use super::emulator::{Emulator, Kept, fit};
use super::shell::{self, Inside, Pty, Shell, Wire};
use super::{Caller, Command, Commands, Left, Terminals, keys};
use crate::core::{
    Client, Input, Start, error,
    interactive::{Claim, News},
};
use crate::handover::Fd;
use bc_engine_claude::{Claude, Journal};
use bc_proto::RequestId;
use bc_proto::terminal::{Call, Screen, Size, Update};
use bc_proto::{CallError, ErrorCode, Reply, ThreadId};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const PACE: Duration = Duration::from_millis(8);
/// Whoever starts a program or ends it causes output or input at that moment. A program that ends sooner than this is
/// not worth a word.
const LOOK: Duration = Duration::from_millis(300);
const READ: usize = 64 * 1024;
/// A program that leaves this much unread gets no more.
const MAX_UNREAD: usize = 1024 * 1024;
/// What a shell left behind is less. Something in the background can go on writing.
const MAX_REST: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Follow {
    instance: RequestId,
    journal: Journal,
    #[serde(default)]
    detached: bool,
    #[serde(default)]
    other: Option<String>,
    #[serde(default)]
    switching: bool,
}

impl Follow {
    async fn read(&mut self, terminals: &Terminals, id: ThreadId, pid: i32, last: bool) {
        let hub = &terminals.hub;
        let instance = self.instance;
        let send = |news| hub.send(Input::Interactive(id, instance, news).into());
        // Even after detaching, /resume can move the same process to yet another live thread.
        if !last && let Some(current) = self.journal.current(pid) {
            let other = (current != self.journal.id()).then_some(current);
            if other != self.other {
                self.other = other;
                let claim = self.other.as_ref().map(|session| {
                    let homes = crate::hub::claude_homes(&terminals.in_use.borrow());
                    Claim {
                        session: session.clone(),
                        homes: Claude::shared(self.journal.home(), &homes),
                    }
                });
                let _ = send(News::Switched(claim)).await;
            }
        }
        if self.detached {
            return;
        }
        let mut finish = last || self.switching;
        self.switching |= self.other.is_some();
        loop {
            let mut events = vec![];
            let result = catch_unwind(AssertUnwindSafe(|| {
                self.journal.drain(finish, |batch| events.push(batch))
            }));
            for batch in events {
                let _ = send(News::Records(batch)).await;
            }
            match result {
                Ok(Ok(true)) if finish => continue,
                Ok(Ok(_)) if !self.switching => return,
                // Give an unfinished original record one more poll before the final drain.
                Ok(Ok(_)) if !finish && self.journal.unfinished() => return,
                Ok(Ok(_)) if !finish => finish = true,
                _ => {
                    self.detached = true;
                    let _ = send(News::Detached).await;
                    return;
                }
            }
        }
    }
}

struct Session {
    claude: Option<Box<Follow>>,
    failure: Option<String>,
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
    New(Inside, Size),
    Claude(Inside, Size, RequestId, Box<Start>),
    /// From the daemon before this one.
    Taken(Box<Left>),
}

impl Begin {
    pub(super) fn instance(&self) -> Option<RequestId> {
        match self {
            Self::New(..) => None,
            Self::Claude(_, _, instance, _) => Some(*instance),
            Self::Taken(left) => left.claude.as_ref().map(|f| f.instance),
        }
    }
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
    let instance = begin.instance();
    let taken = matches!(begin, Begin::Taken(_));
    let hub = &terminals.hub;
    let news = |instance, event| {
        let _ = hub.blocking_send(Input::Interactive(id, instance, event).into());
    };
    let started = runtime.map_err(failed).and_then(|runtime| {
        let begun = runtime.block_on(async {
            match begin {
                Begin::New(inside, size) => {
                    let shell =
                        Shell::start(&terminals.env, cwd, &pty, inside, &terminals.silent, None);
                    let shell = shell.await?;
                    let emulator = match terminals.kept(id) {
                        Some(before) => Emulator::under(before, size),
                        None => Emulator::new(size),
                    };
                    Ok((shell, emulator, VecDeque::new(), false, None))
                }
                Begin::Claude(inside, size, instance, start) => {
                    let problem = |message: String| CallError {
                        code: ErrorCode::Internal,
                        message,
                    };
                    if let Some(tree) = &start.worktree
                        && let Some(head) = crate::worktree::bring_back(tree).map_err(problem)?
                    {
                        let _ = hub.send(Input::Head(id, head, true).into()).await;
                    }
                    // The shell environment has already lost BATTLECRUISER_CLAUDE.
                    let env = std::env::vars_os()
                        .filter(|(name, _)| {
                            !super::OTHERS.iter().any(|prefix| {
                                name.as_encoded_bytes().starts_with(prefix.as_bytes())
                            })
                        })
                        .collect();
                    let homes = crate::hub::claude_homes(&terminals.in_use.borrow());
                    let (mut launch, journal) =
                        Claude::interactive_in(start.spec(env), &homes).map_err(problem)?;
                    launch
                        .env
                        .push((bc_proto::home::THREAD_VAR.into(), id.0.to_string().into()));
                    let shell = Shell::start(
                        &launch.env,
                        cwd,
                        &pty,
                        inside,
                        &terminals.silent,
                        Some(&launch),
                    )
                    .await?;
                    let follow = Follow {
                        instance,
                        journal,
                        detached: false,
                        other: None,
                        switching: false,
                    };
                    Ok((
                        shell,
                        Emulator::new(size),
                        VecDeque::new(),
                        false,
                        Some(Box::new(follow)),
                    ))
                }
                Begin::Taken(left) => {
                    let shell = Shell::take(left.pid, left.inside.take()).map_err(failed)?;
                    let emulator = Emulator::take(left.screen);
                    Ok((shell, emulator, left.input.into(), left.used, left.claude))
                }
            }
        })?;
        Ok((runtime, begun))
    });
    let (runtime, (mut shell, emulator, input, used, claude)) = match started {
        Ok(started) => started,
        Err(error) => {
            if let Some(instance) = instance {
                terminals.lock().claude.remove(&instance);
                return news(instance, News::Ended(Some(error.message)));
            }
            return terminals.fail(id, commands, error);
        }
    };
    if let Some(instance) = instance
        && !taken
    {
        news(instance, News::Ready);
    }
    let pid = shell.process.id();
    let mut session = Session {
        claude,
        failure: None,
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
        look: (taken && instance.is_none()).then(Instant::now),
    };
    let serving = session.serve(&mut shell, &mut commands, terminals, id);
    let serving = AssertUnwindSafe(|| runtime.block_on(serving));
    if !matches!(catch_unwind(serving), Ok(Ok(()))) {
        log!("The terminal of thread {} failed", id.0);
        session.emulator = Emulator::new(session.emulator.size());
        session.failure = Some("The terminal disconnected unexpectedly.".into());
        session.leaves = false;
    }
    if session.leaves {
        terminals.leave_one(session.leave(id, cwd, shell));
        if let Some(instance) = instance {
            news(instance, News::Left);
        }
        return;
    }
    if let Some(mut follow) = session.claude.take() {
        let failure = session.failure.take();
        session.end();
        runtime.block_on(shell.end(pty));
        runtime.block_on(follow.read(terminals, id, pid, true));
        terminals.lock().claude.remove(&follow.instance);
        return news(follow.instance, News::Ended(failure));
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
        terminals: &Terminals,
        id: ThreadId,
    ) -> io::Result<()> {
        let hub = &terminals.hub;
        let wire = Wire::new(&self.pty, shell)?;
        let mut buf = vec![0; READ];
        let mut poll = Instant::now() + LOOK;
        while !self.ended {
            self.publish();
            if let Some(follow) = &mut self.claude
                && poll <= Instant::now()
            {
                follow.read(terminals, id, shell.process.id(), false).await;
                poll = Instant::now() + LOOK;
            }
            if self.look.is_some_and(|at| at <= Instant::now()) {
                let runs = shell::has_program(&self.pty);
                let told =
                    runs == self.runs || hub.try_send(Input::Program(id, runs).into()).is_ok();
                self.look = (!told).then(|| Instant::now() + LOOK);
                self.runs = if told { runs } else { self.runs };
            }
            let mut wake = self.wake();
            if self.claude.is_some() {
                wake = Some(wake.map_or(poll, |at| at.min(poll)));
            }
            tokio::select! {
                biased;
                Some(command) = commands.recv() => self.obey(command),
                status = shell.process.wait() => {
                    if let Ok(status) = status && !status.success() {
                        self.failure = Some(format!("Claude Code exited with {status}."));
                    }
                    self.rest(&wire, &mut buf).await;
                    self.ended = true;
                }
                wrote = wire.write(self.input.as_slices().0), if !self.input.is_empty() => {
                    self.input.drain(..wrote?);
                    self.input.shrink_to(READ);
                }
                n = wire.read(&mut buf) => match n {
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
            self.rest(&wire, &mut buf).await;
        }
        self.release();
        Ok(())
    }

    /// What there is to read already.
    async fn rest(&mut self, wire: &Wire, buf: &mut [u8]) {
        let mut rest = MAX_REST;
        while let Ok(n) = wire.rest(buf).await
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
        if self.claude.is_none() {
            self.look.get_or_insert_with(|| Instant::now() + LOOK);
        }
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
            claude: self.claude,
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
