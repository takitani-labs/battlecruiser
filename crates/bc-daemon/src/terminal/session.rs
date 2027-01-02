use super::attachments::Attached;
use super::emulator::{Emulator, Kept, fit};
use super::shell::{self, Inside, Pty, Shell, Wire};
use super::{Caller, Command, Commands, Left, Terminals, keys};
use crate::core::{
    Client, Input, Start, error,
    interactive::{Claim, News, busy},
};
use crate::handover::Fd;
use alacritty_terminal::term::TermMode;
use bc_engine::{Event, Launch};
use bc_engine_claude::Claude;
use bc_engine_codex::Codex;
use bc_proto::terminal::{Call, Input as KeyInput, Key, PromptKind, Screen, Size, Update};
use bc_proto::{CallError, ErrorCode, Reply, ThreadId};
use bc_proto::{Prompt, RequestId};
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
const FIRST_TIMEOUT: Duration = Duration::from_secs(15);
const READ: usize = 64 * 1024;
/// A program that leaves this much unread gets no more.
const MAX_UNREAD: usize = 1024 * 1024;
/// What a shell left behind is less. Something in the background can go on writing.
const MAX_REST: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
enum Journal {
    Codex(Box<bc_engine_codex::Journal>),
    Acp(Box<bc_engine_acp::Journal>),
    Claude(Box<bc_engine_claude::Journal>),
}

impl Journal {
    fn restore<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        // Old daemons wrote the Claude journal directly. An untagged variant loses
        // JSON's conversion of numeric map keys in the other engines' live tool rows.
        let value = serde_json::Value::deserialize(input)?;
        if value.get("id").is_some() {
            serde_json::from_value(value).map(Self::Claude)
        } else {
            serde_json::from_value(value)
        }
        .map_err(serde::de::Error::custom)
    }

    fn start(start: Start, terminals: &Terminals) -> Result<(Launch, Self), String> {
        let env = std::env::vars_os()
            .filter(|(name, _)| {
                !super::OTHERS
                    .iter()
                    .any(|prefix| name.as_encoded_bytes().starts_with(prefix.as_bytes()))
            })
            .collect();
        let engine = start.engine.clone();
        let spec = start.spec(env);
        match engine.as_str() {
            "claude" => {
                let homes = crate::hub::claude_homes(&terminals.in_use.borrow());
                let (launch, journal) = Claude::interactive_in(spec, &homes)?;
                Ok((launch, Self::Claude(Box::new(journal))))
            }
            "codex" => Codex::interactive(spec)
                .map(|(launch, journal)| (launch, Self::Codex(Box::new(journal)))),
            _ => bc_engine_acp::interactive(&engine, spec)
                .map(|(launch, journal)| (launch, Self::Acp(Box::new(journal)))),
        }
    }

    fn unfinished(&self) -> bool {
        match self {
            Self::Claude(journal) => journal.unfinished(),
            Self::Codex(journal) => journal.unfinished(),
            Self::Acp(journal) => journal.unfinished(),
        }
    }

    fn drain(&mut self, pid: i32, last: bool, tell: impl FnMut(Vec<Event>)) -> io::Result<bool> {
        match self {
            Self::Claude(journal) => journal.drain(last, tell),
            Self::Codex(journal) => journal.drain(pid, last, tell),
            Self::Acp(journal) => journal.drain(pid, last, tell),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Follow {
    instance: RequestId,
    #[serde(deserialize_with = "Journal::restore")]
    journal: Journal,
    #[serde(default)]
    detached: bool,
    #[serde(default)]
    other: Option<String>,
    #[serde(default)]
    switching: bool,
    #[serde(default = "InputState::unknown")]
    keys: InputState,
    #[serde(default)]
    fresh: bool,
    #[serde(default)]
    hybrid_prompt: bool,
    #[serde(default)]
    checks_hint_sent: bool,
    #[serde(default)]
    first: Option<Prompt>,
    #[serde(default)]
    attached: Option<Attached>,
    /// Messages that say more to the agent than the person wrote, oldest first.
    #[serde(default)]
    told: Vec<Attached>,
    /// It was told how to reach the daemon.
    #[serde(default)]
    opens: bool,
    #[serde(skip)]
    behind: bool,
    #[serde(skip)]
    check_queue: Option<Instant>,
    #[serde(skip)]
    question: Option<bc_engine::Key>,
}

// A key can reach the process well before the first record of its turn.
#[derive(Clone, Default, Serialize, Deserialize)]
struct InputState {
    submitted: u32,
    draft: bool,
    uncertain: bool,
    #[serde(default)]
    command: bool,
    #[serde(default)]
    confirmation: bool,
    #[serde(skip)]
    warned: Option<(Client, Option<bc_proto::AccountId>)>,
}

struct Paste {
    bytes: Vec<u8>,
    recorded: bool,
    keys: InputState,
    told: Option<Attached>,
    attached: Option<Attached>,
    hint: bool,
}

impl InputState {
    fn unknown() -> Self {
        Self {
            uncertain: true,
            ..Self::default()
        }
    }

    fn typed(&mut self, input: &KeyInput) {
        match input {
            KeyInput::Text(s) | KeyInput::Paste(s) if !s.is_empty() => {
                self.confirmation = !self.draft && matches!(s.as_str(), "y" | "n" | "Y" | "N");
                if !self.draft {
                    self.command = s.starts_with('/');
                }
                self.draft = true;
            }
            KeyInput::Key {
                key: Key::Enter,
                mods,
            } if !mods.alt && !mods.shift => {
                // Local commands and confirmations may leave no user message.
                if std::mem::take(&mut self.draft) && !self.command && !self.confirmation {
                    self.submitted = self.submitted.saturating_add(1);
                    self.uncertain = false;
                } else {
                    // A recalled prompt, a menu choice, or the answer to a permission request.
                    self.uncertain = true;
                }
            }
            KeyInput::Key {
                key:
                    Key::Up
                    | Key::Down
                    | Key::Tab
                    | Key::Backspace
                    | Key::Delete
                    | Key::Char(_)
                    | Key::Escape,
                ..
            } => {
                self.uncertain = true;
            }
            _ => return,
        }
        self.warned = None;
    }

    fn recorded(&mut self, event: &Event) {
        match event {
            Event::Item {
                parent: None,
                content: bc_proto::Content::User(_),
                ..
            } => {
                if self.submitted != 0 {
                    self.submitted -= 1;
                } else if !self.draft {
                    self.uncertain = false;
                }
            }
            Event::TurnStarted { .. } | Event::TurnEnded(_) => self.warned = None,
            _ => {}
        }
    }
}

impl Follow {
    fn retrying_read(&self) -> bool {
        matches!(&self.journal, Journal::Acp(journal) if journal.retrying_read())
    }

    fn starting_antigravity(&self) -> bool {
        self.fresh
            && matches!(&self.journal, Journal::Acp(journal) if journal.starting_antigravity())
    }

    fn unconfirmed_first(&mut self, pid: i32) -> bool {
        if !self.fresh
            || self.detached
            || self.switching
            || self.behind
            || !self.hybrid_prompt
            || self.first.is_some()
            || self.keys.submitted > 1
            || !matches!(&self.journal, Journal::Acp(journal) if journal.empty_antigravity_start(pid))
        {
            return false;
        }
        // Keep the picture mapping for a late record, but allow a manual retry.
        self.keys.submitted = 0;
        self.keys.uncertain = true;
        self.hybrid_prompt = false;
        true
    }

    fn refresh_question(&mut self) {
        if let Journal::Claude(journal) = &self.journal {
            self.question = journal.question();
        }
    }

    fn prompt(&self) -> Option<PromptKind> {
        match &self.journal {
            Journal::Codex(journal) => journal.prompt(),
            _ => self.question.map(|_| PromptKind::Question),
        }
    }

    /// What to type, and whether the agent records it. It does not record its own commands.
    fn submit(
        &mut self,
        written: Prompt,
        mode: TermMode,
        terminals: &Terminals,
        id: ThreadId,
    ) -> Result<(Vec<u8>, bool), CallError> {
        let paste = self.prepare(written, mode, terminals, id)?;
        Ok(self.accept(paste))
    }

    fn prepare(
        &self,
        written: Prompt,
        mode: TermMode,
        terminals: &Terminals,
        id: ThreadId,
    ) -> Result<Paste, CallError> {
        let told = (self.opens)
            .then(|| crate::skills::told_in(&terminals.home, id, &written.text))
            .flatten();
        let prompt = match &told {
            Some(text) => Prompt {
                text: text.clone(),
                pictures: written.pictures.clone(),
            },
            None => written.clone(),
        };
        if self.prompt().is_some() {
            return Err(busy("Answer the agent's request before sending a message."));
        }
        if self.retrying_read() {
            return Err(busy("Checking the session. Try sending again in a moment."));
        }
        if self.detached
            || self.switching
            || self.keys.draft
            || (self.attached.as_ref().is_some_and(Attached::has_pictures)
                || !prompt.pictures.is_empty())
                && self.keys.submitted != 0
        {
            return Err(busy(
                "Check the prompt in Terminal before sending a message.",
            ));
        }
        let text = &prompt.text;
        if prompt.is_blank()
            || text.len() > MAX_UNREAD
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(busy("Send plain text up to 1 MB at a time."));
        }
        if !mode.contains(TermMode::BRACKETED_PASTE) && text.contains(['\n', '\t']) {
            return Err(busy(
                "Open Terminal to check the prompt. The agent has not enabled multiline paste.",
            ));
        }
        let recorded = !text.starts_with('/');
        let hint = if !self.checks_hint_sent
            && self.keys.submitted == 0
            && mode.contains(TermMode::BRACKETED_PASTE)
            && text.len() + bc_proto::machines::CHECK_HINT.len() + 16 < MAX_UNREAD
        {
            crate::agent::check_hint(&terminals.home, id, text)
        } else {
            None
        };
        let mut keys = self.keys.clone();
        let mut words = None;
        let mut attached = None;
        let mut bytes = if prompt.pictures.is_empty() && hint.is_none() {
            words = told.map(|_| Attached::words(&prompt.text, written));
            let paste = KeyInput::Paste(prompt.text);
            keys.typed(&paste);
            keys::bytes(paste, mode)
        } else {
            let (sent, bytes) = Attached::prepare(
                prompt,
                &terminals.pictures,
                matches!(self.journal, Journal::Codex(_)),
                mode.contains(TermMode::BRACKETED_PASTE),
                hint,
            )?;
            if bytes.len() > MAX_UNREAD {
                return Err(busy("The message and picture paths must fit in 1 MB."));
            }
            attached = Some(sent.of(written));
            keys.draft = true;
            keys.command = false;
            keys.confirmation = false;
            bytes
        };
        keys.typed(&KeyInput::Key {
            key: Key::Enter,
            mods: Default::default(),
        });
        bytes.push(b'\r');
        Ok(Paste {
            bytes,
            recorded,
            keys,
            told: words,
            attached,
            hint: hint.is_some(),
        })
    }

    fn accept(&mut self, paste: Paste) -> (Vec<u8>, bool) {
        if self.keys.submitted == 0 || paste.attached.is_some() {
            self.attached = paste.attached;
        }
        self.told.extend(paste.told);
        self.checks_hint_sent |= paste.hint;
        self.keys = paste.keys;
        self.hybrid_prompt = true;
        (paste.bytes, paste.recorded)
    }

    // A detached terminal can move on to yet another running session.
    fn session_change(&mut self, terminals: &Terminals, pid: i32) -> Option<News> {
        let other = match &self.journal {
            Journal::Claude(journal) => {
                let current = journal.current(pid)?;
                (current != journal.id()).then_some(current)
            }
            _ if !self.detached => return None,
            Journal::Codex(journal) => journal.switched(pid),
            Journal::Acp(journal) => journal.switched(pid),
        };
        if self.other == other {
            return None;
        }
        self.other = other;
        let claim = self.other.as_ref().map(|session| {
            let homes = match &self.journal {
                Journal::Claude(journal) => {
                    let homes = crate::hub::claude_homes(&terminals.in_use.borrow());
                    Claude::shared(journal.home(), &homes)
                }
                _ => vec![],
            };
            Claim {
                session: session.clone(),
                homes,
            }
        });
        Some(News::Switched(claim))
    }

    async fn read(&mut self, terminals: &Terminals, id: ThreadId, pid: i32, last: bool) -> bool {
        let hub = &terminals.hub;
        let instance = self.instance;
        let send = |news| hub.send(Input::Interactive(id, instance, news).into());
        if !last && let Some(news) = self.session_change(terminals, pid) {
            let _ = send(news).await;
        }
        if self.detached {
            return false;
        }
        let mut changed = false;
        let mut finish = last || self.switching;
        self.switching |= self.other.is_some();
        loop {
            let mut events = vec![];
            let result = catch_unwind(AssertUnwindSafe(|| {
                self.journal.drain(pid, finish, |batch| events.push(batch))
            }));
            if !events.is_empty() {
                self.refresh_question();
            }
            for mut batch in events {
                changed = true;
                self.fresh = false;
                terminals.pictures.take_in(&mut batch);
                let mut suggest = false;
                for event in &mut batch {
                    Attached::restore(&mut self.attached, event);
                    Attached::restore_words(&mut self.told, event);
                    self.keys.recorded(event);
                    if let Event::TurnEnded(outcome) = event {
                        if self.hybrid_prompt || self.keys.submitted != 0 {
                            self.check_queue = Some(Instant::now() + FIRST_TIMEOUT);
                        }
                        suggest = std::mem::take(&mut self.hybrid_prompt)
                            && matches!(outcome, bc_proto::Outcome::Completed);
                    }
                }
                let _ = send(News::Records(batch)).await;
                if suggest && !last && !self.switching {
                    let _ = send(News::Suggest).await;
                }
            }
            self.behind = matches!(result, Ok(Ok(true)));
            match result {
                Ok(Ok(true)) if finish => continue,
                Ok(Ok(_)) if !self.switching => return changed,
                // Give an unfinished original record one more poll before the final drain.
                Ok(Ok(_)) if !finish && self.journal.unfinished() => return changed,
                Ok(Ok(_)) if !finish => finish = true,
                _ => {
                    if let Ok(Err(error)) = result {
                        log!("Transcript paused in thread {} ({:?})", id.0, error.kind());
                    }
                    self.detached = true;
                    self.question = None;
                    if !last && let Some(news) = self.session_change(terminals, pid) {
                        let _ = send(news).await;
                    }
                    let _ = send(News::Detached).await;
                    return true;
                }
            }
        }
    }

    async fn can_return(
        &mut self,
        terminals: &Terminals,
        id: ThreadId,
        pid: i32,
        client: Option<Client>,
        restart: Option<bc_proto::AccountId>,
    ) -> Result<(), CallError> {
        self.read(terminals, id, pid, false).await;
        if self.switching || self.detached {
            return Err(busy(
                "The transcript is no longer connected. Exit the agent in its terminal.",
            ));
        }
        if self.behind || self.journal.unfinished() {
            return Err(busy(
                "The transcript is catching up. Try again in a moment.",
            ));
        }
        if self.first.is_some()
            || self.keys.submitted != 0
            || self.keys.draft && !self.keys.uncertain
        {
            return Err(busy(
                "The terminal has input that the agent has not saved. Finish the message or wait for it to appear in Split.",
            ));
        }
        // This follows the last batch on the same channel. No key is delivered while we wait.
        let (reply, answer) = tokio::sync::oneshot::channel();
        let check = Input::Interactive(id, self.instance, News::CanReturn(restart, reply));
        terminals
            .hub
            .send(check.into())
            .await
            .map_err(|_| error(ErrorCode::Gone))?;
        answer.await.map_err(|_| error(ErrorCode::Gone))??;
        if self.read(terminals, id, pid, false).await
            || self.behind
            || self.journal.unfinished()
            || self.switching
            || self.detached
        {
            return Err(busy("The session is changing. Try again in a moment."));
        }
        let confirm =
            matches!(&self.journal, Journal::Acp(journal) if journal.needs_confirmation());
        let client = client.map(|id| (id, restart));
        if (self.keys.uncertain || confirm)
            && (client.is_none() || std::mem::replace(&mut self.keys.warned, client) != client)
        {
            if confirm {
                return Err(busy(
                    "Gemini may still be working. Check the terminal and try again only if Gemini has finished and the prompt is empty.",
                ));
            }
            return Err(busy(
                "Check the terminal prompt. Repeat the action to discard any unsaved input.",
            ));
        }
        Ok(())
    }
}

enum Departure {
    Native(Caller),
    Restart(Caller, Box<bc_proto::Config>),
    Close(bool),
}

struct Session {
    agent: Option<Box<Follow>>,
    dialog: Option<RequestId>,
    returning: Option<Departure>,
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
    Agent(Inside, Size, RequestId, Box<Start>),
    /// From the daemon before this one.
    Taken(Box<Left>),
}

impl Begin {
    pub(super) fn instance(&self) -> Option<RequestId> {
        match self {
            Self::New(..) => None,
            Self::Agent(_, _, instance, _) => Some(*instance),
            Self::Taken(left) => left.agent.as_ref().map(|f| f.instance),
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
                Begin::Agent(inside, size, instance, mut start) => {
                    let problem = |message: String| CallError {
                        code: ErrorCode::Internal,
                        message,
                    };
                    if let Some(tree) = &start.worktree
                        && let Some(head) = crate::worktree::bring_back(tree).map_err(problem)?
                    {
                        let _ = hub.send(Input::Head(id, head, true).into()).await;
                    }
                    let fresh = start.resume.is_none();
                    let first = start.first.take();
                    let opens = start.opens;
                    let (mut launch, journal) =
                        Journal::start(*start, terminals).map_err(problem)?;
                    launch
                        .env
                        .push((bc_proto::home::THREAD_VAR.into(), id.0.to_string().into()));
                    if opens {
                        launch.env.extend([
                            (
                                bc_proto::home::HOME_VAR.into(),
                                terminals.home.clone().into(),
                            ),
                            (
                                bc_proto::home::DAEMON_VAR.into(),
                                terminals.exe.clone().into(),
                            ),
                        ]);
                    }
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
                        keys: InputState::default(),
                        fresh,
                        hybrid_prompt: false,
                        checks_hint_sent: false,
                        first,
                        attached: None,
                        told: vec![],
                        opens,
                        behind: false,
                        check_queue: None,
                        question: None,
                    };
                    Ok((
                        shell,
                        Emulator::new(size),
                        VecDeque::new(),
                        false,
                        Some(Box::new(follow)),
                    ))
                }
                Begin::Taken(mut left) => {
                    if let Some(agent) = &mut left.agent
                        && !agent.fresh
                        && !agent.detached
                    {
                        agent.refresh_question();
                        agent.check_queue = Some(Instant::now() + FIRST_TIMEOUT);
                    }
                    if !left.used
                        && let Some(agent) = &mut left.agent
                    {
                        agent.keys = InputState::default();
                    }
                    let shell = Shell::take(left.pid, left.inside.take()).map_err(failed)?;
                    let emulator = Emulator::take(left.screen);
                    Ok((shell, emulator, left.input.into(), left.used, left.agent))
                }
            }
        })?;
        Ok((runtime, begun))
    });
    let (runtime, (mut shell, emulator, input, used, mut agent)) = match started {
        Ok(started) => started,
        Err(error) => {
            if let Some(instance) = instance {
                terminals.lock().agents.remove(&instance);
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
    if taken
        && let Some(follow) = &mut agent
        && follow.detached
        && !follow.switching
        && follow.other.is_none()
        && let Journal::Acp(journal) = &mut follow.journal
    {
        let original = journal
            .reconnect_kimi(pid)
            .map(str::to_owned)
            .or_else(|| journal.reconnect_antigravity(pid).map(str::to_owned));
        if let Some(session) = original {
            let (accepted, answer) = tokio::sync::oneshot::channel();
            news(follow.instance, News::Reconnect(session, accepted));
            follow.detached = answer.blocking_recv().is_err();
        } else if follow.fresh
            && !used
            && follow.first.is_none()
            && journal.retry_antigravity_start(pid)
        {
            follow.detached = false;
            news(follow.instance, News::RecoveredStart);
        }
    }
    let mut session = Session {
        dialog: agent
            .as_deref()
            .and_then(Follow::prompt)
            .map(|_| RequestId::new_v4()),
        agent,
        returning: None,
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
    if let Some(mut follow) = session.agent.take() {
        let failure = session.failure.take();
        let returning = session.returning.take();
        session.end();
        runtime.block_on(shell.end(pty));
        // An unused CLI may not have created a session. Manual exits still check for a missing log.
        if returning.is_none() || !follow.fresh || matches!(returning, Some(Departure::Close(true)))
        {
            runtime.block_on(follow.read(terminals, id, pid, true));
        }
        terminals.lock().agents.remove(&follow.instance);
        if let Some(Departure::Restart(caller, config)) = returning {
            if follow.detached {
                news(follow.instance, News::Returned);
                return caller.reply(Err(busy("The transcript disconnected. Check the saved session before reopening the terminal.")));
            }
            news(follow.instance, News::Restart(caller.token, config));
            return caller.forget();
        }
        if let Some(Departure::Native(caller)) = returning {
            news(follow.instance, News::Returned);
            if follow.detached {
                return caller.reply(Err(busy("The terminal closed before the last records could be read. Check the saved conversation.")));
            }
            return caller.reply(Ok(Reply::Done));
        }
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
        let first_deadline = Instant::now() + FIRST_TIMEOUT;
        let mut paste_since = None;
        let mut quiet_since = Instant::now();
        // A previous daemon may have written the first paste before handing us the PTY.
        let mut confirm_by = self
            .agent
            .as_deref()
            .filter(|a| a.hybrid_prompt && a.starting_antigravity())
            .map(|_| first_deadline);
        let mut prompt = self.agent.as_deref().and_then(Follow::prompt);
        let mut question = None;
        while !self.ended {
            if let Some(departure) = self.returning.take() {
                let (client, restart) = match &departure {
                    Departure::Native(caller) => (Some(caller.client()), None),
                    Departure::Restart(caller, config) => {
                        (Some(caller.client()), Some(config.account))
                    }
                    Departure::Close(false) => (None, None),
                    Departure::Close(true) => {
                        self.returning = Some(departure);
                        break;
                    }
                };
                let result =
                    if client.is_some_and(|id| !self.viewers.iter().any(|v| v.client == id)) {
                        Err(error(ErrorCode::Gone))
                    } else if !self.input.is_empty() {
                        Err(busy(
                            "The terminal is still receiving input. Try again in a moment.",
                        ))
                    } else if let Some(agent) = &mut self.agent {
                        agent
                            .can_return(terminals, id, shell.process.id(), client, restart)
                            .await
                    } else {
                        Err(error(ErrorCode::Denied))
                    };
                let why = if let Err(why) = result {
                    why
                } else if !commands.is_empty() {
                    busy("The terminal received another request. Try again.")
                } else {
                    self.returning = Some(departure);
                    break;
                };
                match departure {
                    Departure::Native(caller) | Departure::Restart(caller, _) => {
                        caller.reply(Err(why))
                    }
                    Departure::Close(_) => {
                        if let Some(follow) = &self.agent {
                            let check = Input::Interactive(id, follow.instance, News::ConfirmClose);
                            let _ = hub.send(check.into()).await;
                        }
                    }
                }
            }
            // A spawned CLI can still be in canonical mode and flush early input.
            if let Some(agent) = &mut self.agent
                && agent.first.is_some()
            {
                let now = Instant::now();
                let mut ready = prompt.is_none()
                    && !agent.retrying_read()
                    && self.emulator.mode().contains(TermMode::BRACKETED_PASTE);
                // Antigravity enables paste before sign-in and can discard input while loading history.
                // Codex can accept plain text before its image handler is ready.
                let pictures = matches!(agent.journal, Journal::Codex(_))
                    && agent.first.as_ref().is_some_and(|p| !p.pictures.is_empty());
                if !ready {
                    paste_since = None;
                } else if agent.starting_antigravity() || pictures {
                    ready = now.duration_since(*paste_since.get_or_insert(now))
                        >= Duration::from_secs(3)
                        && now.duration_since(quiet_since) >= Duration::from_millis(500);
                }
                let interrupted = self.used || agent.detached || agent.switching;
                if (ready || interrupted || now >= first_deadline)
                    && let Some(prompt) = agent.first.take()
                {
                    paste_since = None;
                    let result = if !ready || interrupted {
                        Err(busy(
                            "The first message was not sent. Check the agent terminal before trying again.",
                        ))
                    } else {
                        agent.submit(prompt, self.emulator.mode(), terminals, id)
                    };
                    match result {
                        Ok((bytes, _)) => {
                            if agent.starting_antigravity() {
                                confirm_by = Some(now + FIRST_TIMEOUT);
                            }
                            self.used = true;
                            self.input.extend(bytes);
                        }
                        Err(why) => {
                            let fail = Input::Interactive(
                                id,
                                agent.instance,
                                News::FirstFailed(why.message),
                            );
                            let _ = hub.send(fail.into()).await;
                        }
                    }
                }
            }
            self.publish();
            if let Some(follow) = &mut self.agent
                && poll <= Instant::now()
            {
                follow.read(terminals, id, shell.process.id(), false).await;
                if follow.check_queue.is_some_and(|at| Instant::now() >= at)
                    && !follow.behind
                    && !follow.journal.unfinished()
                    && !follow.detached
                {
                    follow.check_queue = None;
                    let (reply, answer) = tokio::sync::oneshot::channel();
                    let check = Input::Interactive(id, follow.instance, News::CheckQueue(reply));
                    let _ = hub.send(check.into()).await;
                    if let Ok(n) = answer.await
                        && n != 0
                        && follow.keys.submitted != 0
                    {
                        follow.keys.submitted = follow.keys.submitted.saturating_sub(n);
                        follow.keys.uncertain = true;
                    }
                }
                if let Some(deadline) = confirm_by {
                    if !follow.starting_antigravity() || follow.detached {
                        confirm_by = None;
                    } else if Instant::now() >= deadline && self.input.is_empty() {
                        confirm_by = None;
                        if follow.unconfirmed_first(shell.process.id()) {
                            let event =
                                Input::Interactive(id, follow.instance, News::FirstUnconfirmed);
                            let _ = hub.send(event.into()).await;
                        }
                    }
                }
                poll = Instant::now() + LOOK;
            }
            if let Some(agent) = &self.agent
                && question != agent.question
            {
                question = agent.question;
                prompt = agent.prompt();
                self.dialog = question.map(|_| RequestId::new_v4());
                // The journal can change after the last terminal paint.
                self.version += 1;
                let change = Input::Interactive(id, agent.instance, News::Prompt(prompt));
                let _ = hub.send(change.into()).await;
                continue;
            }
            if self.look.is_some_and(|at| at <= Instant::now()) {
                let runs = shell::has_program(&self.pty);
                let told =
                    runs == self.runs || hub.try_send(Input::Program(id, runs).into()).is_ok();
                self.look = (!told).then(|| Instant::now() + LOOK);
                self.runs = if told { runs } else { self.runs };
            }
            let mut wake = self.wake();
            if self.agent.is_some() {
                wake = Some(wake.map_or(poll, |at| at.min(poll)));
            }
            tokio::select! {
                biased;
                Some(command) = commands.recv() => {
                    // A question can open or close between journal polls.
                    if let Some(agent) = &mut self.agent
                        && (matches!(command, Command::ForwardedMessage(..))
                            || matches!(command, Command::Call(_, Call::Submit(_) | Call::DialogKey { .. }))
                                && matches!(agent.journal, Journal::Claude(_)))
                    {
                        agent.read(terminals, id, shell.process.id(), false).await;
                        if question != agent.question {
                            self.dialog = None;
                        }
                    }
                    self.obey(command, terminals, id).await;
                },
                status = shell.process.wait() => {
                    if let Ok(status) = status && !status.success() {
                        self.failure = Some(format!("The agent exited with {status}."));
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
                    n => {
                        self.show(&buf[..n?]);
                        if paste_since.is_some() {
                            quiet_since = Instant::now();
                        }
                    }
                },
                _ = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now).into()), if wake.is_some() => {
                    if self.emulator.held_until().is_some_and(|until| until <= Instant::now()) {
                        self.release();
                    }
                }
            }
            if self.leaves {
                // Report any final change of dialog before handing over the terminal.
                self.rest(&wire, &mut buf).await;
            }
            if let Some(agent) = &self.agent
                && matches!(agent.journal, Journal::Codex(_))
                && prompt != agent.prompt()
            {
                prompt = agent.prompt();
                let change = Input::Interactive(id, agent.instance, News::Prompt(prompt));
                let _ = hub.send(change.into()).await;
            }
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
        let answers = match self.agent.as_mut().map(|agent| &mut agent.journal) {
            Some(Journal::Codex(journal)) => self.emulator.feed_with_status(bytes, &mut |status| {
                let before = journal.prompt();
                journal.program_status(status);
                if journal.prompt() != before {
                    self.dialog = journal.prompt().map(|_| RequestId::new_v4());
                }
            }),
            _ => self.emulator.feed(bytes),
        };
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
        if self.agent.is_none() {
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
        let mut screen = self.emulator.screen();
        let held = self.emulator.held_until().is_some();
        for viewer in self.viewers.iter_mut().filter(|viewer| ready(viewer)) {
            // Wait for the synchronized paint before enabling a new dialog.
            screen.frame.dialog = self
                .dialog
                .filter(|id| !held || viewer.sent.frame.dialog == Some(*id));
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
    async fn obey(&mut self, command: Command, terminals: &Terminals, id: ThreadId) {
        let (caller, call) = match command {
            Command::Call(caller, call) => (caller, call),
            Command::ForwardedMessage(prompt, ready) => {
                let Some(agent) = &mut self.agent else { return };
                let mode = self.emulator.mode();
                if !self.input.is_empty()
                    || agent.first.is_some()
                    || agent.fresh
                    || agent.behind
                    || agent.journal.unfinished()
                    || !mode.contains(TermMode::BRACKETED_PASTE)
                {
                    let _ = ready.send(Err(busy("Wait for the agent terminal to be ready.")));
                    return;
                }
                if agent.keys.uncertain || agent.keys.draft {
                    let _ = ready.send(Err(busy(
                        "Check the unfinished input on the computer before sending a message.",
                    )));
                    return;
                }
                if prompt.text.trim_start().starts_with(['/', '!']) {
                    let _ = ready.send(Err(busy("Use the computer to run terminal commands.")));
                    return;
                }
                let paste = match agent.prepare(prompt, mode, terminals, id) {
                    Ok(paste) => paste,
                    Err(why) => {
                        let _ = ready.send(Err(why));
                        return;
                    }
                };
                // Keep the terminal at this prompt until the request id is durable.
                let (commit, committed) = tokio::sync::oneshot::channel();
                if ready.send(Ok(commit)).is_ok() && committed.await.is_ok() {
                    self.used = true;
                    self.input.extend(agent.accept(paste).0);
                    agent.check_queue = Some(Instant::now() + FIRST_TIMEOUT);
                }
                return;
            }
            Command::Native(caller) => {
                self.returning = Some(Departure::Native(caller));
                return;
            }
            Command::CloseAgent(force) => {
                self.returning = Some(Departure::Close(force));
                return;
            }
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
            Some(viewer) if matches!(call, Call::Input(_) | Call::DialogKey { .. }) => {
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
            Call::Restart(config) => {
                if self.agent.is_none() {
                    return caller.reply(Err(error(ErrorCode::Denied)));
                }
                self.returning = Some(Departure::Restart(caller, config));
                return;
            }
            Call::Input(_) | Call::Submit(_) | Call::DialogKey { .. }
                if self.input.len() >= MAX_UNREAD =>
            {
                return caller.reply(Err(error(ErrorCode::Busy)));
            }
            Call::DialogKey { dialog, key } => {
                if self.dialog != Some(dialog)
                    || self.viewer(client).and_then(|v| v.sent.frame.dialog) != Some(dialog)
                    || !matches!(
                        key,
                        Key::Up | Key::Down | Key::Enter | Key::Escape | Key::Left | Key::Right
                    )
                {
                    return caller.reply(Err(error(ErrorCode::Gone)));
                }
                let input = KeyInput::Key {
                    key,
                    mods: Default::default(),
                };
                self.input.extend(keys::bytes(input, self.emulator.mode()));
                Reply::Done
            }
            Call::Submit(prompt) => {
                let Some(agent) = &mut self.agent else {
                    return caller.reply(Err(error(ErrorCode::Denied)));
                };
                if agent.first.is_some() {
                    return caller.reply(Err(busy(
                        "Wait for the agent to receive the first message.",
                    )));
                }
                match agent.submit(prompt.clone(), self.emulator.mode(), terminals, id) {
                    Ok((bytes, recorded)) => {
                        self.used = true;
                        self.input.extend(bytes);
                        if recorded {
                            let news = News::Submitted(client, prompt);
                            let event = Input::Interactive(id, agent.instance, news);
                            let _ = terminals.hub.send(event.into()).await;
                        }
                        Reply::Done
                    }
                    Err(why) => return caller.reply(Err(why)),
                }
            }
            Call::Input(input) => {
                self.look_soon();
                // Claude accepts Ctrl+J as a newline even without extended keyboard support.
                let newline = matches!(&input, KeyInput::Key { key: Key::Enter, mods }
                    if mods.shift && !mods.ctrl && !mods.alt)
                    && self
                        .agent
                        .as_ref()
                        .is_some_and(|a| matches!(a.journal, Journal::Claude(_)));
                // A dialog answer is neither a draft nor a submitted chat message.
                let dialog = self
                    .agent
                    .as_ref()
                    .is_some_and(|agent| agent.prompt().is_some());
                if !dialog && let Some(agent) = &mut self.agent {
                    agent.keys.typed(&input);
                }
                let focus = matches!(input, KeyInput::Focus(_));
                let bytes = if newline {
                    vec![b'\n']
                } else {
                    keys::bytes(input, self.emulator.mode())
                };
                self.used |= !dialog && !focus && !bytes.is_empty();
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
            agent: self.agent,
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
