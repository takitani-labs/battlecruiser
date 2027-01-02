mod lines;
mod outside;
pub(crate) mod past;
#[cfg(test)]
mod tests;

use crate::core::{Control, Input, Start};
use crate::handover::{Fd, base64};
use crate::hub::{Engines, InUse, Sender};
use crate::pictures::{Pictures, looks};
use crate::system::{self, Process, Tree};
use crate::worktree;
use anyhow::{Context as _, Result as Checked};
use bc_engine::system::native;
use bc_engine::{Command, Cx, Engine, Event, Key, Launch, Protocol, Session, Spec};
use bc_proto::{Failure, ThreadId, home};
use lines::{Line, Lines};
use outside::Outside;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command as Program};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until};

const MAX_LINE: usize = 80 * 1024 * 1024;

#[cfg(unix)]
pub(crate) use crate::machines::checks::hint as check_hint;
#[cfg(not(unix))]
pub(crate) fn check_hint(_: &Path, _: ThreadId, _: &str) -> Option<&'static str> {
    None
}

/// What there is for every agent.
pub struct Known {
    pub engines: Engines,
    pub home: PathBuf,
    pub pictures: Arc<Pictures>,
    pub in_use: InUse,
    /// The daemon itself, for agents that open threads.
    pub exe: PathBuf,
}

/// A running agent as one daemon leaves it to the next. The process and its pipes stay what they are.
#[derive(Serialize, Deserialize)]
pub struct Left {
    engine: String,
    pid: i32,
    stdin: Fd,
    stdout: Fd,
    stderr: Fd,
    protocol: Value,
    /// Read, but not a whole line yet.
    #[serde(with = "base64")]
    read: Vec<u8>,
    /// For the agent, which has not taken it yet.
    #[serde(with = "base64")]
    unsent: Vec<u8>,
    #[serde(with = "base64")]
    tail: Vec<u8>,
    #[serde(default)]
    outside: outside::Kept,
}

impl Left {
    pub fn fds(&self) -> [Fd; 3] {
        [self.stdin, self.stdout, self.stderr]
    }

    pub fn protocol(&self, engines: &[Box<dyn Engine>]) -> Checked<Box<dyn Protocol>> {
        let engine = engines.iter().find(|e| e.name() == self.engine);
        let engine = engine.with_context(|| format!("There is no engine {}", self.engine))?;
        engine
            .restore(self.protocol.clone())
            .with_context(|| format!("Can't go on with a session of {}", self.engine))
    }
}

/// How the task of an agent ends.
pub enum End {
    Exit(Failure),
    Left(Box<Left>),
}

/// An agent that is there, whichever daemon started it.
struct Running {
    engine: String,
    process: Process,
    tree: Tree,
    stdin: ChildStdin,
    stdout: ChildStdout,
    stderr: ChildStderr,
    protocol: Box<dyn Protocol>,
    read: Vec<u8>,
    unsent: Vec<u8>,
    tail: Vec<u8>,
    outside: outside::Kept,
}

impl Running {
    /// `None` without a pipe.
    fn new(
        engine: String,
        (mut child, tree): (Child, Tree),
        protocol: Box<dyn Protocol>,
    ) -> Option<Self> {
        Some(Self {
            engine,
            tree,
            stdin: child.stdin.take()?,
            stdout: child.stdout.take()?,
            stderr: child.stderr.take()?,
            process: Process::Started(child),
            protocol,
            read: vec![],
            unsent: vec![],
            tail: vec![],
            outside: outside::Kept::default(),
        })
    }

    fn take(left: Left, process: Process, protocol: Box<dyn Protocol>) -> io::Result<Self> {
        Ok(Self {
            engine: left.engine,
            process,
            tree: Tree::take(left.pid),
            stdin: ChildStdin::from_std(left.stdin.take().into())?,
            stdout: ChildStdout::from_std(left.stdout.take().into())?,
            stderr: ChildStderr::from_std(left.stderr.take().into())?,
            protocol,
            read: left.read,
            unsent: left.unsent,
            tail: left.tail,
            outside: left.outside,
        })
    }
}

impl Start {
    pub fn spec(self, env: bc_engine::Env) -> Spec {
        Spec {
            cwd: native(&self.cwd),
            home: native(&self.home),
            resume: self.resume,
            copy_of: self.copy_of,
            model: self.config.model,
            effort: self.config.effort,
            ultracode: self.config.ultracode,
            mode: self.config.mode.map(Into::into),
            first_model: self.first_model,
            own_effort: self.own_effort,
            env,
        }
    }
}

fn session(
    known: [PathBuf; 2],
    engines: Engines,
    in_use: InUse,
    id: ThreadId,
    mut start: Start,
    hub: &Sender,
) -> Result<Session, Failure> {
    if let Some(worktree) = &start.worktree {
        let back = worktree::bring_back(worktree).map_err(|error| Failure::Exited {
            code: None,
            signal: None,
            error,
        })?;
        if let Some(head) = back {
            let _ = hub.blocking_send(Input::Head(id, head, true).into());
        }
    }
    let cwd = native(&start.cwd);
    // The dot asks for the right to enter it too.
    if let Err(error) = cwd.join(".").metadata() {
        return Err(match error.kind() {
            io::ErrorKind::PermissionDenied => not_started(&cwd, &error),
            _ => Failure::NoFolder { path: start.cwd },
        });
    }
    let Some(engine) = engines.iter().find(|e| e.name() == start.engine) else {
        return Err(Failure::NoProgram { path: start.engine });
    };
    let opens = start.opens;
    let route = start.config.teleport.take();
    let account = start.config.account;
    let spec = start.spec(std::env::vars_os().collect());
    if engine.name() == "claude" && spec.resume.is_some() {
        let homes = crate::hub::claude_homes(&in_use.borrow());
        bc_engine_claude::Claude::check_session(&spec, &homes)
            .map_err(|message| Failure::Agent { message })?;
    }
    let mut session = match route {
        None if engine.name() == "codex" && spec.copy_of.is_some() => {
            let index = known[1].join("codex-index").join(account.0.to_string());
            bc_engine_codex::Codex::fork(spec, &index)?
        }
        None => engine.session(spec)?,
        #[cfg(unix)]
        Some(route) if engine.name() == "codex" => {
            crate::machines::teleport::session(&known[0], &known[1], *route, spec)?
        }
        Some(_) => {
            return Err(Failure::Agent {
                message: "Teleport requires native Codex on Linux or macOS.".into(),
            });
        }
    };
    session
        .launch
        .env
        .push((home::THREAD_VAR.into(), id.0.to_string().into()));
    if opens {
        let [exe, dir] = known;
        session.launch.env.extend([
            (home::HOME_VAR.into(), dir.into()),
            (home::DAEMON_VAR.into(), exe.into()),
        ]);
    }
    Ok(session)
}

/// The system does not say what its error is about.
fn not_started(path: &Path, error: &io::Error) -> Failure {
    Failure::Exited {
        code: None,
        signal: None,
        error: format!("{}: {error}", path.display()),
    }
}

fn spawn(l: &Launch) -> io::Result<(Child, Tree)> {
    let mut cmd = Program::new(&l.program);
    cmd.args(&l.args)
        .current_dir(&l.cwd)
        .env_clear()
        .envs(l.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    system::spawn(&mut cmd)
}

/// One agent waits for its own line, including the protocol's encoding of the pictures.
async fn tell(
    mut protocol: Box<dyn Protocol>,
    what: Control,
    pictures: &Arc<Pictures>,
    home: &Path,
    mut cx: Cx,
) -> (Box<dyn Protocol>, Cx) {
    match what {
        Control::Command(command) => protocol.command(command, &mut cx),
        Control::Message {
            request,
            history,
            prompt,
        } => {
            let tabs = bc_proto::tab_marks(&prompt.text).next().is_some();
            let links = bc_proto::link_marks(&prompt.text).next().is_some();
            let blocking = tabs || links || !prompt.pictures.is_empty();
            let home = (tabs || links).then(|| home.to_owned());
            let pictures = pictures.clone();
            let send = move || {
                let text = if let Some(home) = home {
                    let expanded = if tabs {
                        match crate::browser::expand(&home, prompt.text) {
                            Ok(text) => text,
                            Err(_) => {
                                cx.events.push(Event::Unread(request));
                                return (protocol, cx);
                            }
                        }
                    } else {
                        prompt.text
                    };
                    if links {
                        match crate::links::files::expand(&home, expanded) {
                            Ok(text) => text,
                            Err(_) => {
                                cx.events.push(Event::Unread(request));
                                return (protocol, cx);
                            }
                        }
                    } else {
                        expanded
                    }
                } else {
                    prompt.text
                };
                match pictures.images(&prompt.pictures) {
                    Ok(pictures) => protocol.command(
                        Command::Message {
                            request,
                            history,
                            text,
                            pictures,
                        },
                        &mut cx,
                    ),
                    Err(error) => {
                        log!("Could not read pictures for message {request}: {error}");
                        cx.events.push(Event::Unread(request));
                    }
                }
                (protocol, cx)
            };
            if !blocking {
                return send();
            }
            let sent = tokio::task::spawn_blocking(send).await;
            return sent.unwrap_or_else(|error| resume_unwind(error.into_panic()));
        }
        Control::Retire { .. } | Control::Force | Control::Leave => {}
    }
    (protocol, cx)
}

/// A line that is longer goes through the protocol on a thread of its own.
const LONG_LINE: usize = 256 * 1024;

/// What an agent says. A result with pictures has megabytes, and the agents share the thread that this is called on.
async fn hear(
    mut protocol: Box<dyn Protocol>,
    line: &mut Vec<u8>,
    mut cx: Cx,
) -> (Box<dyn Protocol>, Cx) {
    if line.len() <= LONG_LINE {
        protocol.line(line, &mut cx);
        return (protocol, cx);
    }
    let line = std::mem::take(line);
    let hear = move || {
        protocol.line(&line, &mut cx);
        (protocol, cx)
    };
    let heard = tokio::task::spawn_blocking(hear).await;
    heard.unwrap_or_else(|error| resume_unwind(error.into_panic()))
}

/// Every picture is on disk before anybody hears of it.
async fn keep(pictures: &Arc<Pictures>, mut cx: Cx) -> Cx {
    if !looks::any(&cx.events) {
        return cx;
    }
    let pictures = pictures.clone();
    let keep = move || {
        pictures.take_in(&mut cx.events);
        cx
    };
    let kept = tokio::task::spawn_blocking(keep).await;
    kept.unwrap_or_else(|error| resume_unwind(error.into_panic()))
}

pub async fn run(
    known: Known,
    id: ThreadId,
    start: Start,
    mut commands: mpsc::UnboundedReceiver<Control>,
    hub: Sender,
) -> End {
    let engine = start.engine.clone();
    let mut events = Events::new(hub, id);
    let hub = events.hub.clone();
    let engines = known.engines.clone();
    let places = [known.exe.clone(), known.home.clone()];
    let in_use = known.in_use.clone();
    let prepared =
        tokio::task::spawn_blocking(move || session(places, engines, in_use, id, start, &hub))
            .await;
    let mut pending = Vec::new();
    loop {
        match commands.try_recv() {
            Ok(what @ (Control::Command(_) | Control::Message { .. } | Control::Leave)) => {
                pending.push(what)
            }
            Err(mpsc::error::TryRecvError::Empty) => break,
            _ => {
                return End::Exit(Failure::Exited {
                    code: None,
                    signal: None,
                    error: String::new(),
                });
            }
        }
    }
    let end = match prepared {
        Ok(Ok(session)) => match spawn(&session.launch) {
            Ok(child) => match Running::new(engine, child, session.protocol) {
                Some(mut agent) => {
                    log!(
                        "Starting agent on thread {}, engine {}, pid {}",
                        id.0,
                        agent.engine,
                        agent.process.id()
                    );
                    let mut cx = Cx::default();
                    agent.protocol.open(&mut cx);
                    supervise(known, agent, cx, pending, commands, &mut events).await
                }
                None => End::Exit(Failure::Exited {
                    code: None,
                    signal: None,
                    error: "Missing process pipe.".into(),
                }),
            },
            Err(error) => End::Exit(not_started(&session.launch.program, &error)),
        },
        Ok(Err(failure)) => End::Exit(failure),
        Err(_) => End::Exit(Failure::Agent {
            message: "Could not prepare the session.".into(),
        }),
    };
    events.finish(end).await
}

/// Goes on with the agent of the daemon before this one.
pub async fn take(
    known: Known,
    id: ThreadId,
    left: Left,
    commands: mpsc::UnboundedReceiver<Control>,
    hub: Sender,
) -> End {
    let mut events = Events::new(hub, id);
    let pid = left.pid;
    let agent = (left.protocol(&known.engines)).and_then(|protocol| {
        let process = Process::take(pid)?;
        Ok(Running::take(left, process, protocol)?)
    });
    let end = match agent {
        Ok(agent) => {
            log!("Going on with the agent on thread {}, pid {pid}", id.0);
            supervise(known, agent, Cx::default(), vec![], commands, &mut events).await
        }
        Err(error) => {
            log!("Lost the agent on thread {}, pid {pid}: {error:#}", id.0);
            drop(Tree::take(pid));
            End::Exit(Failure::DaemonStopped)
        }
    };
    events.finish(end).await
}

struct Events {
    hub: Sender,
    id: ThreadId,
    append: Option<(Key, String)>,
    due: Instant,
}

impl Events {
    fn new(hub: Sender, id: ThreadId) -> Self {
        Self {
            hub,
            id,
            append: None,
            due: Instant::now(),
        }
    }
    /// All that it said goes before its end.
    async fn finish(mut self, end: End) -> End {
        self.flush().await;
        if let End::Exit(Failure::Exited { code, signal, .. }) = &end {
            log!(
                "Agent on thread {} exited with code {code:?}, signal {signal:?}",
                self.id.0
            );
        }
        end
    }
    async fn send(&self, event: Event) {
        let _ = self.hub.send(Input::Agent(self.id, event).into()).await;
    }
    async fn flush(&mut self) {
        if let Some((key, text)) = self.append.take() {
            self.send(Event::Append { key, text }).await;
            self.due = Instant::now() + Duration::from_millis(16);
        }
    }
    /// A line that is too long to read. It can hold anything, also the result of a call.
    async fn missed(&mut self, bytes: usize) {
        log!("Agent sent oversized line ({bytes} bytes)");
        let (size, most) = (looks::in_words(bytes as u64), MAX_LINE / 1024 / 1024);
        let text = format!(
            "The agent sent {size} at once, and the most that can be read is {most} MB. What was in it is missing here."
        );
        self.flush().await;
        let _ = self.hub.send(Input::Said(self.id, text).into()).await;
    }
    async fn push(&mut self, event: Event) {
        if let Event::Append { key, text } = event {
            match &mut self.append {
                Some((k, buf)) if *k == key => buf.push_str(&text),
                _ => {
                    self.flush().await;
                    self.append = Some((key, text));
                }
            }
            if self.due <= Instant::now() {
                self.flush().await;
            }
        } else {
            self.flush().await;
            self.send(event).await;
        }
    }
}

#[derive(PartialEq)]
enum Stage {
    Running,
    Interrupt,
    Closed,
    Terminated,
    Killed,
    Draining,
}

/// Writes until there are no more lines, or the agent does not read any more. When `stop` comes it returns what it has
/// not written yet.
async fn write(
    mut stdin: ChildStdin,
    mut unsent: Vec<u8>,
    mut lines: mpsc::UnboundedReceiver<String>,
    mut stop: oneshot::Receiver<()>,
) -> Option<(ChildStdin, Vec<u8>)> {
    let mut at = 0;
    loop {
        if at == unsent.len() {
            // A picture should not keep its memory.
            (unsent, at) = (vec![], 0);
            tokio::select! {
                biased;
                line = lines.recv() => unsent = line?.into_bytes(),
                Ok(()) = &mut stop => return Some((stdin, unsent)),
            }
            unsent.push(b'\n');
        }
        tokio::select! {
            biased;
            Ok(()) = &mut stop => {
                unsent.drain(..at);
                while let Ok(line) = lines.try_recv() {
                    unsent.extend(line.into_bytes());
                    unsent.push(b'\n');
                }
                return Some((stdin, unsent));
            }
            wrote = stdin.write(&unsent[at..]) => at += wrote.ok().filter(|n| *n > 0)?,
        }
    }
}

async fn supervise(
    known: Known,
    running: Running,
    mut cx: Cx,
    pending: Vec<Control>,
    mut commands: mpsc::UnboundedReceiver<Control>,
    events: &mut Events,
) -> End {
    let Running {
        engine,
        mut process,
        tree,
        stdin,
        stdout,
        mut stderr,
        mut protocol,
        read,
        unsent,
        mut tail,
        outside,
    } = running;
    let pid = process.id();
    let mut outside = Outside::new(&known, pid, outside);
    let pictures = &known.pictures;
    let mut agent = Some(tree);
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let mut write = Some(tx);
    let (stop, stopped) = oneshot::channel();
    let mut stop = Some(stop);
    let mut writer = tokio::spawn(self::write(stdin, unsent, rx, stopped));
    let mut lines = Lines::new(read, stdout, MAX_LINE);
    let mut buf = [0u8; 8192];
    let mut err_open = true;
    let mut out_open = true;
    let mut status = None;
    let mut stage = Stage::Running;
    let mut deadline = Instant::now();
    let mut leaves = pending.contains(&Control::Leave);
    let id = events.id;
    let mut hinted = false;
    let mut context = |mut what| {
        if !hinted
            && let Control::Message {
                history, prompt, ..
            } = &mut what
            && let Some(text) = check_hint(&known.home, id, &prompt.text)
        {
            if let Some(before) = history {
                before.insert_str(0, &format!("{text}\n\n"));
            } else {
                *history = Some(text.to_owned());
            }
            hinted = true;
        }
        what
    };
    for what in pending {
        (protocol, cx) = tell(protocol, context(what), pictures, &known.home, cx).await;
    }
    let left = loop {
        for line in cx.lines.drain(..) {
            if let Some(tx) = &write {
                let _ = tx.send(line);
            }
        }
        cx = keep(pictures, cx).await;
        for event in cx.events.drain(..) {
            if stage == Stage::Interrupt && matches!(event, Event::TurnEnded(_)) {
                agent.iter_mut().for_each(Tree::find_commands);
                write = None;
                stage = Stage::Closed;
                deadline = Instant::now() + Duration::from_secs(2);
            }
            if outside.hear(&event) {
                events.push(event).await;
            }
        }
        if stage == Stage::Draining && !out_open && !err_open {
            break None;
        }
        tokio::select! {
            line = lines.next(), if out_open => match line {
                Ok(Line::Text) => (protocol, cx) = hear(protocol, &mut lines.buf, cx).await,
                Ok(Line::Oversize(n)) => events.missed(n).await,
                _ => out_open = false,
            },
            news = outside.news(), if stage == Stage::Running => cx.events.extend(news),
            read = stderr.read(&mut buf), if err_open => match read {
                Ok(n) if n > 0 => {
                    tail.extend_from_slice(&buf[..n]);
                    tail.drain(..tail.len().saturating_sub(2048));
                }
                _ => err_open = false,
            },
            cmd = async {
                if std::mem::take(&mut leaves) {
                    return Some(Control::Leave);
                }
                commands.recv().await
            }, if !matches!(stage, Stage::Killed | Stage::Draining) => match cmd {
                Some(what @ (Control::Command(_) | Control::Message { .. }))
                    if stage == Stage::Running =>
                {
                    (protocol, cx) = tell(protocol, context(what), pictures, &known.home, cx).await;
                }
                Some(Control::Leave) if stage == Stage::Running => {
                    cx.events.extend(outside.settle().await);
                    cx = keep(pictures, cx).await;
                    for event in cx.events.drain(..) {
                        events.push(event).await;
                    }
                    let saved = protocol.save();
                    let _ = stop.take().map(|stop| stop.send(()));
                    if let (Ok(protocol), Ok(Some(rest))) = (saved, (&mut writer).await) {
                        break Some((protocol, rest));
                    }
                    // Nothing reaches it any more.
                    agent.iter_mut().for_each(Tree::find_commands);
                    write = None;
                    stage = Stage::Closed;
                    deadline = Instant::now() + Duration::from_secs(2);
                }
                Some(Control::Force) => {
                    agent.iter_mut().for_each(Tree::find_commands);
                    agent.iter().for_each(Tree::end_all);
                    let kill = Instant::now() + Duration::from_secs(2);
                    deadline = if stage == Stage::Terminated { deadline.min(kill) } else { kill };
                    stage = Stage::Terminated;
                }
                Some(Control::Retire { interrupt }) if stage == Stage::Running => {
                    agent.iter_mut().for_each(Tree::find_commands);
                    if interrupt {
                        protocol.command(Command::Interrupt, &mut cx);
                        stage = Stage::Interrupt;
                    } else {
                        write = None;
                        stage = Stage::Closed;
                    }
                    deadline = Instant::now() + Duration::from_secs(2);
                }
                None => {
                    drop(agent.take());
                    stage = Stage::Killed;
                }
                _ => {}
            },
            result = process.wait(), if stage != Stage::Draining => {
                status = result.ok();
                drop(agent.take());
                write = None;
                stage = Stage::Draining;
                deadline = Instant::now() + Duration::from_millis(500);
            }
            _ = sleep_until(events.due), if events.append.is_some() => events.flush().await,
            _ = sleep_until(deadline), if !matches!(stage, Stage::Running | Stage::Killed) => match stage {
                Stage::Interrupt => {
                    agent.iter_mut().for_each(Tree::find_commands);
                    write = None;
                    stage = Stage::Closed;
                    deadline = Instant::now() + Duration::from_secs(2);
                }
                Stage::Closed => {
                    writer.abort();
                    agent.iter_mut().for_each(Tree::find_commands);
                    agent.iter().for_each(Tree::end);
                    stage = Stage::Terminated;
                    deadline = Instant::now() + Duration::from_secs(5);
                }
                Stage::Terminated => {
                    drop(agent.take());
                    stage = Stage::Killed;
                }
                Stage::Draining => break None,
                _ => {}
            }
        }
    };
    writer.abort();
    if let Some((protocol, (stdin, unsent))) = left {
        let (read, stdout) = lines.leave();
        return match system::pipes(stdin, stdout, stderr) {
            Ok(pipes) => {
                let [stdin, stdout, stderr] = pipes.map(Fd::leave);
                process.leave();
                std::mem::forget(agent);
                End::Left(Box::new(Left {
                    engine,
                    pid,
                    stdin,
                    stdout,
                    stderr,
                    protocol,
                    read,
                    unsent,
                    tail,
                    outside: outside.leave(),
                }))
            }
            Err(error) => End::Exit(not_started("The pipes of the agent".as_ref(), &error)),
        };
    }
    End::Exit(Failure::Exited {
        code: status.and_then(|s| s.code()),
        signal: status.and_then(system::signal_of),
        error: bc_engine::plain_output(&String::from_utf8_lossy(&tail)),
    })
}

#[tokio::test]
async fn encoding_a_picture_line_runs_off_the_socket_thread() {
    use bc_proto::{Prompt, RequestId};
    use std::thread;

    struct Check(thread::ThreadId);
    impl Protocol for Check {
        fn open(&mut self, _: &mut Cx) {}
        fn line(&mut self, _: &[u8], _: &mut Cx) {}
        fn save(&self) -> serde_json::Result<Value> {
            unreachable!()
        }
        fn command(&mut self, command: Command, cx: &mut Cx) {
            assert_ne!(thread::current().id(), self.0);
            assert!(matches!(command, Command::Message { pictures, .. } if pictures.len() == 1));
            cx.lines.push("encoded".into());
        }
    }
    let home = tempfile::tempdir().unwrap();
    let store = Arc::new(Pictures::new(home.path().join("pictures")));
    let what = Control::Message {
        request: RequestId::from_u128(1),
        history: None,
        prompt: Prompt {
            text: String::new(),
            pictures: vec![store.keep("/9j/", None, 1, 1).unwrap()],
        },
    };
    let protocol = Box::new(Check(thread::current().id()));
    let (_, cx) = tell(protocol, what, &store, home.path(), Cx::default()).await;
    assert_eq!(cx.lines, ["encoded"]);
}

#[tokio::test]
async fn first_append_goes_immediately_and_pending_text_cannot_be_overtaken() {
    let (hub, mut rx) = mpsc::channel(8);
    let mut events = Events::new(hub, ThreadId(3));
    let append = |s: &str| Event::Append {
        key: Key(1),
        text: s.into(),
    };
    events.push(append("a")).await;
    let mut next = || match rx.try_recv().unwrap().input {
        Input::Agent(ThreadId(3), event) => event,
        _ => panic!(),
    };
    assert_eq!(next(), append("a"));
    events.due = Instant::now() + Duration::from_secs(3);
    events.push(append("b")).await;
    events.push(append("c")).await;
    events.push(Event::Working).await;
    assert_eq!(next(), append("bc"));
    assert_eq!(next(), Event::Working);
}
