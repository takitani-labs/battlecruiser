//! The worktrees of the repository around the thread, whoever made them, and the threads that work in each.

mod list;

use super::listed::{Listed, There};
use super::{About, Says, Tab, View, make};
use crate::keys::{self, OpenThread, context};
use crate::store::{CallFailed, Conversation, ConversationEvent, Link, Store, StoreEvent};
use crate::widgets::Move;
use bc_proto::{Call, Reply};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div,
};
use gpui_component::input::{InputEvent, InputState};
pub use list::List;

pub const ABOUT: About = About {
    feature: Some(bc_proto::Feature::Worktree),
    tab: Tab::Worktrees,
    name: "Worktrees",
    icon: "bc/worktree.svg",
    key: "Ctrl+Shift+J",
    says: |_, _| Says::Quiet,
    make: make::<Worktrees>,
};

pub struct Worktrees {
    thread: Entity<Conversation>,
    store: Entity<Store>,
    focus: FocusHandle,
    listening: Vec<Subscription>,
    there: There,
    list: Entity<List>,
    filter: Entity<InputState>,
    asked: Option<Task<()>>,
    /// Something changed while the daemon was asked.
    again: bool,
    _filtered: Subscription,
}

impl View for Worktrees {
    const CACHED: bool = false;

    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter worktrees"));
        let here = thread.read(cx).thread();
        let list = cx.new(|_| List::new(here, store.clone(), focus.clone()));
        let filtered = cx.subscribe(&filter, |this, filter, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = filter.read(cx).value();
                this.list.update(cx, |list, cx| list.filter(&query, cx));
                cx.notify();
            }
        });
        Self {
            thread,
            store,
            focus,
            listening: vec![],
            there: There::Loading,
            list,
            filter,
            asked: None,
            again: false,
            _filtered: filtered,
        }
    }

    fn shown(&mut self, shown: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.listening.clear();
        self.asked = None;
        self.again = false;
        if !shown {
            return;
        }
        let ended = cx.subscribe(&self.thread, |this, _, event, cx| {
            if let ConversationEvent::Changed(change) = event
                && change.turns.iter().any(|turn| turn.end.is_some())
            {
                this.ask(cx);
            }
        });
        let changed = cx.subscribe(&self.store, |this, store, event, cx| match event {
            StoreEvent::Link if *store.read(cx).link() == Link::Online => this.ask(cx),
            StoreEvent::Threads | StoreEvent::Projects => {
                // An agent that goes somewhere can have made the place just before.
                if this.list.update(cx, |list, cx| list.look(cx)) {
                    this.ask(cx);
                }
                cx.notify();
            }
            _ => {}
        });
        self.listening = vec![ended, changed];
        self.list.update(cx, |list, cx| list.look(cx));
        self.ask(cx);
    }

    fn opened(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.ask(cx);
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.there == There::Some {
            self.filter
                .update(cx, |filter, cx| filter.focus(window, cx));
        }
    }
}

impl Worktrees {
    fn ask(&mut self, cx: &mut Context<Self>) {
        if self.asked.is_some() {
            self.again = true;
            return;
        }
        let thread = self.thread.read(cx).thread();
        let call = Call::Worktrees { thread };
        let answer = self.store.update(cx, |store, _| store.call(call));
        self.asked = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.asked = None;
                let known = this.there == There::Some;
                match answer {
                    Ok(Reply::Worktrees(None)) => this.there = There::Nothing,
                    Ok(Reply::Worktrees(Some(trees))) => {
                        this.there = There::Some;
                        this.list.update(cx, |list, cx| list.found(trees, cx));
                    }
                    // With the next connection it is asked again, and until then the old list is better than none.
                    Err(error) if matches!(error, CallFailed::Refused(_)) || !known => {
                        this.there = There::Failed(error.to_string());
                    }
                    _ => {}
                }
                cx.notify();
                if std::mem::take(&mut this.again) {
                    this.ask(cx);
                }
            });
        }));
    }

    fn go(&self, to: Move, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| list.go(to, cx));
    }

    fn pick(&mut self, _: &keys::Pick, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(thread) = self.list.read(cx).chosen() {
            window.dispatch_action(Box::new(OpenThread(thread)), cx);
        }
    }

    fn copy(&mut self, _: &keys::CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(folder) = self.list.read(cx).folder() {
            cx.write_to_clipboard(ClipboardItem::new_string(folder.to_owned()));
        }
    }

    /// A letter starts to filter. The field does not have the keyboard from the start, because its caret blinks.
    fn typed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = keys::typed(event)
            && self.there == There::Some
            && self.focus.is_focused(window)
        {
            cx.stop_propagation();
            self.filter.update(cx, |filter, cx| {
                filter.focus(window, cx);
                filter.insert(text.to_owned(), window, cx);
            });
        }
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.read(cx).value().is_empty() {
            return cx.propagate();
        }
        self.filter
            .update(cx, |filter, cx| filter.set_value("", window, cx));
        self.list.update(cx, |list, cx| list.filter("", cx));
        self.focus.focus(window, cx);
        cx.notify();
    }
}

impl Focusable for Worktrees {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Worktrees {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = Listed {
            there: &self.there,
            // Git gives up by itself, and says so.
            waits: self.there == There::Loading,
            nothing: "The folder of this thread is in no git repository.",
            no_one: "No worktree",
            filter: &self.filter,
            count: self.list.read(cx).count(),
            list: self.list.clone().into(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context(context::WORKTREES)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::typed))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(Self::pick))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.go(Move::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.go(Move::Down, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.go(Move::PageUp, cx)))
            .on_action(cx.listener(|s, _: &keys::PageDown, _, cx| s.go(Move::PageDown, cx)))
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.go(Move::First, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.go(Move::Last, cx)))
            .child(listed.draw(window, cx))
    }
}

#[cfg(test)]
impl Worktrees {
    pub fn list(&self) -> &Entity<List> {
        &self.list
    }
}
