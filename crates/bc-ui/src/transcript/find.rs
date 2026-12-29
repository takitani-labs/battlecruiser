//! Finding words in all that a transcript has, also where it is folded or not loaded yet. What a call brought counts while
//! the call is open.

mod bar;
mod place;

use super::Transcript;
use super::rows::{Key, Kind, Row};
use super::{Finding, TranscriptEvent, draw};
use crate::rank::Needle;
use crate::store::ConversationEvent;
use bc_proto::ItemId;
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, ListOffset, Subscription, Task, Window,
    px,
};
use gpui_component::input::{InputEvent, InputState, SelectAll};
pub(super) use place::Place;
use place::Spot;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Bound, Range};
use std::time::{Duration, Instant};

/// The window can draw after each.
const MOMENT: Duration = Duration::from_millis(4);
/// What the bar needs above the conversation, and the button to the end below it.
pub(super) const ABOVE: f32 = 56.;
const BELOW: f32 = 40.;

pub(super) struct Find {
    field: Entity<InputState>,
    /// Until the field has the keyboard for the first time.
    select: Option<Subscription>,
    /// The composer gets the keyboard afterwards.
    leaves: bool,
    needle: Option<Needle>,
    /// How many matches there are, without those places that have none.
    found: BTreeMap<Place, usize>,
    /// What was not looked through yet, or changed since.
    left: BTreeSet<Place>,
    /// Everything was looked through once.
    whole: bool,
    /// The first match from here on comes into sight as soon as it is known.
    from: Option<Spot>,
    here: Option<Here>,
    /// How many frames can still move the match where the person is well into sight.
    tries: u8,
    work: Option<Task<()>>,
    _typed: Subscription,
}

/// The match where the person is.
struct Here {
    place: Place,
    n: usize,
    hit: Hit,
}

/// A long line has several rows, and a match can begin in one and end in the next.
struct Hit {
    spot: Spot,
    pieces: Vec<(Key, Range<usize>)>,
}

/// What to mark in a row.
#[derive(Default)]
pub(super) struct Marks {
    pub all: Vec<Range<usize>>,
    pub here: Range<usize>,
}

/// What a row says, as far as it can be marked there.
pub(super) fn words(row: &Row) -> Cow<'_, str> {
    match &row.kind {
        Kind::Call {
            inside: Some(s), ..
        } => Cow::Borrowed(&s.title),
        Kind::Call { tool, .. } => {
            let [label, detail] = draw::line(tool);
            Cow::Owned(format!("{label} {detail}"))
        }
        // They belong to no item, so nothing counts them.
        _ if matches!(
            row.key,
            Key::Agent(_) | Key::Work(_) | Key::Notice(ItemId(0), _)
        ) =>
        {
            Cow::Borrowed("")
        }
        _ => Cow::Borrowed(row.text()),
    }
}

/// Calls `each` with every match: the first row of its line, and where in the line it is.
fn matches(needle: &Needle, rows: &[Row], mut each: impl FnMut(usize, Range<usize>)) {
    let mut first = 0;
    while let Some(row) = rows.get(first) {
        let below = &rows[first + 1..];
        let next = first + 1 + below.iter().take_while(|row| row.continued()).count();
        let line = match next - first {
            1 => words(row),
            _ => (rows[first..next].iter().map(words))
                .collect::<String>()
                .into(),
        };
        for range in needle.find(&line) {
            each(first, range);
        }
        first = next;
    }
}

impl Hit {
    fn new(place: Place, rows: &[Row], first: usize, range: Range<usize>) -> Self {
        let mut spot = Spot(place, first, 0);
        let mut pieces = vec![];
        let mut before = 0;
        for (i, row) in rows.iter().enumerate().skip(first) {
            let len = words(row).len();
            let start = range.start.saturating_sub(before);
            let end = range.end.saturating_sub(before).min(len);
            if start < end {
                if pieces.is_empty() {
                    spot = Spot(place, i, start);
                }
                pieces.push((row.key, start..end));
            }
            before += len;
            if range.end <= before {
                break;
            }
        }
        Self { spot, pieces }
    }
}

impl Find {
    #[cfg(test)]
    pub fn is_done(&self) -> bool {
        self.whole && self.left.is_empty() && self.work.is_none()
    }

    fn total(&self) -> usize {
        self.found.values().sum()
    }

    /// Which one of all of them the person is at, from 1.
    fn number(&self) -> Option<usize> {
        let here = self.here.as_ref()?;
        let before: usize = self.found.range(..here.place).map(|(_, n)| n).sum();
        Some(before + here.n + 1)
    }

    /// The first one after this place, or the first of all.
    fn after(&self, place: Place) -> Option<(Place, usize)> {
        let mut after = (self.found).range((Bound::Excluded(place), Bound::Unbounded));
        let next = after.next().or_else(|| self.found.first_key_value());
        next.map(|(place, _)| (*place, 0))
    }

    /// The last one before it, or the last of all.
    fn before(&self, place: Place) -> Option<(Place, usize)> {
        let before = self.found.range(..place).next_back();
        let next = before.or_else(|| self.found.last_key_value());
        next.map(|(place, n)| (*place, n.saturating_sub(1)))
    }
}

impl Transcript {
    /// Opens the bar, or goes back to it.
    pub fn is_finding(&self) -> bool {
        self.find.is_some()
    }

    pub fn find(&mut self, leaves: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let last = self.sought.clone();
            let needle = Needle::new(&last);
            let field = cx.new(|cx| {
                let field = InputState::new(window, cx).placeholder("Find");
                field.default_value(last)
            });
            let typed = cx.subscribe(&field, |this, field, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.seek_words(&field.read(cx).value(), cx);
                }
            });
            self.find = Some(Find {
                field,
                select: None,
                leaves,
                needle,
                found: BTreeMap::new(),
                left: BTreeSet::new(),
                whole: false,
                from: None,
                here: None,
                tries: 0,
                work: None,
                _typed: typed,
            });
            self.make_room();
            self.look_through_all(cx);
            cx.emit(Finding);
        }
        let Some(find) = &mut self.find else {
            return;
        };
        let focus = find.field.focus_handle(cx);
        if focus.is_focused(window) {
            window.dispatch_action(Box::new(SelectAll), cx);
        } else {
            // What was looked for last is there, and typing replaces it.
            find.select = Some(cx.on_focus(&focus, window, |this, window, cx| {
                if let Some(find) = &mut this.find {
                    find.select = None;
                }
                window.dispatch_action(Box::new(SelectAll), cx);
            }));
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Whether there was a bar to close.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let inside = self.focus.contains_focused(window, cx) && !self.focus.is_focused(window);
        let Some(leaves) = self.forget_find(cx) else {
            return false;
        };
        if inside && leaves {
            cx.emit(TranscriptEvent::Leave);
        } else if inside {
            self.focus(window, cx);
        }
        cx.emit(Finding);
        cx.notify();
        true
    }

    pub(super) fn forget_find(&mut self, cx: &App) -> Option<bool> {
        let find = self.find.take()?;
        self.sought = find.field.read(cx).value();
        self.make_room();
        Some(find.leaves)
    }

    /// Only the first row has the bar over it for good, so it stands lower.
    fn make_room(&self) {
        if !self.rows.is_empty() {
            self.list.remeasure_items(0..1);
        }
    }

    fn seek_words(&mut self, typed: &str, cx: &mut Context<Self>) {
        let needle = Needle::new(typed);
        let from = self.begin_from(cx);
        if let Some(find) = self.find.as_mut().filter(|find| find.needle != needle) {
            find.needle = needle;
            find.here = None;
            find.from = Some(from);
            self.look_through_all(cx);
            cx.notify();
        }
    }

    fn look_through_all(&mut self, cx: &mut Context<Self>) {
        let all = match self.loaded(cx) {
            Some(page) => Place::all(page).collect(),
            None => BTreeSet::new(),
        };
        if let Some(find) = &mut self.find {
            find.found.clear();
            find.whole = false;
            find.work = None;
            find.left = match find.needle {
                Some(_) => all,
                None => BTreeSet::new(),
            };
            self.look(cx);
        }
    }

    /// After the conversation changed.
    pub(super) fn look_again(&mut self, event: &ConversationEvent, cx: &mut Context<Self>) {
        if self.find.is_none() {
            return;
        }
        let mut changed: Vec<Place> = vec![];
        match event {
            ConversationEvent::Reset => return self.look_through_all(cx),
            // `apply_tail` tells of a text once it is laid out.
            ConversationEvent::Appended(_)
            | ConversationEvent::Albums
            | ConversationEvent::Unsent(_) => {}
            ConversationEvent::Subagents(news) => {
                changed.extend(news.changed.iter().map(|s| Place::from(s.id)));
                changed.extend(news.removed.iter().map(|id| Place::from(*id)));
            }
            ConversationEvent::Changed(change) => {
                changed.extend(change.removed.iter().map(|id| Place::from(*id)));
                changed.extend(change.items.iter().map(|item| Place::from(item.id)));
                changed.extend(change.live.is_some().then_some(Place::WAITING));
                for turn in &change.turns {
                    // Its last item can be another one now.
                    let found = self.find.iter().flat_map(|find| find.found.keys());
                    changed.extend(found.filter(|place| place.ends(turn.id)));
                    changed.extend(self.loaded(cx).and_then(|page| Place::end(page, turn.id)));
                }
            }
            ConversationEvent::Prepended { turns, items } => {
                if let Some(page) = self.loaded(cx) {
                    changed.extend(page.items.iter().take(*items).map(|i| Place::from(i.id)));
                    let turns = page.turns.iter().take(*turns);
                    changed.extend(turns.filter_map(|turn| Place::end(page, turn.id)));
                }
            }
        }
        self.look_at(changed);
    }

    /// After the next frame.
    pub(super) fn look_at(&mut self, places: impl IntoIterator<Item = Place>) {
        if let Some(find) = self.find.as_mut().filter(|find| find.needle.is_some()) {
            find.left.extend(places);
        }
    }

    /// Looks through what is left, for a moment at a time.
    pub(super) fn look(&mut self, cx: &mut Context<Self>) {
        let busy = |find: &Find| find.work.is_some() || find.needle.is_none();
        if self.find.as_ref().is_none_or(busy) || self.returning || self.look_for_a_moment(cx) {
            return;
        }
        let work = cx.spawn(async move |this, cx| {
            loop {
                smol::future::yield_now().await;
                match this.update(cx, |this, cx| this.look_for_a_moment(cx)) {
                    Ok(false) => {}
                    Ok(true) | Err(_) => break,
                }
            }
            let _ = this.update(cx, |this, _| {
                if let Some(find) = &mut this.find {
                    find.work = None;
                }
            });
        });
        if let Some(find) = &mut self.find {
            find.work = Some(work);
        }
    }

    /// Whether that was all there is at the moment.
    fn look_for_a_moment(&mut self, cx: &mut Context<Self>) -> bool {
        let began = Instant::now();
        let mut news = false;
        // The end of a conversation is where people are.
        while let Some(place) = self.find.as_mut().and_then(|find| find.left.pop_last()) {
            let rows = self.rows_of(place, cx);
            let Some(find) = &mut self.find else {
                return true;
            };
            let mut n = 0;
            if let Some(needle) = &find.needle {
                matches(needle, &rows, |_, _| n += 1);
            }
            news |= match n {
                0 => find.found.remove(&place).is_some(),
                n => find.found.insert(place, n) != Some(n),
            };
            if let Some(here) = find.here.take_if(|here| here.place == place) {
                let hit = self.hits(place, cx).into_iter().nth(here.n);
                if let Some(find) = &mut self.find {
                    find.here = hit.map(|hit| Here { hit, ..here });
                    news = true;
                }
            }
            if began.elapsed() > MOMENT {
                cx.notify();
                return false;
            }
        }
        let Some(open) = self.conversation().cloned() else {
            return true;
        };
        let read = open.read(cx);
        let more = read.transcript().is_none_or(|t| t.page.more.is_some());
        let more = more && read.missing().is_none();
        if more {
            open.update(cx, |open, cx| open.load_older(cx));
        }
        if let Some(find) = &mut self.find {
            if !more && !find.whole {
                find.whole = true;
                news = true;
            }
            find.here
                .take_if(|here| !find.found.contains_key(&here.place));
        }
        self.pick(cx);
        if news {
            cx.notify();
        }
        true
    }

    fn hits(&self, place: Place, cx: &App) -> Vec<Hit> {
        let rows = self.rows_of(place, cx);
        let mut hits = vec![];
        if let Some(needle) = self.find.as_ref().and_then(|find| find.needle.as_ref()) {
            // The row where the last match began, and where in its line that row begins.
            let (mut at, mut before) = (0, 0);
            matches(needle, &rows, |first, range| {
                if at < first {
                    (at, before) = (first, 0);
                }
                while let Some(row) = rows.get(at)
                    && let end = before + words(row).len()
                    && end <= range.start
                {
                    (at, before) = (at + 1, end);
                }
                let range = range.start - before..range.end - before;
                hits.push(Hit::new(place, &rows, at, range));
            });
        }
        hits
    }

    /// The match where the person is while it is in sight, and otherwise the top of the view.
    fn begin_from(&self, cx: &App) -> Spot {
        let here = self.find.as_ref().and_then(|find| find.here.as_ref());
        let seen = |here: &&Here| {
            let first = here.hit.pieces.first().map(|(key, _)| *key);
            self.visible().any(|(row, _)| Some(row.key) == first)
        };
        if let Some(here) = here.filter(seen) {
            return here.hit.spot;
        }
        let mut visible = self.visible();
        let top = visible.find_map(|(row, _)| Some((self.place_of(row.key, cx)?, row.key)));
        let Some((place, key)) = top else {
            return Spot(Place::WAITING, 0, 0);
        };
        let rows = self.rows_of(place, cx);
        let row = rows.iter().position(|row| row.key == key);
        Spot(place, row.unwrap_or(0), 0)
    }

    /// When a match is wanted: the first from there on, else the last before it.
    fn pick(&mut self, cx: &mut Context<Self>) {
        let Some(from) = self.find.as_ref().and_then(|find| find.from) else {
            return;
        };
        let hits = self.hits(from.0, cx);
        let n = hits.iter().position(|hit| hit.spot >= from);
        let Some(find) = &self.find else {
            return;
        };
        let next = match n {
            Some(n) => Some((from.0, n)),
            None => {
                let after = find.after(from.0).filter(|(place, _)| *place > from.0);
                after.or_else(|| find.before(Place::WAITING))
            }
        };
        if let Some((place, n)) = next {
            self.go_to(place, n, cx);
        }
    }

    /// To the next match, or to the one before it.
    pub(super) fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let from = self.begin_from(cx);
        let Some(find) = &mut self.find else {
            return;
        };
        let Some(here) = &find.here else {
            find.from = Some(from);
            return self.pick(cx);
        };
        let (place, n) = (here.place, here.n);
        let next = match down {
            true if find.found.get(&place).is_some_and(|all| n + 1 < *all) => Some((place, n + 1)),
            true => find.after(place),
            false if n > 0 => Some((place, n - 1)),
            false => find.before(place),
        };
        if let Some((place, n)) = next {
            self.go_to(place, n, cx);
        }
    }

    fn go_to(&mut self, place: Place, n: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.hits(place, cx).into_iter().nth(n) else {
            return;
        };
        let Some((key, range)) = hit.pieces.first().cloned() else {
            return;
        };
        if self.index(key).is_none() {
            self.unfold_to(key, cx);
        }
        self.seeking = None;
        if let Some(ix) = self.index(key) {
            if let Some((block, x)) = draw::aside(&self.rows[ix], range.start) {
                self.scroll_aside(block, x, cx);
            }
            if !self.visible().any(|(row, _)| row.key == key) {
                self.list.scroll_to(ListOffset {
                    item_ix: ix,
                    offset_in_item: px(0.),
                });
            }
            self.cursor = self.rows[ix].actionable().then_some(key);
        }
        if let Some(find) = &mut self.find {
            find.from = None;
            find.here = Some(Here { place, n, hit });
            find.tries = 3;
        }
        cx.notify();
    }

    fn unfold_to(&mut self, key: Key, cx: &mut Context<Self>) {
        let fold = match key {
            Key::Message(id, _) => Some(Key::Message(id, 0)),
            Key::Pending(id, _) => Some(Key::Pending(id, 0)),
            Key::Answer(id, _) => Some(Key::Thinking(id)),
            _ => None,
        };
        self.model.open.extend(fold);
        let open = self.conversation().cloned();
        let page = open.as_ref().and_then(|open| open.read(cx).transcript());
        if let Some(page) = page.map(|t| &t.page)
            && let Some(id) = key.item()
            && let Some(item) = super::update::item(page, id)
        {
            self.model.unfold_around(page, item);
        }
        self.rebuild(cx);
    }

    /// In a block with lines that are longer than there is room.
    fn scroll_aside(&mut self, block: Key, x: gpui::Pixels, cx: &App) {
        let room = self.list.viewport_bounds().size.width;
        let room = room.min(px(crate::theme::column(cx))) - px(96.);
        let offset = self.horizontal.get(&block).copied().unwrap_or_default();
        if x < offset || x > offset + room * 0.8 {
            let offset = (x - room * 0.4).max(px(0.));
            self.horizontal.insert(block, offset);
        }
    }

    /// The height of a row is known only once it was drawn.
    pub(super) fn bring_into_sight(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut().filter(|find| find.tries > 0) else {
            return;
        };
        find.tries -= 1;
        let here = find.here.as_ref().and_then(|here| here.hit.pieces.first());
        let Some((key, range)) = here.cloned() else {
            return;
        };
        let row = self.index(key).map(|ix| self.list.bounds_for_item(ix));
        let Some(Some(row)) = row else {
            return;
        };
        let line = self.frame.line(key, range.start);
        let (top, height) = line.unwrap_or((row.top(), row.size.height.min(px(24.))));
        let view = self.list.viewport_bounds();
        let first = view.top() + px(ABOVE);
        if top < first || top + height > view.bottom() - px(BELOW) {
            let better = first.max(view.top() + view.size.height * 0.35);
            self.list.scroll_by(top - better);
            cx.notify();
        } else if let Some(find) = &mut self.find {
            find.tries = 0;
        }
    }

    pub(super) fn marks(&self, ix: usize) -> Marks {
        let Some(find) = &self.find else {
            return Marks::default();
        };
        let (Some(needle), Some(row)) = (&find.needle, self.rows.get(ix)) else {
            return Marks::default();
        };
        let text = words(row);
        if text.is_empty() {
            return Marks::default();
        }
        let above = ix.checked_sub(1).filter(|_| row.continued());
        let above = above.map_or(Cow::Borrowed(""), |ix| words(&self.rows[ix]));
        let below = self.rows.get(ix + 1).filter(|row| row.continued());
        let below = below.map_or(Cow::Borrowed(""), words);
        let (start, len) = (above.len(), text.len());
        let here = find.here.iter().flat_map(|here| &here.hit.pieces);
        // The row can say something else since then, until the next look.
        let here = here
            .filter(|(key, r)| *key == row.key && text.get(r.clone()).is_some())
            .map(|(_, r)| r.clone())
            .next();
        let line = match (&*above, &*below) {
            ("", "") => text,
            _ => Cow::Owned([above, text, below].concat()),
        };
        let own = |r: Range<usize>| {
            let own = r.start.saturating_sub(start)..r.end.saturating_sub(start).min(len);
            (!own.is_empty()).then_some(own)
        };
        Marks {
            all: needle.find(&line).into_iter().filter_map(own).collect(),
            here: here.unwrap_or_default(),
        }
    }
}
