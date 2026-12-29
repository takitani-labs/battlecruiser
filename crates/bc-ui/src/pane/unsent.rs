use super::message::{Draft, MAX_TEXT};
use super::tiles::Tile;
use super::{Close, Pane};
use crate::store::{Answered, CallFailed, DraftNews};
use bc_proto::{Call, ErrorCode, Place, Prompt, Reply};
use gpui::{Context, Window};
use gpui_component::input::Rope;
use std::collections::BTreeMap;

/// The composer can be cleared while a paste is still being decoded or uploaded.
#[derive(Clone, Default)]
pub(super) struct Capture {
    pub prompt: Prompt,
    pub tiles: Vec<Tile>,
}

impl Draft {
    pub fn capture(&self) -> Capture {
        let mut capture = Capture {
            prompt: self.prompt(),
            ..Default::default()
        };
        if self.pending() {
            capture.tiles.clone_from(&self.tiles);
        }
        capture
    }
}

impl Capture {
    pub fn resolve(&mut self) {
        if self.tiles.is_empty() {
            return;
        }
        let mut places = vec![];
        let mut unique: Vec<Tile> = vec![];
        for tile in self.tiles.drain(..) {
            if tile.failed() {
                places.push(None);
            } else if let Some(id) = tile.name().1
                && let Some(i) = unique.iter().position(|t| t.name().1 == Some(id))
            {
                places.push(Some(i));
            } else {
                places.push(Some(unique.len()));
                unique.push(tile);
            }
        }
        if unique.len() != places.len() {
            self.prompt.text = bc_proto::retag(&self.prompt.text, &places);
        }
        if let Some(pictures) = unique.iter().map(Tile::kept).collect::<Option<Vec<_>>>() {
            self.prompt.pictures = pictures;
        } else {
            self.tiles = unique;
        }
    }
}

#[derive(Default)]
pub(super) struct Unsent {
    next: u64,
    waiting: BTreeMap<u64, Save>,
}

struct Save {
    place: Place,
    capture: Capture,
    sending: bool,
    error: Option<String>,
}

impl Unsent {
    pub fn sent(&mut self, place: Place, prompt: &Prompt) {
        self.waiting.retain(|_, save| {
            if save.place != place || save.sending {
                return true;
            }
            save.capture.resolve();
            !save.capture.tiles.is_empty() || !prompt.contains(&save.capture.prompt)
        });
    }

    pub fn started(&mut self, place: Place, thread: bc_proto::ThreadId) {
        for save in self.waiting.values_mut().filter(|s| s.place == place) {
            save.place = Place::Thread(thread);
        }
    }

    pub fn tiles(&self) -> impl Iterator<Item = (Place, &Tile)> {
        self.waiting
            .values()
            .flat_map(|s| s.capture.tiles.iter().map(move |tile| (s.place, tile)))
    }

    pub fn saved(&self) -> bool {
        self.waiting.is_empty()
    }

    pub fn error(&self) -> Option<&str> {
        self.waiting.values().find_map(|save| save.error.as_deref())
    }
}

impl Pane {
    pub(super) fn keep_unsent(&mut self, place: Place, capture: Capture, cx: &mut Context<Self>) {
        if capture.prompt.text.len() > MAX_TEXT
            || capture.tiles.is_empty() && capture.prompt.is_blank()
        {
            return;
        }
        self.unsent.next += 1;
        self.unsent.waiting.insert(
            self.unsent.next,
            Save {
                place,
                capture,
                sending: false,
                error: None,
            },
        );
        self.sync_unsent(cx);
    }

    pub(super) fn sync_unsent(&mut self, cx: &mut Context<Self>) {
        for (&id, save) in &mut self.unsent.waiting {
            if save.sending {
                continue;
            }
            let place = save.place;
            if self
                .local
                .get(&place)
                .is_some_and(|s| s.draft.sending().is_some())
            {
                continue;
            }
            save.capture.resolve();
            if !save.capture.tiles.is_empty() {
                break;
            }
            let call = Call::KeepUnsent {
                place,
                prompt: save.capture.prompt.clone(),
            };
            save.error = None;
            save.sending = self.store.update(cx, |store, _| {
                store.draft(place, call, move |result| DraftNews::Kept(id, result))
            });
            if !save.sending {
                break;
            }
        }
    }

    pub(super) fn kept_unsent(
        &mut self,
        id: u64,
        result: &Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Reply::Done)
            | Err(CallFailed::Refused(bc_proto::CallError {
                code: ErrorCode::NotFound,
                ..
            })) => {
                self.unsent.waiting.remove(&id);
                self.close_if_saved(window, cx);
            }
            _ => {
                if let Some(save) = self.unsent.waiting.get_mut(&id) {
                    save.sending = false;
                    save.error = result.as_ref().err().map(ToString::to_string);
                }
                if matches!(self.close, Close::Waiting { .. }) {
                    self.refuse(Close::Refused, cx);
                }
            }
        }
    }
}

/// Shared chunks rule out small edits without counting a long draft's characters.
pub(super) fn replaced(old: &Rope, new: &Rope) -> bool {
    if !(20..=MAX_TEXT).contains(&old.len()) {
        return false;
    }
    let same = |(a, b): &(&str, &str)| std::ptr::eq(*a, *b) || a == b;
    let start: usize = old
        .chunks()
        .zip(new.chunks())
        .take_while(same)
        .map(|(a, _)| a.len())
        .sum();
    let mut a = old.chunks_at(old.len()).0;
    let mut b = new.chunks_at(new.len()).0;
    let end: usize = std::iter::from_fn(|| Some((a.prev()?, b.prev()?)))
        .take_while(same)
        .map(|(a, _)| a.len())
        .sum();
    // A repeated chunk can match at both ends. Count it only once.
    let common = (start + end).min(old.len()).min(new.len());
    if old.len() - common < 20 || (old.len() - common) * 4 < common {
        return false;
    }
    let old = old.to_string();
    let new = new.to_string();
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let all = old.chars().count();
    let removed = all - (prefix + suffix).min(all).min(new.chars().count());
    removed >= 20 && removed * 2 >= all
}
