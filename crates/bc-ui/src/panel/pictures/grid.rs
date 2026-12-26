mod draw;

use crate::keys;
use crate::previews::Previews;
use crate::rank;
use crate::shots::{Shot, of_album};
use crate::store::{Conversation, Store};
use crate::theme::GUTTER;
use bc_proto::{Heading, ItemId, Subagents, TurnId};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Pixels, ScrollHandle, Size, Subscription,
    Window, point, px,
};
use std::ops::Range;

/// The least width of a tile, and the height of its picture for each pixel of its width.
const TILE: f32 = 148.;
const SHAPE: f32 = 0.625;
/// Below the picture, for two lines.
const SAYS: f32 = 48.;
const HEAD: f32 = 36.;
const GAP: f32 = 12.;
/// How many it keeps decoded. More only while more are in sight.
const HELD: usize = 48;

#[derive(Clone, Copy)]
pub enum To {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

pub struct Grid {
    thread: Entity<Conversation>,
    previews: Entity<Previews>,
    /// The keyboard is somewhere in the tab.
    focus: FocusHandle,
    _drawn: [Subscription; 2],
    shots: Vec<Shot>,
    /// What began each turn that has some, and the first of them.
    turns: Vec<(Option<Heading>, usize)>,
    /// What the filter compares, once there was one.
    names: Vec<String>,
    query: String,
    /// The ones that the filter leaves.
    shown: Vec<usize>,
    lines: Vec<Line>,
    size: Size<Pixels>,
    /// Where somebody moved the mark to. Before that it is on the newest.
    cursor: Option<(ItemId, usize)>,
    scroll: ScrollHandle,
    /// It stays at the end while others come.
    following: bool,
    /// Where the last frame left it. Anything else is a person who scrolled.
    top: Pixels,
    /// The viewer has the picture of the mark.
    opened: bool,
    #[cfg(test)]
    pub drawings: usize,
}

struct Line {
    top: Pixels,
    height: Pixels,
    what: What,
}

enum What {
    /// Of `turns`.
    Turn(usize),
    /// Of `shown`.
    Tiles(Range<usize>),
}

impl Grid {
    pub fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let previews = cx.new(|cx| Previews::new(store, HELD, window, cx));
        let drawn = [
            cx.observe(&previews, |_, _, cx| cx.notify()),
            cx.on_focus_in(&focus, window, |this, _, cx| this.returned(cx)),
        ];
        Self {
            thread,
            previews,
            focus,
            _drawn: drawn,
            shots: vec![],
            turns: vec![],
            names: vec![],
            query: String::new(),
            shown: vec![],
            lines: vec![],
            size: Size::default(),
            cursor: None,
            scroll: ScrollHandle::new(),
            following: true,
            top: px(0.),
            opened: false,
            #[cfg(test)]
            drawings: 0,
        }
    }

    /// How many the filter leaves of how many.
    pub fn count(&self) -> (usize, usize) {
        (self.shown.len(), self.shots.len())
    }

    /// Nobody sees it.
    pub fn rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.previews
            .update(cx, |previews, cx| previews.forget(window, cx));
    }

    pub fn read(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.thread.read(cx).transcript() else {
            return;
        };
        let mut shots = vec![];
        let mut turns: Vec<(Option<Heading>, usize)> = vec![];
        let id = |turn: &Option<Heading>| -> Option<TurnId> { turn.as_ref().map(|turn| turn.id) };
        for album in &t.albums {
            if turns
                .last()
                .is_none_or(|(last, _)| id(last) != id(&album.turn))
            {
                turns.push((album.turn.clone(), shots.len()));
            }
            shots.extend(of_album(album, &t.subagents));
        }
        self.rearrange(cx, |this| {
            (this.shots, this.turns) = (shots, turns);
            this.names.clear();
        });
    }

    /// Subagents can get another title.
    pub fn name(&mut self, news: &Subagents, cx: &mut Context<Self>) {
        let mut renamed = false;
        for new in &news.changed {
            let places = self.shots.iter_mut().filter_map(|shot| shot.place.as_mut());
            for (id, title) in places.filter_map(|place| place.subagent.as_mut()) {
                if *id == new.id && title.as_ref() != new.title {
                    *title = new.title.clone().into();
                    renamed = true;
                }
            }
        }
        if renamed {
            self.rearrange(cx, |this| this.names.clear());
        }
    }

    pub fn filter(&mut self, query: &str, cx: &mut Context<Self>) {
        query.clone_into(&mut self.query);
        self.cursor = None;
        self.following = true;
        self.rearrange(cx, |_| {});
    }

    fn resize(&mut self, size: Size<Pixels>, cx: &mut Context<Self>) {
        self.rearrange(cx, |this| this.size = size);
    }

    /// The tile at the top stays there.
    fn rearrange(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self)) {
        let first = self.lines.iter().find_map(|line| match &line.what {
            What::Tiles(tiles) if line.top + line.height > self.top => {
                Some((self.id(tiles.start)?, self.top - line.top))
            }
            _ => None,
        });
        change(self);
        self.arrange();
        if let Some((id, inside)) = first
            && !self.following
            && let Some(line) = self.find(id).and_then(|n| self.line(n))
        {
            self.scroll_to(self.lines[line].top + inside);
        }
        cx.notify();
    }

    fn arrange(&mut self) {
        let all = 0..self.shots.len();
        self.shown = if self.query.is_empty() {
            all.collect()
        } else {
            if self.names.is_empty() {
                self.names = self.shots.iter().map(name).collect();
            }
            let query = rank::fold(&self.query);
            let words: Vec<_> = query.split_whitespace().collect();
            all.filter(|i| rank::has_words(&words, &self.names[*i]))
                .collect()
        };
        self.lines.clear();
        let mut top = px(0.);
        let mut push = |what, height| {
            self.lines.push(Line { top, height, what });
            top += height;
        };
        let columns = columns(self.size.width);
        let row = tile(self.size.width) * SHAPE + px(SAYS);
        for (n, (_, first)) in self.turns.iter().enumerate() {
            let end = self
                .turns
                .get(n + 1)
                .map_or(self.shots.len(), |turn| turn.1);
            let from = self.shown.partition_point(|i| i < first);
            let to = self.shown.partition_point(|i| *i < end);
            if from == to {
                continue;
            }
            push(What::Turn(n), px(HEAD));
            for start in (from..to).step_by(columns) {
                push(What::Tiles(start..to.min(start + columns)), row);
            }
        }
    }

    fn id(&self, shown: usize) -> Option<(ItemId, usize)> {
        let place = self.shots.get(*self.shown.get(shown)?)?.place.as_ref()?;
        Some((place.item, place.index))
    }

    /// Where it stands among the shown ones.
    fn find(&self, (item, index): (ItemId, usize)) -> Option<usize> {
        let mut shown = self.shown.iter();
        shown.position(|i| self.shots[*i].is(item, index))
    }

    fn mark(&self) -> Option<usize> {
        let marked = self.cursor.and_then(|id| self.find(id));
        marked.or(self.shown.len().checked_sub(1))
    }

    /// The line that has this tile.
    fn line(&self, shown: usize) -> Option<usize> {
        let has = |line: &Line| matches!(&line.what, What::Tiles(tiles) if tiles.contains(&shown));
        self.lines.iter().position(has)
    }

    pub fn go(&mut self, to: To, cx: &mut Context<Self>) {
        let (Some(at), Some(last)) = (self.mark(), self.shown.len().checked_sub(1)) else {
            return;
        };
        let next = match to {
            To::Left => at.saturating_sub(1),
            To::Right => (at + 1).min(last),
            To::First => 0,
            To::Last => last,
            To::Up => self.below(at, px(-1.)),
            To::Down => self.below(at, px(1.)),
            To::PageUp => self.below(at, -self.size.height),
            To::PageDown => self.below(at, self.size.height),
        };
        self.cursor = self.id(next).filter(|_| next < last);
        self.following = next == last;
        self.reveal(next);
        cx.notify();
    }

    /// The tile in the same column so far below, or above, and at least one line away.
    fn below(&self, at: usize, by: Pixels) -> usize {
        let Some(from) = self.line(at) else {
            return at;
        };
        let tiles = |line: &Line| match &line.what {
            What::Tiles(tiles) => Some(tiles.clone()),
            What::Turn(_) => None,
        };
        let column = tiles(&self.lines[from]).map_or(0, |tiles| at - tiles.start);
        let to = self.lines[from].top + by;
        let next = if by < px(0.) {
            let above = self.lines[..from]
                .iter()
                .rev()
                .filter(|l| tiles(l).is_some());
            let first = above.clone().next();
            above.take_while(|line| line.top >= to).last().or(first)
        } else {
            let below = self.lines[from + 1..].iter().filter(|l| tiles(l).is_some());
            let first = below.clone().next();
            below.take_while(|line| line.top <= to).last().or(first)
        };
        let next = next.and_then(tiles);
        next.map_or(at, |next| (next.start + column).min(next.end - 1))
    }

    /// With the message that it belongs to, when that is the line above.
    fn reveal(&mut self, shown: usize) {
        let Some(at) = self.line(shown) else {
            return;
        };
        let line = &self.lines[at];
        let above = at.checked_sub(1).map(|above| &self.lines[above]);
        let head = above.filter(|line| matches!(line.what, What::Turn(_)));
        let (start, end) = (head.unwrap_or(line).top, line.top + line.height);
        let to = self.top.max(end - self.size.height).min(start);
        self.scroll_to(to);
    }

    fn scroll_to(&mut self, top: Pixels) {
        self.top = top.min(self.end()).max(px(0.));
        self.scroll.set_offset(point(px(0.), -self.top));
    }

    fn end(&self) -> Pixels {
        let all = self.lines.last().map_or(px(0.), |l| l.top + l.height);
        (all - self.size.height).max(px(0.))
    }

    /// The one of the mark, unless it is another.
    pub fn open(&mut self, shown: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = shown.or_else(|| self.mark()).and_then(|n| self.id(n)) else {
            return;
        };
        self.cursor = Some(id);
        self.opened = true;
        cx.notify();
        window.dispatch_action(Box::new(keys::ShowPicture(id.0, id.1)), cx);
    }

    /// From the viewer, to the tile that led to it. Others may have come and pushed it away.
    fn returned(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.opened)
            && let Some(at) = self.cursor.and_then(|id| self.find(id))
        {
            let before = self.top;
            self.reveal(at);
            self.following &= self.top == before;
            cx.notify();
        }
    }
}

/// The words that find it: the name of its file, what the call was and of which tool, and whose it is.
fn name(shot: &Shot) -> String {
    let place = shot.place.as_ref();
    let call = place
        .and_then(|place| place.call.as_deref())
        .unwrap_or("you");
    let tool = place.and_then(|place| place.tool.as_deref());
    let tool = tool.unwrap_or_default();
    let whose = place.and_then(|place| place.subagent.as_ref());
    let whose = whose.map_or("", |(_, title)| title.as_ref());
    rank::fold(&format!("{} {tool} {call} {whose}", shot.name()))
}

fn room(width: Pixels) -> Pixels {
    (width - px(GAP + GUTTER)).max(px(TILE))
}

fn columns(width: Pixels) -> usize {
    ((room(width) + px(GAP)) / px(TILE + GAP)) as usize
}

fn tile(width: Pixels) -> Pixels {
    let columns = columns(width) as f32;
    ((room(width) - px(GAP) * (columns - 1.)) / columns).floor()
}

#[cfg(test)]
impl Grid {
    pub fn previews(&self) -> &Entity<Previews> {
        &self.previews
    }

    /// The items of the shown ones, with the picture of each.
    pub fn shown(&self) -> Vec<(i64, usize)> {
        let ids = (0..self.shown.len()).filter_map(|n| self.id(n));
        ids.map(|(item, index)| (item.0, index)).collect()
    }

    pub fn marked(&self) -> Option<(i64, usize)> {
        let (item, index) = self.id(self.mark()?)?;
        Some((item.0, index))
    }

    pub fn place(&self) -> (Pixels, Pixels) {
        (self.top, self.end())
    }
}
