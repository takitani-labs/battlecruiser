//! Tabs that only the tests have: one that listens to its thread, and one that keeps every key like a terminal.

use super::*;
use crate::keys::{self, context};
use gpui::{
    Global, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Subscription,
    div,
};
use gpui_component::input::InputState;
use std::cell::RefCell;
use std::rc::Rc;

pub const SAMPLE: About = About {
    feature: None,
    tab: Tab::Sample,
    name: "Sample",
    icon: "bc/branches.svg",
    key: "Ctrl+Shift+X",
    says: |thread, _| match thread.transcript().map_or(0, |t| t.page.items.len()) {
        0 => Says::Quiet,
        items => Says::Text(items.to_string().into()),
    },
    make: make::<Sample>,
};

pub const CONSOLE: About = About {
    feature: None,
    tab: Tab::Console,
    // More than fits into the narrowest panel.
    name: "Console with a name that is far too long",
    icon: "bc/workspace.svg",
    key: "Ctrl+Shift+9",
    says: |_, _| Says::Quiet,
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
    /// It draws no place for the focus.
    pub bare: bool,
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
            bare: false,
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

    fn opened(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.log("opened", cx);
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
        if self.bare {
            return div();
        }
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

/// A field over something that is cached, like a list with its filter.
pub struct Filtered {
    field: Entity<InputState>,
    list: Entity<List>,
}

struct List;

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Log::add(cx, "list drawn".into());
        div().size_full()
    }
}

impl View for Filtered {
    const CACHED: bool = false;

    fn new(
        _: Entity<Conversation>,
        _: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            field: cx.new(|cx| InputState::new(window, cx)),
            list: cx.new(|_| List),
        }
    }

    fn shown(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) {}
}

impl Focusable for Filtered {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for Filtered {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = AnyView::from(self.list.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(crate::widgets::input(&self.field, false, cx))
            .child(
                div()
                    .flex_1()
                    .child(list.cached(StyleRefinement::default().size_full())),
            )
    }
}

impl Panel {
    pub fn numbered_tabs(&mut self) {
        self.said
            .retain(|(tab, _)| !matches!(tab, Tab::Sample | Tab::Console));
        for (tab, says) in &mut self.said {
            *says = match tab {
                Tab::Subagents => Says::Text("12 running".into()),
                Tab::Background => Says::Text("9 running".into()),
                Tab::Terminal => Says::Text("●".into()),
                Tab::Pictures => Says::Text("1,234".into()),
                _ => Says::Quiet,
            };
        }
    }

    /// In the place of the tab in sight.
    pub fn put<V: View>(&mut self, window: &mut Window, cx: &mut App) {
        let (thread, store) = (self.thread.clone().unwrap(), self.store.clone());
        let made = make::<V>(thread, store, window, cx);
        let (_, view) = (self.views.iter_mut())
            .find(|(tab, _)| Some(*tab) == self.tab)
            .unwrap();
        *view = made;
    }
}
