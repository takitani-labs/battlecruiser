//! What the daemon says about phones. All of them are made up, also the one that types the code after some seconds.

use crate::{World, lock, now};
use bc_proto::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::Duration;

const MINUTE: Millis = 60_000;
/// How long the person needs to scan the code.
const SCANS: Duration = Duration::from_secs(12);

pub struct Door {
    now: Phones,
    pub wants: Wants,
    /// How long a code works.
    lasts: Millis,
    last_id: i64,
    /// Windows that wait for something else than they know.
    waiting: HashMap<thread::ThreadId, (u64, Phones)>,
}

fn on() -> Access {
    let url = "https://desk.tail1234.ts.net:7447".into();
    Access::On { url }
}

impl Door {
    pub fn new(access: &str, count: i64, here: i64, lasts: Millis) -> Self {
        let phone = |id: i64| {
            // From some weeks ago until today.
            let paired = now() - (count - id + 1) * 1_300 * MINUTE;
            let name = ["iPhone", "Android", "iPad", "Another device"][id as usize % 4];
            let here = access == "on" && id <= here;
            let seen = match id % 5 {
                _ if here => now(),
                2 => paired,
                n => now() - n * n * 7 * MINUTE,
            };
            Phone {
                id: PhoneId(id),
                name: name.into(),
                paired,
                seen: seen.max(paired),
                here,
            }
        };
        let why =
            "Tailscale is not connected on this computer. Connect it, and this goes on by itself.";
        let access = match access {
            "on" => on(),
            "blocked" => Access::Blocked { why: why.into() },
            _ => Access::Off,
        };
        Self {
            now: Phones {
                access,
                code: None,
                paired: (1..=count).map(phone).collect(),
                reached: false,
            },
            wants: Wants::default(),
            lasts,
            last_id: count,
            waiting: HashMap::new(),
        }
    }
}

impl World {
    fn say(&self, client: thread::ThreadId, id: u64, result: Result<Reply, CallError>) {
        if let Some(client) = self.clients.get(&client) {
            let _ = client.send.send(encode(&ServerMsg::Reply { id, result }));
        }
    }

    pub fn allow_phones(&mut self, open: bool) {
        self.change_phones(|phones| {
            phones.code = None;
            phones.access = if open { Access::Opening } else { Access::Off };
            for phone in phones.paired.iter_mut().filter(|phone| phone.here) {
                (phone.here, phone.seen) = (false, now());
            }
        });
    }

    fn change_phones(&mut self, change: impl FnOnce(&mut Phones)) {
        change(&mut self.door.now);
        let now = self.door.now.clone();
        for (client, (id, known)) in std::mem::take(&mut self.door.waiting) {
            if known == now {
                self.door.waiting.insert(client, (id, known));
            } else {
                self.say(client, id, Ok(Reply::Phones(now.clone())));
            }
        }
    }
}

fn later(world: &Arc<Mutex<World>>, wait: Duration, act: impl FnOnce(&mut World) + Send + 'static) {
    let world = world.clone();
    thread::spawn(move || {
        sleep(wait);
        act(&mut lock(&world));
    });
}

pub fn call(world: &Arc<Mutex<World>>, id: u64, call: PhoneCall) {
    let client = thread::current().id();
    let mut state = lock(world);
    let result = match call {
        PhoneCall::Watch { known } => {
            let now = state.door.now.clone();
            if let Some((before, _)) = state.door.waiting.remove(&client) {
                state.say(client, before, Ok(Reply::Phones(now.clone())));
            }
            if known.as_ref() == Some(&now) {
                state.door.waiting.insert(client, (id, now));
                return;
            }
            Reply::Phones(now)
        }
        PhoneCall::Allow { on: open } => {
            if open && state.off.contains(&Feature::Phone) {
                let denied = crate::error(ErrorCode::Denied, "Phone is turned off.");
                return state.say(client, id, Err(denied));
            }
            state.allow_phones(open);
            if open {
                later(world, Duration::from_millis(700), |state| {
                    if state.door.now.access == Access::Opening {
                        state.change_phones(|phones| phones.access = on());
                    }
                });
            }
            Reply::Done
        }
        PhoneCall::Pair => {
            let until = now() + state.door.lasts;
            state.change_phones(|phones| phones.code = Some(until));
            later(world, SCANS, move |state| pairs(state, until));
            later(world, SCANS + Duration::from_secs(2), comes);
            let code = "7KQ2-MX4P".into();
            Reply::PairingCode(PairingCode { code, until })
        }
        PhoneCall::Forget { phone } => {
            state.change_phones(|phones| phones.paired.retain(|one| one.id != phone));
            Reply::Done
        }
    };
    state.say(client, id, Ok(result));
}

/// The last one opens the page and closes it again, over and over.
pub fn visit(world: &Arc<Mutex<World>>, every: Duration) {
    loop {
        sleep(every);
        lock(world).change_phones(|phones| {
            let on = matches!(phones.access, Access::On { .. });
            if let Some(phone) = phones.paired.last_mut().filter(|_| on) {
                (phone.here, phone.seen) = (!phone.here, now());
            }
        });
    }
}

/// The one that paired last opens the page.
fn comes(state: &mut World) {
    if !matches!(state.door.now.access, Access::On { .. }) {
        return;
    }
    let newest = PhoneId(state.door.last_id);
    state.change_phones(|phones| {
        for phone in &mut phones.paired {
            if phone.id == newest && phone.seen == phone.paired {
                (phone.here, phone.seen) = (true, now().max(phone.paired + 1));
            }
        }
    });
}

/// Unless the code ended before.
fn pairs(state: &mut World, code: Millis) {
    if state.door.now.code != Some(code) || code <= now() {
        return;
    }
    state.door.last_id += 1;
    let id = PhoneId(state.door.last_id);
    state.change_phones(|phones| {
        (phones.code, phones.reached) = (None, true);
        phones.paired.push(Phone {
            id,
            name: "iPhone".into(),
            paired: now(),
            seen: now(),
            here: false,
        });
    });
}
