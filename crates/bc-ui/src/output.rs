//! What the program of a call that runs printed so far.

use crate::store::Store;
use bc_proto::{Follow, Printed};
use gpui::{Context, Subscription, WeakEntity};

/// Hold it only while it shows: the daemon reads the file for as long as somebody does.
pub(crate) struct Output {
    /// `None` until the daemon has looked.
    pub printed: Option<String>,
    /// How much of it is above that.
    pub before: u64,
    /// There is no file that can be read now.
    pub gone: bool,
    _closed: Subscription,
}

impl Output {
    pub fn new(of: Follow, store: WeakEntity<Store>, cx: &mut Context<Self>) -> Self {
        let closed = cx.on_release(move |_, cx| {
            let _ = store.update(cx, |store, _| store.unfollow(of));
        });
        Self {
            printed: None,
            before: 0,
            gone: false,
            _closed: closed,
        }
    }

    pub fn printed(&mut self, news: &Printed, cx: &mut Context<Self>) {
        // What was on its way from before a new connection may not continue this.
        if news.apply(self.printed.get_or_insert_default()) {
            self.before = news.before;
            self.gone = news.gone;
            cx.notify();
        }
    }
}
