use crate::*;
use serde::{Deserialize, Serialize};

/// Whole turns with all their items, plus what happened between them, oldest first.
/// Work inside a subagent is not here: its call stands for it, and `Subagent::thread` opens it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    /// There are older ones.
    pub more: bool,
}

/// A thread as a client holds it. Folding every push into it gives what `Call::Open` would return, apart from how far
/// back it goes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Transcript {
    pub page: Page,
    pub live: Live,
    /// All of them, oldest first. Empty in the transcript of a subagent.
    #[serde(default)]
    pub subagents: Vec<Subagent>,
}

/// What became of a thread in one step of the daemon. Apply all of it before drawing.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Change {
    pub thread: ThreadId,
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    /// The agent gave up on these, for example to try again.
    pub removed: Vec<ItemId>,
    pub live: Option<Live>,
}

/// More text for a running `Text` or `Thinking`. The item's end repeats all of it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Append {
    pub thread: ThreadId,
    pub item: ItemId,
    /// Where `text` starts in the item, in UTF-8 bytes.
    pub at: u64,
    pub text: String,
}

/// The push does not continue what the client has. Open the thread again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfStep;

impl Transcript {
    pub fn apply(&mut self, change: Change) {
        let page = &mut self.page;
        // An old turn that is not loaded can still change: a subagent it started may finish hours later.
        let floor = page.floor();
        let loaded = |id: i64| floor.is_none_or(|floor| id >= floor);
        for turn in change.turns {
            if loaded(turn.id.0) {
                put(&mut page.turns, turn, |t| t.id);
            }
        }
        for item in change.items {
            if loaded(item.id.0) {
                put(&mut page.items, item, |i| i.id);
            }
        }
        for id in change.removed {
            if let Ok(at) = page.items.binary_search_by_key(&id, |i| i.id) {
                page.items.remove(at);
            }
        }
        if let Some(live) = change.live {
            self.live = live;
        }
    }

    pub fn append(&mut self, append: &Append) -> Result<(), OutOfStep> {
        if self.page.floor().is_some_and(|floor| append.item.0 < floor) {
            return Ok(());
        }
        let items = &mut self.page.items;
        let index = items.binary_search_by_key(&append.item, |i| i.id);
        match index.map(|i| &mut items[i].content) {
            Ok(Content::Text(text) | Content::Thinking(text)) if text.len() as u64 == append.at => {
                text.push_str(&append.text);
                Ok(())
            }
            _ => Err(OutOfStep),
        }
    }

    pub fn prepend(&mut self, older: Page) {
        self.page.turns.splice(0..0, older.turns);
        self.page.items.splice(0..0, older.items);
        self.page.more = older.more;
    }
}

impl Page {
    fn floor(&self) -> Option<i64> {
        self.more.then(|| self.oldest()).flatten()
    }

    /// What to pass as `before` in `Call::Older`.
    pub fn oldest(&self) -> Option<i64> {
        let turn = self.turns.first().map(|t| t.id.0);
        let item = self.items.first().map(|i| i.id.0);
        turn.into_iter().chain(item).min()
    }
}

pub(crate) fn put<T, K: Ord>(list: &mut Vec<T>, new: T, key: impl Fn(&T) -> K) {
    match list.binary_search_by_key(&key(&new), &key) {
        Ok(at) => list[at] = new,
        Err(at) => list.insert(at, new),
    }
}
