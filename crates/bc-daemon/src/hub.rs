use crate::SCRATCH;
use crate::agent::End;
use crate::browser::Browser;
use crate::core::{Client, Control, Core, Homes, Input, Kept, Out, Token, error, past::News};
use crate::dictation::Microphone;
use crate::handover::{Fd, HandOver};
use crate::output::Outputs;
use crate::pictures::Pictures;
use crate::socket::Peer;
use crate::system::{self, Listener};
use crate::terminal::{Left, Terminals};
use crate::translation;
use crate::worktree::Git;
use crate::{
    agent, commands, db, files, folders, handover, links, phone, recent, releases, sessions,
    sign_in, socket,
};
use anyhow::Result;
use bc_engine::{Engine, Env};
use bc_proto::{
    Account, AccountId, Call, CallError, Defaults, ErrorCode, Failure, Feature, LinkSyncSource,
    MAX_QUEUED, Millis, PROTO, PhoneId, Reply, ServerMsg, ThreadId, encode, home,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

pub type Sender = mpsc::Sender<Incoming>;
pub type Engines = Arc<Vec<Box<dyn Engine>>>;
/// The accounts in use, at any time.
pub type InUse = watch::Receiver<Arc<Homes>>;

pub fn claude_homes(homes: &Homes) -> Vec<PathBuf> {
    homes
        .iter()
        .filter(|(engine, _)| engine == "claude")
        .map(|(_, home)| bc_engine::system::native(home))
        .collect()
}

pub struct Incoming {
    pub input: Input,
    pub peer: Option<(Client, Peer)>,
}
impl From<Input> for Incoming {
    fn from(input: Input) -> Self {
        Self { input, peer: None }
    }
}

pub(crate) fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

pub(crate) fn person() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|s| !s.is_empty())?;
    Some(home.into())
}

fn accounts(engines: &Engines, homes: &Homes) -> Vec<Account> {
    let Some(person) = person() else {
        return vec![];
    };
    let mut out = vec![];
    for engine in engines.iter() {
        for found in engine.accounts(&person) {
            let Some(home) = bc_engine::system::whole_text(&found.home) else {
                continue;
            };
            let key = (engine.name().to_owned(), home);
            let ((model, effort), models) = if homes.contains(&key) {
                let home = Path::new(&key.1);
                (engine.settings(home), engine.models(home))
            } else {
                Default::default()
            };
            out.push(Account {
                id: AccountId(0),
                engine: key.0,
                agent: engine.title().into(),
                shares: engine.shares(),
                mode: Some(engine.mode()),
                modes: engine.modes(),
                signs_in: engine.sign_in().is_some(),
                name: found.name,
                home: key.1,
                present: true,
                used: None,
                models,
                model,
                effort,
                defaults: Defaults::default(),
                limited_until: None,
                quota: None,
            });
        }
    }
    out
}

pub async fn serve(
    dir: &Path,
    path: &Path,
    engines: Engines,
    exe: PathBuf,
    build: String,
    (phones_at, releases_at): (phone::Place, Option<releases::Place>),
    taken: Option<HandOver>,
) -> Result<Option<Next>> {
    let asked = system::asked_to_end()?;
    let (tx, rx) = mpsc::channel(1024);
    let env: Env = std::env::vars_os().collect();
    let scratch = dir.join(SCRATCH);
    let microphone = Microphone::new(Handle::current(), env.clone(), scratch.clone(), tx.clone());
    let translator = translation::Service::new(env.clone());
    let homes = watch::Sender::default();
    let pictures = Arc::new(Pictures::new(dir.join("pictures")));
    let terminals = Arc::new(Terminals::new(
        env.clone(),
        tx.clone(),
        [dir.to_owned(), exe.clone()],
        homes.subscribe(),
        pictures.clone(),
    ));
    let (kept, listener) = match taken {
        Some(taken) => {
            terminals.take(taken.shells);
            (taken.core, Some(taken.listener.take()))
        }
        None => (Kept::default(), None),
    };
    let hub = Hub {
        tx: tx.clone(),
        rt: Handle::current(),
        env,
        engines,
        pictures,
        browser: Browser::new(dir, crate::browser::directory()),
        microphone,
        translator,
        scratch,
        database: dir.join(crate::DATABASE),
        exe,
        build,
        peers: HashMap::new(),
        agents: HashMap::new(),
        terminals: terminals.clone(),
        outputs: Outputs::new(tx.clone(), Handle::current()),
        scanning: Arc::default(),
        homes,
        tick: false,
        phones_at,
        phones: None,
        releases_at,
        releases: None,
        link_sync: None,
        link_sync_timer: None,
        enrich_limit: Arc::new(tokio::sync::Semaphore::new(4)),
        triage_limit: Arc::new(tokio::sync::Semaphore::new(1)),
        pushes: HashMap::new(),
        briefs: HashMap::new(),
        sign_ins: HashMap::new(),
        readers: vec![],
        stop_readers: watch::Sender::default(),
    };
    let (ready, init) = oneshot::channel();
    let (done, finished) = oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("hub".into())
        .spawn(move || {
            let result = hub.run(kept, rx, ready);
            let _ = done.send(());
            result
        })?;
    let mut listens = None;
    if init.await.is_ok() {
        let listener = match listener {
            Some(listener) => Listener::take(listener),
            None => Listener::bind(path),
        };
        let listener = listener.and_then(|listener| {
            if system::HANDS_OVER {
                listens = Some(listener.copy()?);
            }
            Ok(listener)
        });
        let listener = match listener {
            Ok(listener) => listener,
            Err(e) => {
                let _ = tx.send(Input::Stop(None, false).into()).await;
                let _ = thread.join();
                return Err(e.into());
            }
        };
        tokio::spawn(socket::accept(listener, tx.clone(), terminals));
        tokio::spawn(async move {
            asked.await;
            let _ = tx.send(Input::Stop(None, false).into()).await;
        });
    }
    let _ = finished.await;
    // Every client gets its last lines.
    tokio::task::yield_now().await;
    thread
        .join()
        .map_err(|_| anyhow::anyhow!("The hub failed"))?
        .map(|next| {
            let (program, core, shells) = next?;
            let listener = Fd::leave(listens?);
            Some(Next {
                program,
                core,
                shells,
                listener,
            })
        })
}

/// What another program takes over.
pub struct Next {
    pub program: PathBuf,
    pub core: Kept,
    pub shells: Vec<Left>,
    pub listener: Fd,
}

struct Hub {
    tx: Sender,
    rt: Handle,
    env: Env,
    engines: Engines,
    pictures: Arc<Pictures>,
    browser: Browser,
    microphone: Microphone,
    translator: translation::Service,
    scratch: PathBuf,
    database: PathBuf,
    exe: PathBuf,
    build: String,
    peers: HashMap<Client, Peer>,
    agents: HashMap<ThreadId, mpsc::UnboundedSender<Control>>,
    terminals: Arc<Terminals>,
    outputs: Outputs,
    scanning: Arc<Mutex<()>>,
    homes: watch::Sender<Arc<Homes>>,
    tick: bool,
    phones_at: phone::Place,
    phones: Option<JoinHandle<()>>,
    releases_at: Option<releases::Place>,
    releases: Option<JoinHandle<()>>,
    link_sync: Option<JoinHandle<()>>,
    link_sync_timer: Option<JoinHandle<()>>,
    enrich_limit: Arc<tokio::sync::Semaphore>,
    triage_limit: Arc<tokio::sync::Semaphore>,
    pushes: HashMap<(PhoneId, Option<ThreadId>), JoinHandle<()>>,
    briefs: HashMap<ThreadId, JoinHandle<()>>,
    readers: Vec<JoinHandle<()>>,
    stop_readers: watch::Sender<bool>,
    /// They end when nobody holds the other end of the channel.
    sign_ins: HashMap<AccountId, (oneshot::Sender<()>, JoinHandle<()>)>,
}

/// Also when it fails. The connections close after that.
impl Drop for Hub {
    fn drop(&mut self) {
        self.stop_readers.send_replace(true);
        if let Some(task) = self.releases.take() {
            task.abort();
        }
        if let Some(task) = self.link_sync.take() {
            task.abort();
        }
        if let Some(task) = self.link_sync_timer.take() {
            task.abort();
        }
        for (_, task) in self.briefs.drain() {
            task.abort();
        }
        self.readers
            .extend(self.pushes.drain().map(|(_, task)| task));
        let sign_ins = self.sign_ins.drain().map(|(_, (_, task))| task);
        self.readers.extend(sign_ins);
        self.readers.extend(self.microphone.leave());
        self.terminals.stop();
        self.terminals.wait();
        let until = Instant::now() + 2 * sign_in::GRACE;
        while !self.readers.iter().all(JoinHandle::is_finished) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Hub {
    fn run(
        mut self,
        kept: Kept,
        mut rx: mpsc::Receiver<Incoming>,
        ready: oneshot::Sender<()>,
    ) -> Result<Option<(PathBuf, Kept, Vec<Left>)>> {
        let db = db::open(&self.database);
        let db = db.map_err(|error| crate::cannot_open(&self.database, &error))?;
        let mut core = Core::take_over(db, self.build.clone(), now(), kept)?;
        let homes = Arc::new(core.homes()?);
        self.homes.send_replace(homes.clone());
        let found = accounts(&self.engines, &homes);
        for action in core.batch(now(), vec![Input::Accounts(found)])? {
            self.perform(action);
        }
        let _ = ready.send(());
        while let Some(first) = rx.blocking_recv() {
            let start = Instant::now();
            let mut batch = vec![];
            let mut gone = vec![];
            for incoming in std::iter::once(first)
                .chain(std::iter::from_fn(|| rx.try_recv().ok()))
                .take(256)
            {
                if let Some((id, peer)) = incoming.peer {
                    self.peers.insert(id, peer);
                }
                match &incoming.input {
                    Input::Gone(id) => gone.push(*id),
                    Input::Tick => self.tick = false,
                    Input::Hello(_, PROTO) => {}
                    Input::Call(
                        _,
                        Call::Switch {
                            feature: Feature::Terminal,
                            on: false,
                            ..
                        },
                    ) => {
                        core.open_shells = self.terminals.count();
                    }
                    Input::Hello(..)
                    | Input::Stop(..)
                    | Input::Newer(..)
                    | Input::Call(_, Call::CloseThread { .. } | Call::ExportThread { .. }) => {
                        core.shells = self.terminals.busy_shells()
                    }
                    #[cfg(unix)]
                    Input::Exported(..) => core.shells = self.terminals.busy_shells(),
                    _ => {}
                }
                batch.push(incoming.input);
            }
            for action in core.batch(now(), batch)? {
                self.perform(action);
            }
            for id in gone {
                self.peers.remove(&id);
                self.outputs.gone(id);
                self.microphone.gone(id);
            }
            self.agents.retain(|_, tx| !tx.is_closed());
            if core.phones_due() {
                core.note_phones();
            }
            if core.finished() {
                break;
            }
            if core.ticking() && !self.tick {
                self.tick = true;
                self.timer(60, Input::Tick);
            }
            if start.elapsed() > Duration::from_millis(50) {
                log!("Slow batch took {:?}", start.elapsed());
            }
        }
        core.note_phones();
        core.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        let kept = core.kept();
        Ok(kept.map(|(program, mut kept)| {
            kept.files = self.outputs.left();
            (program, kept, self.terminals.left())
        }))
    }

    fn timer(&self, secs: u64, input: Input) {
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            let _ = tx.send(input.into()).await;
        });
    }

    fn blocking(&self, f: impl FnOnce() -> Option<Input> + Send + 'static) {
        let tx = self.tx.clone();
        self.rt.spawn_blocking(move || {
            if let Some(input) = f() {
                let _ = tx.blocking_send(input.into());
            }
        });
    }

    fn answer(&self, token: Token, f: impl FnOnce() -> Result<Reply, CallError> + Send + 'static) {
        let tx = self.tx.clone();
        let answer = self.rt.spawn_blocking(f);
        self.rt.spawn(async move {
            let answer = answer.await.unwrap_or(Err(error(ErrorCode::Internal)));
            let _ = tx.send(Input::Answer(token, answer).into()).await;
        });
    }

    fn perform(&mut self, out: Out) {
        match out {
            Out::Send(clients, msg) => {
                let line = Arc::new(encode(&*msg));
                for id in clients {
                    match self.peers.get_mut(&id) {
                        Some(Peer::Request(_)) => {
                            let Some(Peer::Request(socket)) = self.peers.remove(&id) else {
                                continue;
                            };
                            // The first line on a socket always fits.
                            let _ = socket.try_write(&line);
                            if *msg == ServerMsg::Stopping {
                                // Its end tells the client that the daemon is gone, so only the exit closes it.
                                std::mem::forget(socket);
                            } else {
                                log!("Refused client {id}");
                            }
                        }
                        Some(Peer::Window { tx, queued, .. }) => {
                            if queued.fetch_add(line.len(), Relaxed) > MAX_QUEUED {
                                self.disconnect(id);
                            } else {
                                let _ = tx.send(line.clone());
                            }
                        }
                        None => {}
                    }
                }
            }
            Out::Drop(id) => self.disconnect(id),
            Out::Interact(id, instance, start) => {
                if let Err(why) = self.terminals.agent(id, instance, start) {
                    let news = crate::core::interactive::News::Ended(Some(why.message));
                    self.blocking(move || Some(Input::Interactive(id, instance, news)));
                }
            }
            Out::ForwardedMessage(instance, token, prompt, call) => {
                let ready = self.terminals.forward_message(instance, prompt);
                let tx = self.tx.clone();
                self.rt.spawn(async move {
                    let result = ready.await.unwrap_or_else(|_| Err(error(ErrorCode::Gone)));
                    let input = Input::ForwardedMessage(token, call, instance, result);
                    let _ = tx.send(input.into()).await;
                });
            }
            Out::Start(id, start) => self.agent(id, |known, commands, hub| {
                agent::run(known, id, start, commands, hub)
            }),
            Out::Take(id, left) => self.agent(id, |known, commands, hub| {
                agent::take(known, id, left, commands, hub)
            }),
            Out::Control(id, cmd) => {
                if let Some(tx) = self.agents.get(&id) {
                    let _ = tx.send(cmd);
                }
            }
            Out::Add(token, path) => {
                self.blocking(move || Some(Input::Project(token, folders::project(&path))))
            }
            Out::List(token, path) => {
                self.answer(token, move || folders::list(&path).map(Reply::Folder))
            }
            Out::Recent(token, homes) => self.answer(token, move || {
                let found = person().map(|person| recent::recent(&person, &homes));
                Ok(Reply::Recent(found.unwrap_or_default()))
            }),
            Out::Commands(token, account, folder) => {
                let (engines, tx) = (self.engines.clone(), self.tx.clone());
                self.rt.spawn(async move {
                    let answer = commands::run(engines, account, folder).await;
                    let _ = tx.send(Input::Answer(token, answer).into()).await;
                });
            }
            Out::SignIn(token, account) => {
                let id = account.id;
                let before = self.sign_ins.remove(&id);
                let (stop, stopped) = oneshot::channel();
                let (engines, tx) = (self.engines.clone(), self.tx.clone());
                let task = self.rt.spawn(async move {
                    // Two at a time would want the same port.
                    if let Some((stop, before)) = before {
                        drop(stop);
                        let _ = before.await;
                    }
                    let answer = sign_in::run(engines, account, stopped).await;
                    let _ = tx.send(Input::SignedIn(token, answer).into()).await;
                });
                self.sign_ins.insert(id, (stop, task));
            }
            Out::LeaveBrowser => self.browser.leave(),
            Out::Browser(token, wish) => {
                let tx = self.tx.clone();
                let answer = self.browser.call(wish);
                self.rt.spawn(async move {
                    let _ = tx.send(Input::Answer(token, answer.await).into()).await;
                });
            }
            Out::LeaveMicrophone => drop(self.microphone.leave()),
            Out::Dictate(token, wish) => {
                let tx = self.tx.clone();
                let answer = self.microphone.call(token, wish);
                self.rt.spawn(async move {
                    let _ = tx.send(Input::Answer(token, answer.await).into()).await;
                });
            }
            Out::DictateAndTranslate(token, wish, config) => {
                let tx = self.tx.clone();
                let translator = self.translator.clone();
                let answer = self.microphone.call(token, wish);
                self.rt.spawn(async move {
                    let mut reply = answer.await;
                    if let Ok(Reply::Heard { text, translated }) = &mut reply {
                        let done = translator.translate(&config, text).await;
                        *translated = Some(done.map(|new| *text = new).map_err(|e| e.message));
                    }
                    let _ = tx.send(Input::Answer(token, reply).into()).await;
                });
            }
            Out::Translate(token, wish) => {
                let tx = self.tx.clone();
                let translator = self.translator.clone();
                self.rt.spawn(async move {
                    let reply = translator.call(wish).await;
                    let _ = tx.send(Input::Answer(token, reply).into()).await;
                });
            }
            Out::Sessions(token, accounts, taken, unused, projects) => {
                let engines = self.engines.clone();
                let scratch = self.scratch.clone();
                self.answer(token, move || {
                    Ok(Reply::Sessions(sessions::list(
                        &engines, &accounts, &taken, &unused, &projects, &scratch,
                    )))
                })
            }
            Out::Continue(id, accounts, folder, projects) => {
                let (engines, tx) = (self.engines.clone(), self.tx.clone());
                let pictures = self.pictures.clone();
                let database = self.database.clone();
                let stop = self.stop_readers.subscribe();
                self.readers.retain(|task| !task.is_finished());
                self.readers.push(self.rt.spawn(async move {
                    let (hub, session) = (tx.clone(), id.clone());
                    let read = tokio::task::spawn_blocking(move || {
                        let tell = |news| {
                            let _ = hub.blocking_send(Input::Past(session.clone(), news).into());
                        };
                        sessions::read(
                            &engines,
                            &pictures,
                            &accounts,
                            stop,
                            &session,
                            folder.as_deref(),
                            &projects,
                            &database,
                            tell,
                        )
                    });
                    // What an engine makes of a file can panic.
                    if read.await.is_err() {
                        let over = News::Over(Err(error(ErrorCode::Internal)));
                        let _ = tx.send(Input::Past(id, over).into()).await;
                    }
                }));
            }
            Out::Room(more) => {
                let _ = more.send(());
            }
            Out::Keep {
                token,
                data,
                small,
                width,
                height,
            } => {
                let pictures = self.pictures.clone();
                self.answer(token, move || {
                    let kept = pictures.keep(&data, small.as_deref(), width, height);
                    kept.map(Reply::Picture)
                })
            }
            Out::KeepSmall(token, id, small) => {
                let pictures = self.pictures.clone();
                self.answer(token, move || {
                    pictures.keep_small(id, &small).map(|()| Reply::Done)
                })
            }
            Out::Fetch {
                token,
                id,
                small,
                sent,
            } => {
                let pictures = self.pictures.clone();
                self.answer(token, move || {
                    pictures.data(id, small, sent).map(Reply::Data)
                })
            }
            #[cfg(unix)]
            Out::Machine(token, job) => self.blocking(move || Some(job.run(token))),
            #[cfg(unix)]
            Out::Adopt(mut prepared) => prepared.committed = true,
            Out::Git(job) => {
                let (scratch, terminals) = (self.scratch.clone(), self.terminals.clone());
                self.blocking(move || job.run(scratch, |threads| terminals.clear(threads)))
            }
            Out::File(token, wanted) => {
                let git = Git {
                    scratch: self.scratch.clone(),
                    ..Git::new()
                };
                self.answer(token, move || files::read(&git, person(), &wanted));
            }
            Out::Follow(client, of, path) => {
                if let Some(Peer::Window { queued, .. }) = self.peers.get(&client) {
                    self.outputs.follow(client, of, path, queued.clone());
                }
            }
            Out::Unfollow(client, of) => self.outputs.unfollow(client, of),
            Out::Hold(item, path) => self.outputs.hold(item, path),
            Out::TakeFile(left) => self.outputs.take(left),
            Out::LetGo(item) => self.outputs.let_go(item),
            Out::Read(item, path) => self.outputs.keep(item, path),
            Out::RecoverPictures(job) => {
                let pictures = self.pictures.clone();
                self.blocking(move || Some(job.run(&pictures)));
            }
            Out::CloseAgent(instance, force) => self.terminals.close_agent(instance, force),
            Out::EndShell(thread) => {
                let terminals = self.terminals.clone();
                self.blocking(move || {
                    terminals.close(&[thread]);
                    None
                })
            }
            Out::Terminal(on) => self.terminals.switch(on),
            Out::Releases(on) => {
                if let Some(task) = self.releases.take() {
                    task.abort();
                }
                if on && let Some(place) = &self.releases_at {
                    self.releases =
                        Some(self.rt.spawn(releases::run(place.clone(), self.tx.clone())));
                }
            }
            Out::WriteLinkFile(saved) => {
                let home = self.browser.home.clone();
                self.blocking(move || {
                    if let Err(error) = links::files::write(&home, &saved) {
                        log!("Could not write link #{}: {error}", saved.id);
                    }
                    None
                });
            }
            Out::RemoveLinkFile(id) => {
                let home = self.browser.home.clone();
                self.blocking(move || {
                    links::files::remove(&home, id.0.max(0) as u64);
                    None
                });
            }
            Out::AttachLink(token, saved) => {
                let home = self.browser.home.clone();
                self.answer(token, move || {
                    links::files::write(&home, &saved)
                        .map(Reply::LinkMark)
                        .map_err(|error| CallError {
                            code: ErrorCode::Internal,
                            message: format!("Could not store link file: {error}"),
                        })
                });
            }
            Out::EnrichLink {
                link,
                save_content,
                force_triage,
            } => {
                let tx = self.tx.clone();
                if self.releases_at.is_some()
                    && std::env::var_os("BATTLECRUISER_NO_ENRICH").is_none()
                {
                    let limit = self.enrich_limit.clone();
                    let home = self.browser.home.clone();
                    self.rt.spawn(async move {
                        let Ok(_permit) = limit.acquire().await else {
                            return;
                        };
                        let enriched = links::enrich::lookup(&link.url, save_content).await.ok();
                        let mut content_saved = false;
                        if let Some(ref e) = enriched
                            && (e.page_html.is_some() || e.page_markdown.is_some())
                        {
                            let num = link.id.0.max(0) as u64;
                            let page_url = e.page_url.clone();
                            let page_md = e.page_markdown.clone();
                            let page_html = e.page_html.clone();
                            let home_bg = home.clone();
                            content_saved = tokio::task::spawn_blocking(move || {
                                links::files::write_content(
                                    &home_bg,
                                    num,
                                    page_url.as_deref(),
                                    page_md.as_deref(),
                                    page_html.as_deref(),
                                )
                                .unwrap_or(false)
                            })
                            .await
                            .unwrap_or(false);
                        }
                        let _ = tx
                            .send(
                                Input::LinkEnriched {
                                    id: link.id,
                                    enriched,
                                    content_saved,
                                    force_triage,
                                }
                                .into(),
                            )
                            .await;
                    });
                } else if force_triage {
                    self.rt.spawn(async move {
                        let _ = tx
                            .send(
                                Input::LinkEnriched {
                                    id: link.id,
                                    enriched: None,
                                    content_saved: false,
                                    force_triage: true,
                                }
                                .into(),
                            )
                            .await;
                    });
                }
            }
            Out::TriageLink(job) => {
                let tx = self.tx.clone();
                let limit = self.triage_limit.clone();
                let engines = self.engines.clone();
                let bc_home = self.browser.home.clone();
                let scratch = self.scratch.clone();
                let id = job.link.id;
                self.rt.spawn(async move {
                    let Ok(_permit) = limit.acquire().await else {
                        let _ = tx
                            .send(Input::LinkTriaged { id, outcome: None }.into())
                            .await;
                        return;
                    };
                    let outcome = links::triage::run(engines, bc_home, scratch, job).await;
                    let _ = tx.send(Input::LinkTriaged { id, outcome }.into()).await;
                });
            }
            Out::SyncProjectMirror {
                project_name,
                project_path,
                links,
            } => {
                let home = self.browser.home.clone();
                self.blocking(move || {
                    if let Err(error) = links::mirror::sync_project(
                        &home,
                        &project_name,
                        Path::new(&project_path),
                        &links,
                    ) {
                        log!("Could not mirror links for {project_name}: {error}");
                    }
                    None
                });
            }
            Out::SyncLinks(config) => {
                if let Some(task) = self.link_sync.take() {
                    task.abort();
                }
                let tx = self.tx.clone();
                let max_items = config.effective_max_items();
                let task = match config.source {
                    LinkSyncSource::Browser => {
                        let future = self.browser.bookmarks(max_items);
                        self.rt.spawn(async move {
                            let result = future.await;
                            let _ = tx.send(Input::LinksSynced(result).into()).await;
                        })
                    }
                    LinkSyncSource::Command => {
                        let env = self.env.clone();
                        let command = config.command.clone();
                        self.rt.spawn(async move {
                            let result = links::sync::run_command(&env, &command, max_items).await;
                            let _ = tx.send(Input::LinksSynced(result).into()).await;
                        })
                    }
                };
                self.link_sync = Some(task);
            }
            Out::LinkSyncTimer(interval) => {
                if let Some(task) = self.link_sync_timer.take() {
                    task.abort();
                }
                if let Some(minutes) = interval.filter(|&m| m > 0) {
                    let tx = self.tx.clone();
                    let wait = Duration::from_secs(u64::from(minutes) * 60);
                    self.link_sync_timer = Some(self.rt.spawn(async move {
                        loop {
                            tokio::time::sleep(wait).await;
                            if tx.send(Input::LinkSyncTick.into()).await.is_err() {
                                return;
                            }
                        }
                    }));
                }
            }
            Out::StopLinkSync => {
                if let Some(task) = self.link_sync.take() {
                    task.abort();
                }
                if let Some(task) = self.link_sync_timer.take() {
                    task.abort();
                }
            }
            Out::Phones(on) => {
                if !on {
                    for (_, task) in self.pushes.drain() {
                        task.abort();
                    }
                }
                let before = self.phones.take();
                if let Some(before) = &before {
                    before.abort();
                }
                let door = phone::run(self.phones_at.clone(), self.tx.clone(), self.build.clone());
                self.phones = on.then(|| {
                    self.rt.spawn(async move {
                        // The port is free only when the last one is gone.
                        if let Some(before) = before {
                            let _ = before.await;
                        }
                        door.await;
                    })
                });
            }
            Out::Push(delivery) => {
                self.pushes.retain(|_, task| !task.is_finished());
                let key = (delivery.phone, delivery.thread);
                if let Some(before) = self.pushes.remove(&key) {
                    before.abort();
                }
                let (hub, stop) = (self.tx.clone(), self.stop_readers.subscribe());
                let task = self.rt.spawn(phone::push::send(delivery, hub, stop));
                self.pushes.insert(key, task);
            }
            Out::Known(answer, phone) => {
                let _ = answer.send(phone);
            }
            Out::Paired(answer, paired) => {
                let _ = answer.send(paired);
            }
            Out::Scan(homes) => {
                let homes = Arc::new(homes);
                self.homes.send_replace(homes.clone());
                let homes = Arc::downgrade(&homes);
                let (engines, tx) = (self.engines.clone(), self.tx.clone());
                let scanning = self.scanning.clone();
                self.rt.spawn(async move {
                    let _one = scanning.lock().await;
                    // A newer scan may already have run with a different choice.
                    let Some(homes) = homes.upgrade() else { return };
                    let found = tokio::task::spawn_blocking(move || accounts(&engines, &homes));
                    if let Ok(found) = found.await {
                        let _ = tx.send(Input::Accounts(found).into()).await;
                    }
                });
            }
            Out::Brief(job) => {
                self.briefs.retain(|_, task| !task.is_finished());
                let thread = job.thread;
                if let Some(before) = self.briefs.remove(&thread) {
                    before.abort();
                }
                let task = self.rt.spawn(crate::brief::run(
                    self.engines.clone(),
                    self.scratch.clone(),
                    job,
                    self.tx.clone(),
                ));
                self.briefs.insert(thread, task);
            }
            Out::StopBriefs => {
                for (_, task) in self.briefs.drain() {
                    task.abort();
                }
            }
            Out::CheckBuild if !system::HANDS_OVER => {}
            Out::CheckBuild => {
                let (path, build) = (self.exe.clone(), self.build.clone());
                self.blocking(move || {
                    let other = home::build_of(&path).is_ok_and(|now| now != build);
                    let agrees = || {
                        handover::keeps_the_data(&path).unwrap_or_else(|error| {
                            log!("{} can't take over: {error:#}", path.display());
                            false
                        })
                    };
                    (other && agrees()).then_some(Input::Newer(path))
                });
            }
            Out::Stopping => {
                for (_, task) in self.briefs.drain() {
                    task.abort();
                }
                if let Some(task) = self.link_sync.take() {
                    task.abort();
                }
                if let Some(task) = self.link_sync_timer.take() {
                    task.abort();
                }
                self.terminals.stop();
                self.timer(12, Input::Deadline)
            }
            Out::HandingOver => {
                for (_, task) in self.briefs.drain() {
                    task.abort();
                }
                if let Some(task) = self.link_sync.take() {
                    task.abort();
                }
                if let Some(task) = self.link_sync_timer.take() {
                    task.abort();
                }
                self.terminals.hand_over();
                self.timer(12, Input::Deadline)
            }
        }
    }

    fn agent<F: Future<Output = End> + Send + 'static>(
        &mut self,
        id: ThreadId,
        run: impl FnOnce(agent::Known, mpsc::UnboundedReceiver<Control>, Sender) -> F,
    ) {
        let (tx, commands) = mpsc::unbounded_channel();
        self.agents.insert(id, tx);
        let hub = self.tx.clone();
        let known = agent::Known {
            engines: self.engines.clone(),
            pictures: self.pictures.clone(),
            home: self.browser.home.clone(),
            in_use: self.homes.subscribe(),
            exe: self.exe.clone(),
        };
        let agent = run(known, commands, hub.clone());
        let agent = self.rt.spawn(agent);
        self.rt.spawn(async move {
            // What an engine makes of its agent's output can panic.
            let end = agent.await.unwrap_or_else(|_| {
                End::Exit(Failure::Agent {
                    message: "Battlecruiser failed on what the agent said.".into(),
                })
            });
            let end = match end {
                End::Exit(why) => Input::Exit(id, why),
                End::Left(left) => Input::Left(id, *left),
            };
            let _ = hub.send(end.into()).await;
        });
    }

    fn disconnect(&mut self, id: Client) {
        if let Some(Peer::Window { cancel, .. }) = self.peers.remove(&id) {
            log!("Dropped client {id}");
            let _ = cancel.send(());
        }
    }
}
