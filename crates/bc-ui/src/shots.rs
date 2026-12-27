//! The pictures of a thread one after the other, for the viewer and the grid.

use crate::format::{bytes, clock};
use bc_proto::{Album, ItemId, Look, Millis, Original, Picture, Subagent, Transcript};
use gpui::SharedString;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub look: Look,
    /// `None` while it is not in a thread.
    pub place: Option<Spot>,
    /// Of one that the daemon may not have yet.
    pub file: Option<Arc<Vec<u8>>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub item: ItemId,
    /// Among the pictures of that item.
    pub index: usize,
    pub at: Millis,
    /// What the call was. `None`: the person sent it.
    pub call: Option<SharedString>,
    pub tool: Option<SharedString>,
    /// Who made the call, unless it was the agent of the thread.
    pub subagent: Option<(ItemId, SharedString)>,
}

impl Shot {
    pub fn is(&self, item: ItemId, index: usize) -> bool {
        (self.place.as_ref()).is_some_and(|place| (place.item, place.index) == (item, index))
    }

    /// The name of its file, or else the call that it came from.
    pub fn name(&self) -> SharedString {
        let file = self.look.file.as_deref().and_then(|f| f.rsplit('/').next());
        if let Some(file) = file.filter(|file| !file.is_empty()) {
            return file.to_owned().into();
        }
        match &self.place {
            Some(Spot {
                call: Some(call), ..
            }) if !call.is_empty() => call.clone(),
            Some(Spot { call: Some(_), .. }) => "Picture".into(),
            _ => "Your picture".into(),
        }
    }

    /// The folder of the file.
    pub fn folder(&self) -> Option<&str> {
        let (folder, name) = self.look.file.as_deref()?.rsplit_once('/')?;
        (!name.is_empty() && !folder.is_empty()).then_some(folder)
    }

    /// The call, unless that says no more than the name.
    pub fn came_from(&self) -> Option<SharedString> {
        let call = self.place.as_ref()?.call.clone()?;
        (!call.is_empty() && !call.contains(self.name().as_ref())).then_some(call)
    }

    /// When it came, and its sizes. `real` is what the decoder found.
    pub fn facts(&self, real: Option<(u32, u32)>, now: Millis) -> Vec<String> {
        let mut facts = vec![];
        facts.extend(
            self.place
                .as_ref()
                .filter(|place| place.at != 0)
                .map(|place| clock(place.at, now)),
        );
        if let Ok(picture) = &self.look.kept {
            let (width, height) = real.unwrap_or((picture.width, picture.height));
            if width > 0 && height > 0 {
                facts.push(format!("{width} x {height}"));
            }
            facts.push(bytes(picture.bytes));
        }
        facts.extend(self.look.original.and_then(larger));
        facts
    }
}

/// The agent made it smaller before it looked.
fn larger(original: Original) -> Option<String> {
    let size = (original.width > 0 && original.height > 0)
        .then(|| format!("{} x {}", original.width, original.height));
    let weight = (original.bytes > 0).then(|| bytes(original.bytes));
    let all: Vec<_> = size.into_iter().chain(weight).collect();
    (!all.is_empty()).then(|| format!("Made smaller from {}", all.join(", ")))
}

/// Of an album, in its order.
pub fn of_album<'a>(album: &'a Album, subagents: &[Subagent]) -> impl Iterator<Item = Shot> + 'a {
    let subagent = album.subagent.map(|id| {
        let title = Subagent::find(subagents, id).map(|s| s.title.clone());
        (id, title.unwrap_or_else(|| "A subagent".into()).into())
    });
    let words = |words: &Option<String>| -> Option<SharedString> { words.clone().map(Into::into) };
    let (call, tool) = (words(&album.call), words(&album.tool));
    album
        .looks
        .iter()
        .enumerate()
        .map(move |(index, look)| Shot {
            look: look.clone(),
            place: Some(Spot {
                item: album.item,
                index,
                at: album.at,
                call: call.clone(),
                tool: tool.clone(),
                subagent: subagent.clone(),
            }),
            file: None,
        })
}

/// All of a thread, in the order of the conversation.
pub fn of_thread(t: &Transcript) -> Vec<Shot> {
    let albums = t.albums.iter();
    albums.flat_map(|a| of_album(a, &t.subagents)).collect()
}

/// Ones that are not in the conversation yet.
pub fn loose(picture: Picture, file: Option<Arc<Vec<u8>>>) -> Shot {
    Shot {
        look: picture.into(),
        place: None,
        file,
    }
}
