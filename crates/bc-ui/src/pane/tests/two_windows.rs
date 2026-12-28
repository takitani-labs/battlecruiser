use super::sending::{disconnect, reconnect};
use super::*;
use crate::previews::tests::{photo, png};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_proto::{Draft, PictureId, Prompt, RequestId};
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, HashSet};

const PLACES: [Showing; 3] = [Showing::Thread(ONE), Showing::Thread(TWO), NEW];

struct Peer {
    ui: Ui<'static>,
    up: bool,
    /// What the daemon said and this window did not read yet.
    unread: Vec<Event>,
    /// Answers about pictures come when they like.
    late: Vec<Event>,
}

impl Peer {
    fn open(cx: &TestAppContext) -> Self {
        let mut shell = shell();
        shell.projects[0].config = Some(config(1));
        let mut ui = Ui::new(Box::leak(Box::new(cx.new_app())), shell);
        ui.show(PLACES[0]);
        Self {
            ui,
            up: true,
            unread: Vec::new(),
            late: Vec::new(),
        }
    }
}

#[derive(Debug)]
enum What {
    Word(String),
    Picture(PictureId),
}

impl What {
    fn times(&self, prompt: &Prompt) -> usize {
        match self {
            Self::Word(word) => prompt.text.matches(word).count(),
            Self::Picture(id) => prompt.pictures.iter().filter(|p| p.id == *id).count(),
        }
    }
}

/// Something that the person wrote or pasted somewhere.
struct Thing {
    what: What,
    place: Place,
    removed: bool,
}

/// One daemon, two windows, and a person who works in both.
struct World {
    cx: TestAppContext,
    random: u64,
    peers: [Peer; 2],
    drafts: HashMap<Place, Draft>,
    accepted: HashSet<RequestId>,
    sent: Vec<(Place, Prompt)>,
    things: Vec<Thing>,
    /// Where the person wants the new thread, since they wrote what is in its draft.
    chosen: Option<bool>,
    /// The only window that is used, until all is at rest and the other one takes over.
    single: Option<usize>,
}

impl World {
    fn pick(&mut self, n: usize) -> usize {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random >> 32) as usize % n
    }

    /// Replaces the draft that the window knew.
    fn replace(&mut self, by: usize, place: Place, was: &Prompt, prompt: &Draft) -> bool {
        let now = self.drafts.entry(place).or_default();
        let known = now.prompt == *was;
        if known && now != prompt {
            *now = prompt.clone();
            let other = &mut self.peers[1 - by];
            if other.up {
                let prompt = prompt.clone();
                let news = ServerMsg::Draft { place, prompt };
                other.unread.push(Event::Message(Box::new(news)));
            }
        }
        known
    }

    fn draft(&self, place: Place) -> Draft {
        self.drafts.get(&place).cloned().unwrap_or_default()
    }

    fn accept(&mut self, by: usize, request: RequestId, place: Place, was: &Prompt, new: Prompt) {
        if self.accepted.insert(request) {
            self.replace(by, place, was, &Draft::default());
            self.sent.push((place, new));
        }
    }

    fn serve(&mut self, by: usize) {
        if self.peers[by].ui.calls.is_empty() {
            return;
        }
        let (id, call) = crate::store::any_call(&self.peers[by].ui.calls);
        let refused = self.pick(4) == 0;
        let result = match call {
            Call::KeepPicture {
                data,
                width,
                height,
                ..
            } => {
                let data = BASE64_STANDARD.decode(data).unwrap();
                let picture = bc_proto::Picture {
                    id: PictureId(Sha256::digest(&data).into()),
                    width,
                    height,
                    bytes: data.len() as u64,
                };
                let result = Ok(Reply::Picture(picture));
                let reply = Box::new(ServerMsg::Reply { id, result });
                return self.peers[by].late.push(Event::Message(reply));
            }
            Call::Picture { small: true, .. } => Ok(Reply::Data(BASE64_STANDARD.encode(png(0)))),
            Call::Open { .. } => Ok(Reply::Opened(Default::default())),
            Call::QuickReplies { .. } => Ok(Reply::QuickReplies(vec![])),
            Call::InRepository { .. } => Ok(Reply::InRepository(true)),
            Call::Draft { place } => Ok(Reply::Draft(self.draft(place))),
            Call::SaveDraft { place, was, prompt } => {
                let saved = self.replace(by, place, &was, &prompt);
                Ok(match saved {
                    true => Reply::Done,
                    false => Reply::Draft(self.draft(place)),
                })
            }
            Call::Send { .. } | Call::Start { .. } if refused => Err(CallError {
                code: ErrorCode::Stopping,
                message: String::new(),
            }),
            Call::Send {
                request,
                thread,
                was,
                prompt,
                ..
            } => {
                self.accept(by, request, Place::Thread(thread), &was, prompt);
                Ok(Reply::Done)
            }
            Call::Start {
                request,
                project,
                was,
                prompt,
                worktree,
                ..
            } => {
                let place = Place::NewIn(project);
                let shown = self.peers[by]
                    .ui
                    .update(|p, _, cx| p.local[&place].in_worktree(p.store.read(cx)));
                assert_eq!(shown == Some(true), worktree);
                if self.single.is_some() {
                    assert_eq!(self.chosen.unwrap_or(worktree), worktree);
                }
                self.chosen = None;
                self.accept(by, request, place, &was, prompt);
                Ok(Reply::Thread(TWO))
            }
            _ => Ok(Reply::Done),
        };
        let reply = Box::new(ServerMsg::Reply { id, result });
        self.peers[by].unread.push(Event::Message(reply));
    }

    fn read(&mut self, by: usize, count: usize) {
        let late = self.peers[by].late.len();
        if late > 0 && (count == usize::MAX || self.pick(2) == 0) {
            let at = self.pick(late);
            let peer = &mut self.peers[by];
            peer.unread.push(peer.late.swap_remove(at));
        }
        let Peer { ui, unread, .. } = &mut self.peers[by];
        let batch = unread.drain(..count.min(unread.len())).collect();
        ui.store.update(ui.cx, |s, cx| s.receive(batch, cx));
        ui.cx.run_until_parked();
    }

    fn cut(&mut self, by: usize) {
        let peer = &mut self.peers[by];
        if std::mem::replace(&mut peer.up, false) {
            peer.unread.clear();
            peer.late.clear();
            while peer.ui.calls.try_recv().is_ok() {}
            disconnect(&mut peer.ui);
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

    /// A new word, a new picture, or both.
    fn new_thing(&mut self, place: Place, kind: usize) -> (String, Option<u8>) {
        let mut add = |what| {
            self.things.push(Thing {
                what,
                place,
                removed: false,
            });
            self.things.len()
        };
        let mut word = String::new();
        if kind != 1 {
            let n = add(What::Word(String::new()));
            word = format!("w{n}. ");
            self.things[n - 1].what = What::Word(word.clone());
        }
        let picture = (kind != 0).then(|| {
            let n = self.things.len() as u8;
            let what = What::Picture(photo(n).id);
            self.things.push(Thing {
                what,
                place,
                removed: false,
            });
            n
        });
        (word, picture)
    }

    fn remove(&mut self, prompt: &Prompt, place: Place) {
        if place == NEW.place() {
            self.chosen = None;
        }
        for thing in &mut self.things {
            if thing.place == place && thing.what.times(prompt) > 0 {
                thing.removed = true;
            }
        }
    }

    fn step(&mut self) -> String {
        let used = self.single;
        let any = self.pick(2);
        let by = used.unwrap_or(any);
        let kind = self.pick(36);
        let there = PLACES[self.pick(3)];
        let ui = &mut self.peers[by].ui;
        // The person looks where the keyboard is.
        ui.update(|p, w, cx| p.focus_composer(w, cx));
        let here = ui.update(|p, _, _| p.place()).unwrap();
        let open = !ui.sending();
        let did = match kind {
            0..=4 if open => {
                let (word, _) = self.new_thing(here, 0);
                self.peers[by].ui.cx.simulate_input(&word);
                format!("types {word}")
            }
            5..=8 if open => {
                let (_, picture) = self.new_thing(here, 1);
                let n = picture.unwrap();
                self.peers[by].ui.paste_picture(n, "ctrl-v");
                format!("pastes {n}")
            }
            9 => {
                let kind = self.pick(3);
                let (text, picture) = self.new_thing(there.place(), kind);
                let pictures = picture.map(photo).into_iter().collect();
                let back = Prompt { text, pictures };
                let ui = &mut self.peers[by].ui;
                ui.update(|p, w, cx| p.return_prompt(there.place(), &back, w, cx));
                format!("gets {:?} {picture:?} back in {there:?}", back.text)
            }
            10 if open && !ui.text().is_empty() => {
                let text = ui.text();
                ui.keys("ctrl-a backspace");
                self.remove(&text.as_str().into(), here);
                format!("deletes {text:?}")
            }
            11..=12 if open => {
                let last = ui.tiles().last().copied().flatten();
                let Some(picture) = last else {
                    return String::new();
                };
                ui.keys("ctrl-home up delete escape ctrl-end");
                let prompt = Prompt {
                    text: String::new(),
                    pictures: vec![picture],
                };
                self.remove(&prompt, here);
                format!("removes the picture {}", picture.id)
            }
            13..=15 => {
                ui.keys("enter");
                format!("presses Enter in {here:?}")
            }
            16 => {
                ui.show(there);
                format!("goes to {there:?}")
            }
            17..=18 => {
                ui.tick(500);
                "pauses".into()
            }
            19..=23 => {
                self.serve(any);
                format!("lets the daemon answer {any}")
            }
            24..=27 => {
                let count = 1 + self.pick(3);
                self.read(any, count);
                format!("lets {any} read {count}")
            }
            31..=33 if open && here == NEW.place() && !ui.text().is_empty() => {
                ui.keys("ctrl-shift-w");
                let place =
                    ui.update(|p, _, cx| p.current().unwrap().in_worktree(p.store.read(cx)));
                self.chosen = place.or(self.chosen);
                format!("chooses {place:?}")
            }
            28 if used.is_some() => {
                self.rest();
                self.single = Some(1 - by);
                "is left alone".into()
            }
            _ if used.is_some() => return String::new(),
            28 => {
                self.cut(by);
                "is cut off".into()
            }
            29 => {
                self.cut(by);
                self.cut(1 - by);
                "sees the daemon end".into()
            }
            30 => {
                let closed = self.close(by);
                format!("closes: {closed}")
            }
            _ => {
                self.connect(by);
                "connects".into()
            }
        };
        self.reopen_closed();
        format!("{by} {did}")
    }

    /// Those that waited for an answer before they closed.
    fn reopen_closed(&mut self) {
        for by in 0..2 {
            if self.peers[by].ui.cx.windows().is_empty() {
                self.reopen(by);
            }
        }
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
            }
            self.reopen_closed();
            for peer in &mut self.peers {
                peer.ui.tick(500);
            }
            self.reopen_closed();
            let done = |p: &Peer| p.ui.calls.is_empty() && p.unread.is_empty() && p.late.is_empty();
            if self.peers.iter().all(done) {
                return;
            }
        }
        panic!("the windows go on forever");
    }
}

/// Whatever happens, all that was written or pasted ends in a message or in the draft of its own place, and both windows
/// show that draft.
fn both_at_once(cx: &mut TestAppContext, seeds: std::ops::Range<u64>) {
    for seed in seeds {
        simulate(cx, seed, None);
    }
}

/// With one window at a time and no accident, nothing is there twice and nothing that was removed comes back.
fn one_after_the_other(cx: &mut TestAppContext, seeds: std::ops::Range<u64>) {
    for seed in seeds {
        simulate(cx, seed, Some(0));
    }
}

#[gpui::test]
fn nothing_is_lost_between_two_windows(cx: &mut TestAppContext) {
    both_at_once(cx, 1..5);
}

#[gpui::test]
fn nothing_is_lost_between_two_other_windows(cx: &mut TestAppContext) {
    both_at_once(cx, 5..9);
}

#[gpui::test]
fn nothing_is_there_twice_in_two_windows(cx: &mut TestAppContext) {
    one_after_the_other(cx, 1..5);
}

#[gpui::test]
fn nothing_is_there_twice_in_two_other_windows(cx: &mut TestAppContext) {
    one_after_the_other(cx, 5..9);
}

fn simulate(cx: &mut TestAppContext, seed: u64, single: Option<usize>) {
    let mut world = World {
        cx: cx.new_app(),
        random: u64::wrapping_mul(seed, 0x9e37_79b9_7f4a_7c15),
        peers: [Peer::open(cx), Peer::open(cx)],
        drafts: HashMap::new(),
        accepted: HashSet::new(),
        sent: Vec::new(),
        things: Vec::new(),
        chosen: None,
        single,
    };
    let story: Vec<_> = (0..100).map(|_| world.step()).collect();
    let story = format!("seed {seed}\n{}", story.join("\n"));
    world.rest();
    for by in 0..2 {
        let ui = &mut world.peers[by].ui;
        if ui.fault().is_none() {
            let place = ui.update(|p, _, _| p.place()).unwrap();
            let draft = ui.update(|p, _, _| p.current().unwrap().draft.kept());
            assert_eq!(draft, world.draft(place), "{by} shows it\n{story}");
        }
    }
    let new = world.draft(NEW.place());
    if single.is_some() && world.chosen.is_some() && !new.prompt.is_empty() {
        assert_eq!(new.worktree, world.chosen, "{story}");
    }
    for by in 0..2 {
        // A message without an answer becomes a draft.
        world.peers[by].ui.update(|p, _, _| p.close = Close::Open);
        world.close(by);
        world.rest();
    }
    let drafts = world
        .drafts
        .iter()
        .map(|(place, draft)| (*place, &draft.prompt));
    let sent = world.sent.iter().map(|(place, prompt)| (*place, prompt));
    let prompts: Vec<_> = drafts.chain(sent).collect();
    let story = format!(
        "{story}\ndrafts {:#?}\nsent {:#?}",
        world.drafts, world.sent
    );
    for thing in &world.things {
        let what = &thing.what;
        let mut times = 0;
        for (place, prompt) in &prompts {
            let here = what.times(prompt);
            assert!(
                here == 0 || *place == thing.place,
                "{what:?} moved\n{story}"
            );
            let twice = here > 1 && matches!(what, What::Picture(_));
            assert!(!twice, "{what:?} twice in a draft\n{story}");
            times += here;
        }
        assert!(thing.removed || times > 0, "{what:?} is lost\n{story}");
        if single.is_some() {
            let expected = usize::from(!thing.removed);
            assert_eq!(times, expected, "{what:?}\n{story}");
        }
    }
}
