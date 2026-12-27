//! The subagents that run go on, as fast as fifty of them do.

use crate::albums::SHOTS;
use crate::{World, data, lock, now};
use bc_proto::*;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::Duration;

const SMALL: ThreadId = ThreadId(12);
const LARGE: ThreadId = ThreadId(13);
const WORDS: &str =
    "The pages name the old version in the first paragraph and again in the example below it. ";

/// Every 25 ms one of each thread writes a word, and every 50 ms another one makes a call.
pub fn go_on(world: &Arc<Mutex<World>>) {
    {
        let mut world = lock(world);
        if world.transcripts.contains_key(&SHOTS) {
            world.begin(SHOTS);
            world.change(SHOTS, |t| t.live.activity = Activity::Working);
            world.set_state(SHOTS, State::Working);
        }
    }
    for beat in 0..=usize::MAX {
        sleep(Duration::from_millis(25));
        let mut world = lock(world);
        for thread in [SMALL, LARGE] {
            let running = world.running(thread);
            // The first of the large thread is the one with most in it.
            let writer = if thread == LARGE {
                running.first()
            } else {
                running.last()
            };
            if let Some(&writer) = writer {
                world.write(thread, writer, beat);
            }
            let slower = if thread == LARGE { 2 } else { 40 };
            if beat % slower == 0
                && let Some(&next) = running.get(beat / slower % running.len().max(1))
                && Some(&next) != writer
            {
                world.call_again(thread, next, beat);
            }
        }
        if beat % 80 == 40 {
            world.take_picture(SHOTS, 800 + beat as u64 / 80);
        }
        let small = world.running(SMALL);
        match (beat, &small[..]) {
            (400, [.., last]) => world.take_back(SMALL, *last),
            (800, [.., before, _]) => world.finish(SMALL, *before),
            _ => {}
        }
    }
}

impl World {
    fn running(&self, thread: ThreadId) -> Vec<ItemId> {
        let all = self.transcripts.get(&thread).map(|t| &t.subagents);
        let running = all.into_iter().flatten();
        running
            .filter(|s| s.status == Status::Running)
            .map(|s| s.id)
            .collect()
    }

    /// The subagents of a thread and what else it left running.
    pub fn stop_the_others(&mut self, thread: ThreadId) {
        let all = self.transcripts.get(&thread).map(|t| &t.subagents);
        let running = all.into_iter().flatten();
        let running = running.filter(|s| s.status == Status::Running);
        let stopped = running.map(|s| Subagent {
            status: Status::Stopped,
            ended: Some(now()),
            ..s.clone()
        });
        self.news(thread, stopped.collect(), vec![]);
        self.change(thread, |t| t.live.background.clear());
    }

    /// Tells what became of the entry of a subagent.
    fn entry(&mut self, thread: ThreadId, id: ItemId) {
        let Some(inside) = self.transcripts.get(&ThreadId(id.0)) else {
            return;
        };
        let page = &inside.page;
        let end = page.turns.first().and_then(|t| t.end.clone());
        let all = self.transcripts.get(&thread);
        let Some(mut entry) = all.and_then(|t| Subagent::find(&t.subagents, id)).cloned() else {
            return;
        };
        let before = entry.clone();
        data::count(&mut entry, page);
        if let Some(end) = end {
            entry.status = Status::Done;
            entry.ended = Some(end.at);
        }
        if entry != before {
            self.news(thread, vec![entry], vec![]);
        }
    }

    fn news(&mut self, thread: ThreadId, changed: Vec<Subagent>, removed: Vec<ItemId>) {
        let news = Subagents {
            thread,
            changed,
            removed,
        };
        if let Some(t) = self.transcripts.get_mut(&thread) {
            news.clone().apply(&mut t.subagents);
        }
        self.tell(ServerMsg::Subagents(news), Some(thread));
    }

    fn write(&mut self, thread: ThreadId, id: ItemId, beat: usize) {
        let inside = ThreadId(id.0);
        let last = self
            .transcripts
            .get(&inside)
            .and_then(|t| t.page.items.last());
        let text = match last {
            Some(Item {
                id,
                status: Status::Running,
                content: Content::Text(text),
                ..
            }) => Some((*id, text.len())),
            _ => None,
        };
        let Some((item, at)) = text else {
            self.add(inside, Content::Text("I see. ".into()), Status::Running);
            return self.entry(thread, id);
        };
        if at > 1500 {
            self.change(inside, |t| crate::finish(t, item, Status::Done));
            return self.call_again(thread, id, beat);
        }
        let word = WORDS.split_inclusive(' ').cycle().nth(beat % 17);
        let append = Append {
            thread: inside,
            item,
            at: at as u64,
            text: word.unwrap_or_default().into(),
        };
        if let Some(t) = self.transcripts.get_mut(&inside) {
            let _ = t.append(&append);
        }
        self.tell(ServerMsg::Append(append), Some(inside));
    }

    fn call_again(&mut self, thread: ThreadId, id: ItemId, beat: usize) {
        let label = format!("Read page {beat}");
        let call = data::tool("Read", ToolKind::Read, &label, "pages", "60 lines");
        self.add(ThreadId(id.0), Content::Tool(call), Status::Done);
        self.entry(thread, id);
    }

    fn finish(&mut self, thread: ThreadId, id: ItemId) {
        let report = Content::Text("All of them are right now.".into());
        self.add(ThreadId(id.0), report, Status::Done);
        self.end_inside(id);
        self.entry(thread, id);
        self.change(thread, |t| crate::finish(t, id, Status::Done));
    }

    fn end_inside(&mut self, id: ItemId) {
        self.change(ThreadId(id.0), |t| {
            if let Some(turn) = t.page.turns.first_mut() {
                turn.end = Some(End {
                    at: now(),
                    outcome: Outcome::Completed,
                });
            }
            t.live.activity = Activity::Resting;
        });
    }

    fn take_back(&mut self, thread: ThreadId, id: ItemId) {
        self.transcripts.remove(&ThreadId(id.0));
        self.news(thread, vec![], vec![id]);
        if let Some(t) = self.transcripts.get_mut(&thread) {
            t.page.items.retain(|i| i.id != id);
        }
        let change = Change {
            thread,
            turns: vec![],
            items: vec![],
            removed: vec![id],
            live: None,
        };
        self.tell(ServerMsg::Change(change), Some(thread));
    }
}
