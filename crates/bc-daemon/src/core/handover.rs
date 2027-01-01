use super::*;
use serde::{Deserialize, Serialize};

/// What one daemon knows and the database does not. Clients come back by themselves.
#[derive(Serialize, Deserialize, Default)]
pub struct Kept {
    threads: Vec<Working>,
    limited: HashMap<AccountId, i64>,
    /// `None` from a daemon that did not know it, or that is gone: then the database says.
    #[serde(default)]
    pub(super) interrupted: Option<BTreeSet<ThreadId>>,
    /// What its calls write.
    #[serde(default)]
    pub files: Vec<output::Left>,
}

/// A thread with an agent.
#[derive(Serialize, Deserialize)]
struct Working {
    thread: ThreadId,
    agent: Option<agent::Left>,
    #[serde(default)]
    interactive: Option<Interactive>,
    #[serde(default)]
    switched: Option<interactive::Claim>,
    #[serde(default)]
    terminal_followups: bool,
    begun: bool,
    #[serde(default)]
    history: Option<String>,
    #[serde(default)]
    send_after_reload: bool,
    activity: Activity,
    #[serde(default)]
    mode: Option<Mode>,
    background: Vec<String>,
    asks: HashMap<String, AskId>,
    open: Vec<OpenAsk>,
    keys: HashMap<Key, ItemId>,
    streaming: Vec<Item>,
    hidden: HashMap<ItemId, ItemId>,
}

impl Kept {
    pub fn agents(&self) -> impl Iterator<Item = &agent::Left> {
        self.threads
            .iter()
            .filter_map(|thread| thread.agent.as_ref())
    }

    pub(super) fn threads(&self) -> Vec<ThreadId> {
        self.threads.iter().map(|thread| thread.thread).collect()
    }
}

impl Core {
    pub(super) fn hand_over(&mut self, client: Client, program: PathBuf) {
        if !crate::system::HANDS_OVER || !program.is_absolute() {
            return self.refuse(client);
        }
        self.send(vec![client], ServerMsg::Stopping);
        self.make_way(program);
    }

    /// From here on nothing begins, but what an agent still says is heard until it is ready.
    pub(super) fn make_way(&mut self, program: PathBuf) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        self.next_program = Some(program);
        self.out.push(Out::HandingOver);
        let running = self.active.values();
        for run in running.filter(|run| run.process == Process::Up) {
            self.out.push(Out::Control(run.row.id, Control::Leave));
        }
    }

    /// `None` when it just ends. An agent that was not ready in time is not in there, and its turn fails.
    pub fn kept(&mut self) -> Option<(PathBuf, Kept)> {
        let program = self.next_program.take()?;
        let threads = self.left.drain().filter_map(|(thread, agent)| {
            let run = self.active.remove(&thread)?;
            Some(Working {
                thread,
                agent,
                interactive: run.live.interactive,
                switched: run.switched,
                terminal_followups: run.terminal_followups,
                begun: run.begun,
                history: run.history,
                send_after_reload: run.send_after_reload,
                activity: run.live.activity,
                mode: run.live.mode,
                background: run.background,
                asks: run.asks,
                open: run.live.asks,
                keys: run.keys,
                streaming: run.streaming.into_values().collect(),
                hidden: run.hidden,
            })
        });
        let kept = Kept {
            threads: threads.collect(),
            limited: std::mem::take(&mut self.limited),
            interrupted: Some(std::mem::take(&mut self.interrupted)),
            files: vec![],
        };
        Some((program, kept))
    }

    pub(super) fn restore(&mut self, kept: Kept) -> Sql<()> {
        self.limited = kept.limited;
        for file in kept.files {
            self.held.insert(file.item, file.path.clone());
            self.out.push(Out::TakeFile(file));
        }
        for was in kept.threads {
            let run = Run::load(&self.db, was.thread)?;
            let mut run = run.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
            run.live.interactive = was.interactive;
            run.switched = was.switched;
            run.terminal_followups = was.terminal_followups;
            run.process = if was.interactive.is_some() {
                Process::Interactive
            } else {
                Process::Up
            };
            run.touched = self.now;
            run.begun = was.begun;
            run.history = was.history;
            run.background = was.background;
            run.asks = was.asks;
            run.keys = was.keys;
            run.streaming = was.streaming.into_iter().map(|i| (i.id, i)).collect();
            run.hidden = was.hidden;
            run.live.activity = was.activity;
            run.live.mode = was.mode;
            run.live.asks = was.open;
            run.live.background = run.in_background(self)?;
            run.row.state = run.state();
            if let Some(agent) = was.agent {
                self.out.push(Out::Take(was.thread, agent));
            }
            if was.send_after_reload {
                run.send_waiting(self, None)?;
            }
            self.active.insert(was.thread, run);
        }
        Ok(())
    }
}
