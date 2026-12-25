//! Two tabs that only the tests have: one that listens to its thread, and one that keeps every key like a terminal.

use super::*;
use crate::keys::{self, context};
use gpui::{
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Styled as _,
    Subscription, div,
};
use std::cell::RefCell;
use std::rc::Rc;

pub const SAMPLE: About = About {
    tab: Tab::Sample,
    name: "Sample",
    icon: "bc/branches.svg",
    key: "Ctrl+Shift+X",
    says: |thread, _| {
        let items = thread.transcript()?.page.items.len();
        (items > 0).then(|| items.to_string().into())
    },
    make: make::<Sample>,
};

pub const CONSOLE: About = About {
    tab: Tab::Console,
    // More than fits into the narrowest panel.
    name: "Console with a name that is far too long",
    icon: "bc/workspace.svg",
    key: "Ctrl+Shift+Y",
    says: |_, _| None,
    make: make::<Console>,
};

/// What happened to the views, in order.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);
impl Global for Log {}

impl Log {
    pub fn take(&self) -> Vec<String> {
        self.0.take()
    }

    fn add(cx: &App, what: String) {
        if let Some(log) = cx.try_global::<Self>() {
            log.0.borrow_mut().push(what);
        }
    }
}

pub struct Sample {
    thread: Entity<Conversation>,
    /// Who reads the conversation while it draws is drawn with it.
    id: i64,
    focus: FocusHandle,
    listening: Option<Subscription>,
    /// A step into the tab, which Escape takes back.
    pub deep: bool,
}

impl Sample {
    fn log(&self, what: &str, cx: &App) {
        Log::add(cx, format!("{what} {}", self.id));
    }
}

impl View for Sample {
    fn new(
        thread: Entity<Conversation>,
        _: Entity<Store>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sample = Self {
            id: thread.read(cx).thread().0,
            thread,
            focus: cx.focus_handle(),
            listening: None,
            deep: false,
        };
        sample.log("made", cx);
        sample
    }

    fn shown(&mut self, shown: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.log(if shown { "shown" } else { "hidden" }, cx);
        self.listening = shown.then(|| {
            cx.subscribe(&self.thread, |this: &mut Self, _, _, cx| {
                this.log("heard", cx);
            })
        });
    }
}

impl Focusable for Sample {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Sample {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.log("drawn", cx);
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Sample")
            .on_action(cx.listener(|this, _: &keys::Back, _, cx| {
                if !std::mem::take(&mut this.deep) {
                    cx.propagate();
                }
                cx.notify();
            }))
            .child("Sample")
    }
}

pub struct Console(FocusHandle);

impl View for Console {
    fn new(
        _: Entity<Conversation>,
        _: Entity<Store>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self(cx.focus_handle())
    }

    fn shown(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) {}
}

impl Focusable for Console {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for Console {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.0)
            .key_context(context::TERMINAL)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                cx.stop_propagation();
                Log::add(cx, format!("key {}", event.keystroke.key));
            }))
            .child("Console")
    }
}
