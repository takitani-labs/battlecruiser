use crate::SCRATCH;
use crate::core::{Client, Control, Core, Homes, Input, Out, Token};
use crate::pictures::Pictures;
use crate::socket::Peer;
use crate::terminal::Terminals;
use crate::{agent, db, folders, phone, recent, socket};
use anyhow::Result;
use bc_engine::Engine;
use bc_proto::{
    Account, AccountId, CallError, Failure, MAX_CALL_BYTES, Millis, PROTO, Reply, ServerMsg,
    ThreadId, encode, home,
};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UnixListener;
use tokio::runtime::Handle;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio::task::JoinHandle;

/// A window that does not read this much stands still. One picture must not fill it: the next message would end the
/// connection.
pub const MAX_QUEUED: usize = 2 * MAX_CALL_BYTES;

pub type Sender = mpsc::Sender<Incoming>;
pub type Engines = Arc<Vec<Box<dyn Engine>>>;
pub struct Incoming {
    pub input: Input,
    pub peer: Option<(Client, Peer)>,
}
impl From<Input> for Incoming {
    fn from(input: Input) -> Self {
        Self { input, peer: None }
    }
}

fn now() -> Millis {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as Millis)
}

fn person() -> Option<PathBuf> {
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
            let Ok(home) = found.home.into_os_string().into_string() else {
                continue;
            };
            let key = (engine.name().to_owned(), home);
            let (model, effort) = if homes.contains(&key) {
                engine.settings(Path::new(&key.1))
            } else {
                (None, None)
            };
            out.push(Account {
                id: AccountId(0),
                engine: key.0,
                agent: engine.title().into(),
                shares: engine.shares(),
                name: found.name,
                home: key.1,
                present: true,
                used: None,
                models: found.models,
                model,
                effort,
                limited_until: None,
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
    phones_at: phone::Place,
) -> Result<()> {
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let (tx, rx) = mpsc::channel(1024);
    let terminals = Arc::new(Terminals::new(std::env::vars_os().collect(), tx.clone()));
    let hub = Hub {
        tx: tx.clone(),
        rt: Handle::current(),
        engines,
        pictures: Arc::new(Pictures::new(dir.join("pictures"))),
        scratch: dir.join(SCRATCH),
        exe,
        build,
        peers: HashMap::new(),
        agents: HashMap::new(),
        terminals: terminals.clone(),
        scanning: Arc::default(),
        homes: Arc::default(),
        tick: false,
        phones_at,
        phones: None,
    };
    let (ready, init) = oneshot::channel();
    let (done, finished) = oneshot::channel();
    let database = dir.join(crate::DATABASE);
    let thread = std::thread::Builder::new()
        .name("hub".into())
        .spawn(move || {
            let result = hub.run(database, rx, ready);
            let _ = done.send(());
            result
        })?;
    if init.await.is_ok() {
        let listener = UnixListener::bind(path).and_then(|listener| {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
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
            tokio::select! {
                _ = term.recv() => {},
                _ = int.recv() => {},
            }
            let _ = tx.send(Input::Stop(None, false).into()).await;
        });
    }
    let _ = finished.await;
    thread
        .join()
        .map_err(|_| anyhow::anyhow!("The hub failed"))?
}

struct Hub {
    tx: Sender,
    rt: Handle,
    engines: Engines,
    pictures: Arc<Pictures>,
    scratch: PathBuf,
    exe: PathBuf,
    build: String,
    peers: HashMap<Client, Peer>,
    agents: HashMap<ThreadId, mpsc::UnboundedSender<Control>>,
    terminals: Arc<Terminals>,
    scanning: Arc<Mutex<()>>,
    homes: Arc<Homes>,
    tick: bool,
    phones_at: phone::Place,
    phones: Option<JoinHandle<()>>,
}

/// Also when it fails. The connections close after that.
impl Drop for Hub {
    fn drop(&mut self) {
        self.terminals.stop();
        self.terminals.wait();
    }
}

impl Hub {
    fn run(
        mut self,
        path: PathBuf,
        mut rx: mpsc::Receiver<Incoming>,
        ready: oneshot::Sender<()>,
    ) -> Result<()> {
        let db = db::open(&path).map_err(|error| crate::cannot_open(&path, &error))?;
        let mut core = Core::new(db, self.build.clone(), now())?;
        let found = accounts(&self.engines, &core.homes()?);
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
                    Input::Hello(..) | Input::Stop(..) => core.shells = self.terminals.busy(),
                    _ => {}
                }
                batch.push(incoming.input);
            }
            for action in core.batch(now(), batch)? {
                self.perform(action);
            }
            for id in gone {
                self.peers.remove(&id);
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
        Ok(())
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
        self.blocking(move || Some(Input::Answer(token, f())))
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
            Out::Start(id, start) => {
                let (tx, commands) = mpsc::unbounded_channel();
                self.agents.insert(id, tx);
                let hub = self.tx.clone();
                let (engines, pictures) = (self.engines.clone(), self.pictures.clone());
                let agent = agent::run(engines, pictures, id, start, commands, hub.clone());
                let agent = self.rt.spawn(agent);
                self.rt.spawn(async move {
                    // What an engine makes of its agent's output can panic.
                    let exit = agent.await.unwrap_or_else(|_| Failure::Agent {
                        message: "Battlecruiser failed on what the agent said.".into(),
                    });
                    let _ = hub.send(Input::Exit(id, exit).into()).await;
                });
            }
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
            Out::Fetch(token, id, small) => {
                let pictures = self.pictures.clone();
                self.answer(token, move || pictures.data(id, small).map(Reply::Data))
            }
            Out::Git(job) => {
                let (scratch, terminals) = (self.scratch.clone(), self.terminals.clone());
                self.blocking(move || job.run(scratch, |threads| terminals.clear(threads)))
            }
            Out::Phones(on) => {
                let before = self.phones.take();
                if let Some(before) = &before {
                    before.abort();
                }
                let door = phone::run(self.phones_at, self.tx.clone(), self.build.clone());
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
            Out::Known(answer, phone) => {
                let _ = answer.send(phone);
            }
            Out::Paired(answer, paired) => {
                let _ = answer.send(paired);
            }
            Out::Scan(homes) => {
                self.homes = Arc::new(homes);
                let homes = Arc::downgrade(&self.homes);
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
            Out::CheckBuild => {
                let path = self.exe.clone();
                let build = self.build.clone();
                self.blocking(move || {
                    home::build_of(&path)
                        .is_ok_and(|v| v != build)
                        .then_some(Input::Stop(None, true))
                });
            }
            Out::Stopping => {
                self.terminals.stop();
                self.timer(12, Input::Deadline)
            }
        }
    }

    fn disconnect(&mut self, id: Client) {
        if let Some(Peer::Window { cancel, .. }) = self.peers.remove(&id) {
            log!("Dropped client {id}");
            let _ = cancel.send(());
        }
    }
}
