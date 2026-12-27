use super::*;
use std::collections::BTreeMap;

/// A window with several transcripts open. Every push goes into the one that it is about.
struct Reader {
    window: Window,
    open: BTreeMap<ThreadId, Transcript>,
}

impl Reader {
    fn new(window: Window) -> Self {
        let open = BTreeMap::new();
        let mut reader = Self { window, open };
        reader.open(T);
        reader
    }
    fn of(&mut self, thread: ThreadId) -> &mut Transcript {
        self.open.get_mut(&thread).unwrap()
    }
    fn receive(&mut self) -> Option<Reply> {
        match self.window.message() {
            ServerMsg::Change(change) => self.of(change.thread).apply(change),
            ServerMsg::Append(append) => self.of(append.thread).append(&append).unwrap(),
            ServerMsg::Subagents(news) => {
                let t = self.of(news.thread);
                news.apply(&mut t.subagents);
            }
            ServerMsg::Reply { result, .. } => return Some(result.unwrap()),
            _ => {}
        }
        None
    }
    fn call(&mut self, call: Call) -> Reply {
        self.window.request(call);
        loop {
            if let Some(reply) = self.receive() {
                return reply;
            }
        }
    }
    fn open(&mut self, thread: ThreadId) {
        let Reply::Opened(t) = self.call(Call::Open { thread }) else {
            panic!()
        };
        self.open.insert(thread, t);
    }
    fn wait(&mut self, ready: impl Fn(&Transcript) -> bool) {
        while !ready(&self.open[&T]) {
            self.receive();
        }
    }
    fn list(&self) -> Vec<(&str, &str, Status, u32, &str)> {
        let all = self.open[&T].subagents.iter();
        all.map(|s| (&*s.title, &*s.sort, s.status, s.calls, &*s.line))
            .collect()
    }
}

fn words(t: &Transcript) -> Vec<&str> {
    let items = t.page.items.iter();
    items
        .map(|i| match &i.content {
            Content::User(prompt) => prompt.text.as_str(),
            Content::Text(text) => text,
            Content::Tool(tool) => &tool.label,
            other => panic!("{other:?}"),
        })
        .collect()
}

/// Two subagents in the background, and one that the first of them started. Claude waits for the next message.
fn three_at_work() -> (Home, Reader, [ThreadId; 3]) {
    let (home, w) = start("subagents_waiting");
    let mut w = Reader::new(w);
    w.wait(|t| t.subagents.iter().any(|s| s.line == "Say deep"));
    assert_eq!(
        w.list(),
        [
            (
                "Outer look",
                "general-purpose · Opus 5.6",
                Status::Running,
                1,
                "Agent: Inner look"
            ),
            (
                "Other look",
                "Explore · Opus 5.6",
                Status::Running,
                1,
                "Say other"
            ),
            (
                "Inner look",
                "general-purpose · Opus 5.6",
                Status::Running,
                1,
                "Say deep"
            ),
        ]
    );
    let t = &w.open[&T];
    assert_eq!(outcome(t), &Outcome::Completed);
    // As many as in the list, which the phone does not have.
    assert_eq!(
        t.live.background,
        ["Outer look", "Other look", "Inner look"]
    );
    let [outer, other, inner] = &t.subagents[..] else {
        panic!()
    };
    assert_eq!((outer.parent, other.parent), (None, None));
    assert_eq!(inner.parent, Some(outer.id));
    let ids = [outer.thread(), other.thread(), inner.thread()];
    (home, w, ids)
}

#[test]
fn subagents_are_listed_and_open_live_and_after_a_restart() {
    let (mut home, mut w, [outer, other, inner]) = three_at_work();
    w.open(outer);
    w.open(inner);
    let asked = ["go GRANDCHILD", "Deep look.", "Say deep"];
    assert_eq!(words(&w.open[&inner]), asked);
    assert_eq!(w.open[&inner].page.turns[0].end, None);
    assert_eq!(w.open[&inner].live.activity, Activity::Working);

    assert_eq!(w.call(send(2, 1)), Reply::Done);
    // The list comes once for each batch, after what happened in the thread.
    w.wait(|t| {
        t.page.turns.len() == 4
            && t.page.turns[3].end.is_some()
            && t.subagents.iter().all(|s| s.ended.is_some())
    });
    assert_eq!(
        w.list().iter().map(|s| (s.2, s.4)).collect::<Vec<_>>(),
        [
            (Status::Done, "CHILD REPORT"),
            (Status::Done, "OTHER REPORT"),
            (Status::Done, "GRAND REPORT")
        ]
    );
    assert_eq!(words(&w.open[&inner])[3..], ["GRAND REPORT"]);
    assert_eq!(outcome(&w.open[&inner]), &Outcome::Completed);
    let said = "I start one of my own.";
    assert_eq!(
        words(&w.open[&outer]),
        ["OUTER prompt", said, "Agent: Inner look", "CHILD REPORT"]
    );
    w.open(other);

    let mut fresh = home.window();
    for (id, t) in &w.open {
        assert_eq!(&fresh.open(*id), t);
    }
    home.stop(true);
    let mut fresh = launch(&mut home);
    for (id, t) in &w.open {
        assert_eq!(&fresh.open(*id), t);
    }
    home.stop(true);
}

#[test]
fn no_subagent_runs_after_the_daemon_was_killed() {
    let (mut home, w, ids) = three_at_work();
    let before = w.open[&T].subagents.clone();
    home.kill();
    let mut w = Reader::new(launch(&mut home));
    for (was, is) in before.iter().zip(&w.open[&T].subagents) {
        assert!(is.ended.is_some());
        let stopped = Subagent {
            status: Status::Stopped,
            ended: is.ended,
            ..was.clone()
        };
        assert_eq!(*is, stopped);
    }
    for id in ids {
        w.open(id);
        let t = &w.open[&id];
        assert_eq!(outcome(t), &Outcome::Stopped);
        assert_eq!(t.page.items.last().unwrap().status, Status::Stopped);
        assert_eq!(t.live, Live::default());
    }
    assert_eq!(w.open.len(), 4);
    home.stop(true);
}
