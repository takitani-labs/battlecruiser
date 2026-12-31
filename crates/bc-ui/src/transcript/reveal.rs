//! From a picture back to the row that it belongs to.

use super::Transcript;
use super::rows::Key;
use super::update::item;
use bc_proto::{Content, ItemId, Subagent};
use gpui::{Context, ListOffset, px};

impl Transcript {
    pub fn reveal_pending(&mut self, request: bc_proto::RequestId, cx: &mut Context<Self>) {
        self.seeking = None;
        self.rail.cancel_seek();
        let key = Key::Pending(request, 0);
        self.model.open.insert(key);
        self.rebuild(cx);
        self.show_row(key, cx);
    }

    fn show_row(&mut self, key: Key, cx: &mut Context<Self>) {
        if let Some(item_ix) = self.index(key) {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            self.cursor = Some(key);
            cx.notify();
        }
    }

    /// Goes to this message or call and opens it. What came before is loaded until it is there.
    pub fn reveal(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.rail.cancel_seek();
        self.seeking = Some(id);
        self.seek(cx);
    }

    pub(super) fn seek(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(open)) = (self.seeking, self.conversation().cloned()) else {
            return;
        };
        if self.returning {
            return;
        }
        let conversation = open.read(cx);
        let Some(page) = conversation.transcript().map(|t| &t.page) else {
            return;
        };
        let Some(found) = item(page, id) else {
            if page.more.is_some() && conversation.missing().is_none() {
                open.update(cx, |open, cx| open.load_older(cx));
            } else {
                self.seeking = None;
            }
            return;
        };
        self.model.unfold(page, found);
        let key = match found.content {
            Content::User(_) => Key::Message(id, 0),
            _ => Key::Call(id),
        };
        if Subagent::find(self.subagents(cx), id).is_some() {
            self.model.open.remove(&key);
        }
        self.fetch(id, true, cx);
        self.rebuild(cx);
        self.seeking = None;
        self.show_row(key, cx);
    }
}
