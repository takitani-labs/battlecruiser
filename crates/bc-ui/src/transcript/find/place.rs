use super::{Key, Row, Transcript};
use crate::format::now;
use crate::transcript::update::item;
use bc_proto::{Item, ItemId, Outcome, Page, TurnId};
use gpui::App;

/// What has rows of its own, in the order in which it shows: an item, and why a turn failed, which comes after its last
/// item.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place(i64, Option<TurnId>);

/// A row of a place when nothing is folded, and a byte of it.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Spot(pub Place, pub usize, pub usize);

impl From<ItemId> for Place {
    fn from(id: ItemId) -> Self {
        Self(id.0, None)
    }
}

fn of_turn(page: &Page, n: usize) -> &[Item] {
    let id = page.turns[n].id;
    let items = &page.items[page.items.partition_point(|item| item.id.0 < id.0)..];
    let end = items.iter().take_while(|item| item.turn == Some(id));
    &items[..end.count()]
}

impl Place {
    /// All messages that the agent has not read.
    pub const WAITING: Self = Self(i64::MAX, None);

    pub fn all(page: &Page) -> impl Iterator<Item = Self> {
        let ends = page.turns.iter().filter(
            |turn| matches!(&turn.end, Some(end) if matches!(end.outcome, Outcome::Failed(_))),
        );
        let ends = ends.filter_map(|turn| Self::end(page, turn.id));
        let items = page.items.iter().map(|item| Self::from(item.id));
        items.chain(ends).chain([Self::WAITING])
    }

    pub fn end(page: &Page, turn: TurnId) -> Option<Self> {
        let n = page.turns.binary_search_by_key(&turn, |t| t.id).ok()?;
        let last = of_turn(page, n).last();
        Some(Self(last.map_or(turn.0, |item| item.id.0), Some(turn)))
    }

    pub fn ends(&self, turn: TurnId) -> bool {
        self.1 == Some(turn)
    }

    /// Where the rows with this key come from, unless they say why a turn failed.
    pub fn of(key: Key) -> Option<Self> {
        match key {
            Key::Pending(..) => Some(Self::WAITING),
            _ => key.item().map(Self::from),
        }
    }
}

impl Transcript {
    pub(super) fn loaded<'a>(&self, cx: &'a App) -> Option<&'a Page> {
        let open = self.conversation()?.read(cx);
        open.transcript().map(|t| &t.page)
    }

    pub(super) fn place_of(&self, key: Key, cx: &App) -> Option<Place> {
        match key {
            Key::Failure(turn, _) => Place::end(self.loaded(cx)?, turn),
            _ => Place::of(key),
        }
    }

    /// With nothing folded.
    pub(super) fn rows_of(&self, place: Place, cx: &App) -> Vec<Row> {
        let mut rows = vec![];
        let open = self.conversation().map(|open| open.read(cx));
        let Some(data) = open.and_then(|open| open.transcript()) else {
            return rows;
        };
        let page = &data.page;
        match place {
            Place::WAITING => self.model.pending(data, true, &mut rows),
            Place(_, Some(turn)) => {
                if Place::end(page, turn) == Some(place)
                    && let Ok(n) = page.turns.binary_search_by_key(&turn, |t| t.id)
                {
                    let items = of_turn(page, n);
                    self.model.failure(page, n, items, now(), &mut rows);
                }
            }
            Place(id, None) => {
                if let Some(item) = item(page, ItemId(id)) {
                    rows = self.with_subagents(self.model.unfolded(item), cx);
                }
            }
        }
        rows
    }
}
