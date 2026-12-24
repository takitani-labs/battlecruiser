use super::sending::{disconnect, reconnect};
use super::*;
use bc_proto::RequestId;
use std::collections::{HashMap, HashSet};

const PLACES: [Showing; 2] = [Showing::Thread(ONE), NEW];

struct Peer {
    ui: Ui<'static>,
    up: bool,
    /// What the daemon said and this window did not read yet.
    unread: Vec<Event>,
}

impl Peer {
    fn open(cx: &TestAppContext) -> Self {
        let mut ui = Ui::new(Box::leak(Box::new(cx.new_app())), shell());
        ui.show(PLACES[0]);
        Self {
            ui,
            up: true,
            unread: Vec::new(),
        }
    }
}

/// One daemon, two windows, and a person who writes in both.
struct World {
    cx: TestAppContext,
    random: u64,
    peers: [Peer; 2],
    drafts: HashMap<Place, String>,
    accepted: HashSet<RequestId>,
    sent: Vec<String>,
    /// What was typed and never deleted.
    words: Vec<String>,
    last: usize,
}

impl World {
    fn pick(&mut self, n: usize) -> usize {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 32) as usize % n
    }

    /// Replaces the draft that the window knew.
    fn replace(&mut self, by: usize, place: Place, was: &str, text: &str) -> bool {
        let now = self.drafts.entry(place).or_default();
        let known = now == was;
        if known && now != text {
            *now = text.into();
            let other = &mut self.peers[1 - by];
            if other.up {
                let text = text.into();
                let news = ServerMsg::Draft { place, text };
                other.unread.push(Event::Message(Box::new(news)));
            }
        }
        known
    }

    fn draft(&self, place: Place) -> String {
        self.drafts.get(&place).cloned().unwrap_or_default()
    }

    fn serve(&mut self, by: usize) {
        if self.peers[by].ui.calls.is_empty() {
            return;
        }
        let (id, call) = next_call(&self.peers[by].ui.calls);
        let refused = self.pick(4) == 0;
        let result = match call {
            Call::Open { .. } => Ok(Reply::Opened(Default::default())),
            Call::Draft { place } => Ok(Reply::Draft(self.draft(place))),
            Call::SaveDraft { place, was, text } => {
                let saved = self.replace(by, place, &was, &text);
                Ok(match saved {
                    true => Reply::Done,
                    false => Reply::Draft(self.draft(place)),
                })
            }
            Call::Send { .. } if refused => Err(CallError {
                code: ErrorCode::Stopping,
                message: String::new(),
            }),
            Call::Send {
                request, was, text, ..
            } => {
                if self.accepted.insert(request) {
                    self.replace(by, PLACES[0].place(), &was, "");
                    self.sent.push(text);
                }
                Ok(Reply::Done)
            }
            _ => Ok(Reply::Done),
        };
        let reply = Box::new(ServerMsg::Reply { id, result });
        self.peers[by].unread.push(Event::Message(reply));
    }

    fn read(&mut self, by: usize, count: usize) {
        let Peer { ui, unread, .. } = &mut self.peers[by];
        let batch = unread.drain(..count.min(unread.len())).collect();
        ui.store.update(ui.cx, |s, cx| s.receive(batch, cx));
        ui.cx.run_until_parked();
    }

    fn cut(&mut self, by: usize) {
        let Peer { ui, up, unread } = &mut self.peers[by];
        if std::mem::replace(up, false) {
            unread.clear();
            while ui.calls.try_recv().is_ok() {}
            disconnect(ui);
        }
    }

    fn connect(&mut self, by: usize) {
        let peer = &mut self.peers[by];
        if !std::mem::replace(&mut peer.up, true) {
            reconnect(&mut peer.ui);
        }
    }

    /// `false`: it says why it stays, or waits for an answer.
    fn close(&mut self, by: usize) -> bool {
        let ui = &mut self.peers[by].ui;
        let told = ui.update(|p, _, _| !matches!(p.close, Close::Open));
        if told || !ui.cx.simulate_close() {
            return false;
        }
        self.reopen(by);
        true
    }

    fn reopen(&mut self, by: usize) {
        if self.pick(2) == 0 {
            while !self.peers[by].ui.calls.is_empty() {
                self.serve(by);
            }
        }
        self.peers[by] = Peer::open(&self.cx);
    }

    fn step(&mut self) -> String {
        let by = self.pick(2);
        let kind = self.pick(26);
        let word = format!("w{} ", self.last + 1);
        let place = PLACES[self.pick(2)];
        let ui = &mut self.peers[by].ui;
        let sending = ui.sending();
        let did = match kind {
            0..=4 if !sending => {
                ui.cx.simulate_input(&word);
                self.last += 1;
                self.words.push(word.clone());
                format!("types {word}")
            }
            5 => {
                ui.update(|p, w, cx| p.return_text(place.place(), &word, w, cx));
                self.last += 1;
                self.words.push(word.clone());
                format!("gets {word} back in {place:?}")
            }
            6 if !sending => {
                let text = ui.text();
                ui.keys("ctrl-a backspace");
                self.words.retain(|word| !text.contains(word));
                format!("deletes {text:?}")
            }
            7..=8 if ui.update(|p, _, _| p.showing()) == Some(PLACES[0]) => {
                ui.keys("enter");
                "presses Enter".into()
            }
            9 => {
                ui.show(place);
                format!("goes to {place:?}")
            }
            10..=11 => {
                ui.tick(500);
                "pauses".into()
            }
            12..=16 => {
                self.serve(by);
                "is answered".into()
            }
            17..=20 => {
                let count = 1 + self.pick(3);
                self.read(by, count);
                format!("reads {count}")
            }
            21 => {
                self.cut(by);
                "is cut off".into()
            }
            22 => {
                self.cut(by);
                self.cut(1 - by);
                "sees the daemon end".into()
            }
            23 => {
                let closed = self.close(by);
                format!("closes: {closed}")
            }
            _ => {
                self.connect(by);
                "connects".into()
            }
        };
        if self.peers[by].ui.cx.windows().is_empty() {
            self.reopen(by);
            return format!("{by} {did}, and is gone");
        }
        format!("{by} {did}")
    }

    /// Until nobody has anything left to say.
    fn rest(&mut self) {
        for _ in 0..50 {
            for by in 0..2 {
                self.connect(by);
                while !self.peers[by].ui.calls.is_empty() {
                    self.serve(by);
                }
            }
            for by in 0..2 {
                self.read(by, usize::MAX);
                if self.peers[by].ui.cx.windows().is_empty() {
                    self.reopen(by);
                }
            }
            self.peers[0].ui.tick(500);
            if self.peers.iter().all(|p| p.ui.calls.is_empty()) {
                return;
            }
        }
        panic!("the windows go on forever");
    }
}

/// Whatever happens, every word ends in a message or in a draft, and both windows show that draft.
#[gpui::test]
fn no_word_is_lost_between_two_windows(cx: &mut TestAppContext) {
    for seed in 1..=12 {
        let mut world = World {
            cx: cx.new_app(),
            random: u64::wrapping_mul(seed, 0x9e37_79b9_7f4a_7c15),
            peers: [Peer::open(cx), Peer::open(cx)],
            drafts: HashMap::new(),
            accepted: HashSet::new(),
            sent: Vec::new(),
            words: Vec::new(),
            last: 0,
        };
        let story: Vec<_> = (0..80).map(|_| world.step()).collect();
        let story = format!("seed {seed}\n{}", story.join("\n"));
        world.rest();
        for by in 0..2 {
            let ui = &mut world.peers[by].ui;
            if ui.fault().is_none() {
                let place = ui.update(|p, _, _| p.place()).unwrap();
                let text = ui.text();
                assert_eq!(text, world.draft(place), "{by} shows it\n{story}");
            }
        }
        for by in 0..2 {
            // A message without an answer becomes a draft.
            world.peers[by].ui.update(|p, _, _| p.close = Close::Open);
            world.close(by);
            world.rest();
        }
        let World { drafts, sent, .. } = &world;
        for word in &world.words {
            assert!(
                drafts.values().chain(sent).any(|text| text.contains(word)),
                "{word} is lost\n{story}\nsent {sent:?}\ndrafts {drafts:?}"
            );
        }
    }
}
