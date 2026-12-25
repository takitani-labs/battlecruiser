mod lines;

use crate::core::{Control, Input, Start};
use crate::hub::{Engines, Sender};
use crate::pictures::Pictures;
use crate::worktree;
use bc_engine::{Command, Cx, Event, Key, Launch, Protocol, Session, Spec};
use bc_proto::{Failure, ThreadId};
use lines::{Line, Lines};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command as Program};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

fn session(engines: Engines, id: ThreadId, start: Start, hub: &Sender) -> Result<Session, Failure> {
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
    let cwd = PathBuf::from(&start.cwd);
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
    engine.session(Spec {
        cwd,
        home: start.home.into(),
        resume: start.resume,
        model: start.config.model,
        effort: start.config.effort,
        first_model: start.first_model,
        env: std::env::vars_os().collect(),
    })
}

/// The system does not say what its error is about.
fn not_started(path: &Path, error: &io::Error) -> Failure {
    Failure::Exited {
        code: None,
        signal: None,
        error: format!("{}: {error}", path.display()),
    }
}

fn spawn(l: &Launch) -> io::Result<Child> {
    let mut cmd = Program::new(&l.program);
    cmd.args(&l.args)
        .current_dir(&l.cwd)
        .env_clear()
        .envs(l.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let parent = std::process::id() as i32;
    // The death signal follows the thread that forks. Only the main runtime thread calls spawn.
    unsafe {
        cmd.pre_exec(move || {
            let mut empty = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            for sig in 1..=64 {
                libc::signal(sig, libc::SIG_DFL);
            }
            if libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut()) != 0
                || libc::prctl(
                    libc::PR_SET_PDEATHSIG,
                    libc::SIGTERM as libc::c_ulong,
                    0,
                    0,
                    0,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// One agent waits for its own line, including the protocol's encoding of the pictures.
async fn tell(
    mut protocol: Box<dyn Protocol>,
    what: Control,
    pictures: &Arc<Pictures>,
    mut cx: Cx,
) -> (Box<dyn Protocol>, Cx) {
    match what {
        Control::Command(command) => protocol.command(command, &mut cx),
        Control::Message { request, prompt } => {
            let has_pictures = !prompt.pictures.is_empty();
            let pictures = pictures.clone();
            let send = move || {
                match pictures.images(&prompt.pictures) {
                    Ok(pictures) => protocol.command(
                        Command::Message {
                            request,
                            text: prompt.text,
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
            if !has_pictures {
                return send();
            }
            let sent = tokio::task::spawn_blocking(send).await;
            return sent.unwrap_or_else(|error| resume_unwind(error.into_panic()));
        }
        Control::Retire { .. } | Control::Force => {}
    }
    (protocol, cx)
}

pub async fn run(
    engines: Engines,
    pictures: Arc<Pictures>,
    id: ThreadId,
    start: Start,
    mut commands: mpsc::UnboundedReceiver<Control>,
    hub: Sender,
) -> Failure {
    let engine = start.engine.clone();
    let mut events = Events {
        hub,
        id,
        append: None,
        due: Instant::now(),
    };
    let hub = events.hub.clone();
    let prepared = tokio::task::spawn_blocking(move || session(engines, id, start, &hub)).await;
    let mut pending = Vec::new();
    loop {
        match commands.try_recv() {
            Ok(what @ (Control::Command(_) | Control::Message { .. })) => pending.push(what),
            Err(mpsc::error::TryRecvError::Empty) => break,
            _ => {
                return Failure::Exited {
                    code: None,
                    signal: None,
                    error: String::new(),
                };
            }
        }
    }
    let exit = match prepared {
        Ok(Ok(session)) => match spawn(&session.launch) {
            Ok(child) => {
                let agent = (child, session, pictures);
                supervise(agent, pending, commands, &mut events, &engine).await
            }
            Err(error) => not_started(&session.launch.program, &error),
        },
        Ok(Err(failure)) => failure,
        Err(_) => Failure::Agent {
            message: "Could not prepare the session.".into(),
        },
    };
    events.flush().await;
    if let Failure::Exited { code, signal, .. } = &exit {
        log!(
            "Agent on thread {} exited with code {code:?}, signal {signal:?}",
            id.0
        );
    }
    exit
}

struct Events {
    hub: Sender,
    id: ThreadId,
    append: Option<(Key, String)>,
    due: Instant,
}

impl Events {
    async fn send(&self, event: Event) {
        let _ = self.hub.send(Input::Agent(self.id, event).into()).await;
    }
    async fn flush(&mut self) {
        if let Some((key, text)) = self.append.take() {
            self.send(Event::Append { key, text }).await;
            self.due = Instant::now() + Duration::from_millis(16);
        }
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

fn signal(pid: i32, sig: i32) {
    // 0 and -1 have special process-wide meanings.
    if pid.unsigned_abs() > 1 {
        unsafe {
            libc::kill(pid, sig);
        }
    }
}

/// What is left of an agent and its commands when this drops is killed.
struct Agent {
    pid: i32,
    commands: Vec<(i32, OwnedFd)>,
}

impl Agent {
    /// Commands run in groups of their own, and only a living parent leads to them: the agent, or a command that is
    /// known already.
    fn find_commands(&mut self) {
        self.commands.retain(|(_, command)| kill(command, 0));
        let mut tree = vec![self.pid];
        tree.extend(self.commands.iter().map(|(pid, _)| pid));
        let known = tree.len();
        let mut at = 0;
        while let Some(&parent) = tree.get(at) {
            at += 1;
            let threads = std::fs::read_dir(format!("/proc/{parent}/task"));
            for thread in threads.into_iter().flatten().flatten() {
                let children = std::fs::read_to_string(thread.path().join("children"));
                let children = children.unwrap_or_default();
                for child in children.split_whitespace().flat_map(str::parse) {
                    if !tree.contains(&child) {
                        tree.push(child);
                    }
                }
            }
        }
        self.commands.extend(tree.drain(known..).filter_map(|pid| {
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
            (fd >= 0).then(|| (pid, unsafe { OwnedFd::from_raw_fd(fd as i32) }))
        }));
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.find_commands();
        signal(-self.pid, libc::SIGKILL);
        for (_, command) in &self.commands {
            kill(command, libc::SIGKILL);
        }
    }
}

/// Whether the process was still there. Signal 0 only asks.
fn kill(process: &OwnedFd, sig: i32) -> bool {
    let (fd, info) = (process.as_raw_fd(), std::ptr::null::<libc::siginfo_t>());
    unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd, sig, info, 0) == 0 }
}

async fn supervise(
    (mut child, session, pictures): (Child, Session, Arc<Pictures>),
    pending: Vec<Control>,
    mut commands: mpsc::UnboundedReceiver<Control>,
    events: &mut Events,
    engine: &str,
) -> Failure {
    let pid = child.id().map_or(0, |p| p as i32);
    let mut agent = Some(Agent {
        pid,
        commands: vec![],
    });
    log!(
        "Starting agent on thread {}, engine {engine}, pid {pid}",
        events.id.0
    );
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Failure::Exited {
            code: None,
            signal: None,
            error: "Missing process pipe.".into(),
        };
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut write = Some(tx);
    let writer = tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let mut lines = Lines::new(stdout, 80 * 1024 * 1024);
    let mut buf = [0u8; 8192];
    let mut tail = vec![];
    let mut err_open = true;
    let mut out_open = true;
    let mut status = None;
    let mut stage = Stage::Running;
    let mut deadline = Instant::now();
    let mut cx = Cx::default();
    let mut protocol = session.protocol;
    protocol.open(&mut cx);
    for what in pending {
        (protocol, cx) = tell(protocol, what, &pictures, cx).await;
    }
    loop {
        for line in cx.lines.drain(..) {
            if let Some(tx) = &write {
                let _ = tx.send(line);
            }
        }
        for event in cx.events.drain(..) {
            if stage == Stage::Interrupt && matches!(event, Event::TurnEnded(_)) {
                agent.iter_mut().for_each(Agent::find_commands);
                write = None;
                stage = Stage::Closed;
                deadline = Instant::now() + Duration::from_secs(2);
            }
            events.push(event).await;
        }
        if stage == Stage::Draining && !out_open && !err_open {
            break;
        }
        tokio::select! {
            line = lines.next(), if out_open => match line {
                Ok(Line::Text) => protocol.line(&lines.buf, &mut cx),
                Ok(Line::Oversize(n)) => log!("Agent sent oversized line ({n} bytes)"),
                _ => out_open = false,
            },
            read = stderr.read(&mut buf), if err_open => match read {
                Ok(n) if n > 0 => {
                    tail.extend_from_slice(&buf[..n]);
                    tail.drain(..tail.len().saturating_sub(2048));
                }
                _ => err_open = false,
            },
            cmd = commands.recv(), if !matches!(stage, Stage::Killed | Stage::Draining) => match cmd {
                Some(what @ (Control::Command(_) | Control::Message { .. }))
                    if stage == Stage::Running =>
                {
                    (protocol, cx) = tell(protocol, what, &pictures, cx).await;
                }
                Some(Control::Force) => {
                    agent.iter_mut().for_each(Agent::find_commands);
                    signal(-pid, libc::SIGTERM);
                    let kill = Instant::now() + Duration::from_secs(2);
                    deadline = if stage == Stage::Terminated { deadline.min(kill) } else { kill };
                    stage = Stage::Terminated;
                }
                Some(Control::Retire { interrupt }) if stage == Stage::Running => {
                    agent.iter_mut().for_each(Agent::find_commands);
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
            result = child.wait(), if stage != Stage::Draining => {
                status = result.ok();
                drop(agent.take());
                write = None;
                stage = Stage::Draining;
                deadline = Instant::now() + Duration::from_millis(500);
            }
            _ = sleep_until(events.due), if events.append.is_some() => events.flush().await,
            _ = sleep_until(deadline), if !matches!(stage, Stage::Running | Stage::Killed) => match stage {
                Stage::Interrupt => {
                    agent.iter_mut().for_each(Agent::find_commands);
                    write = None;
                    stage = Stage::Closed;
                    deadline = Instant::now() + Duration::from_secs(2);
                }
                Stage::Closed => {
                    writer.abort();
                    agent.iter_mut().for_each(Agent::find_commands);
                    signal(pid, libc::SIGTERM);
                    stage = Stage::Terminated;
                    deadline = Instant::now() + Duration::from_secs(5);
                }
                Stage::Terminated => {
                    drop(agent.take());
                    stage = Stage::Killed;
                }
                Stage::Draining => break,
                _ => {}
            }
        }
    }
    writer.abort();
    Failure::Exited {
        code: status.and_then(|s| s.code()),
        signal: status.and_then(|s| s.signal()),
        error: bc_engine::plain_output(&String::from_utf8_lossy(&tail)),
    }
}

#[tokio::test]
async fn encoding_a_picture_line_runs_off_the_socket_thread() {
    use bc_proto::{Prompt, RequestId};
    use std::thread;

    struct Check(thread::ThreadId);
    impl Protocol for Check {
        fn open(&mut self, _: &mut Cx) {}
        fn line(&mut self, _: &[u8], _: &mut Cx) {}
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
        prompt: Prompt {
            text: String::new(),
            pictures: vec![store.keep("/9j/", None, 1, 1).unwrap()],
        },
    };
    let protocol = Box::new(Check(thread::current().id()));
    let (_, cx) = tell(protocol, what, &store, Cx::default()).await;
    assert_eq!(cx.lines, ["encoded"]);
}

#[tokio::test]
async fn first_append_goes_immediately_and_pending_text_cannot_be_overtaken() {
    let (hub, mut rx) = mpsc::channel(8);
    let mut events = Events {
        hub,
        id: ThreadId(3),
        append: None,
        due: Instant::now(),
    };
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
