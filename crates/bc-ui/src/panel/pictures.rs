//! Every picture of the thread: those that its agents looked at and those that the person sent.

mod grid;

use super::{About, Tab, View, make};
use crate::format::count;
use crate::keys::{self, context};
use crate::store::{Conversation, ConversationEvent, Loaded, Store};
use crate::theme::{HEIGHT, Themed as _};
use crate::widgets::{Type as _, field, icon, input};
use gpui::{
    AnyView, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StyleRefinement, Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
pub use grid::Grid;
use grid::To;
use std::time::Duration;

pub const ABOUT: About = About {
    tab: Tab::Pictures,
    name: "Pictures",
    icon: "bc/picture.svg",
    key: "Ctrl+Shift+G",
    says,
    make: make::<Pictures>,
};

pub struct Pictures {
    thread: Entity<Conversation>,
    focus: FocusHandle,
    listening: Option<Subscription>,
    there: There,
    /// Until loading takes long enough for a word.
    wait: Option<Task<()>>,
    grid: Entity<Grid>,
    filter: Entity<InputState>,
    _filtered: Subscription,
}

#[derive(Clone, PartialEq)]
enum There {
    Loading,
    Failed(String),
    Nothing,
    Some,
}

fn says(thread: &Conversation, _: &Store) -> Option<SharedString> {
    let albums = thread.transcript()?.albums.iter();
    let all = albums.map(|album| album.looks.len() as u64).sum();
    (all > 0).then(|| count(all).into())
}

impl View for Pictures {
    const CACHED: bool = false;

    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter pictures"));
        let grid = cx.new(|cx| Grid::new(thread.clone(), store, focus.clone(), window, cx));
        let filtered = cx.subscribe(&filter, |this, filter, event, cx| {
            if matches!(event, InputEvent::Change) {
                let query = filter.read(cx).value();
                this.grid.update(cx, |grid, cx| grid.filter(&query, cx));
                cx.notify();
            }
        });
        Self {
            thread,
            focus,
            listening: None,
            there: There::Loading,
            wait: None,
            grid,
            filter,
            _filtered: filtered,
        }
    }

    fn shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        let thread = self.thread.clone();
        self.listening = shown.then(|| {
            cx.subscribe_in(&thread, window, |this, _, event, window, cx| match event {
                ConversationEvent::Reset | ConversationEvent::Albums => this.look(window, cx),
                ConversationEvent::Subagents(news) => {
                    this.grid.update(cx, |grid, cx| grid.name(news, cx));
                }
                _ => {}
            })
        });
        self.wait = None;
        match shown {
            true => self.look(window, cx),
            false => self.grid.update(cx, |grid, cx| grid.rest(window, cx)),
        }
    }
}

impl Pictures {
    /// Brings what this view keeps of the thread up to date.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let there = match self.thread.read(cx).loaded() {
            Loaded::Not => There::Loading,
            Loaded::Failed(error) => There::Failed(error.message.clone()),
            Loaded::Ready(t) if t.albums.is_empty() => There::Nothing,
            Loaded::Ready(_) => There::Some,
        };
        self.grid.update(cx, |grid, cx| grid.read(cx));
        self.wait = (there == There::Loading).then(|| {
            cx.spawn(async move |this, cx| {
                let short = Duration::from_millis(150);
                cx.background_executor().timer(short).await;
                let _ = this.update(cx, |this, cx| {
                    this.wait = None;
                    cx.notify();
                });
            })
        });
        let other = std::mem::replace(&mut self.there, there) != self.there;
        // What had the keyboard may not be drawn any more.
        if other && self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn go(&self, to: To, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.go(to, cx));
    }

    /// A letter starts to filter. The field does not have the keyboard from the start, because its caret blinks.
    fn typed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let held = key.modifiers.control || key.modifiers.alt || key.modifiers.platform;
        let text = key.key_char.as_ref().filter(|text| {
            let plain = !text.trim().is_empty() && !text.contains(char::is_control);
            plain && !held
        });
        if let Some(text) = text
            && self.there == There::Some
            && self.focus.is_focused(window)
        {
            cx.stop_propagation();
            self.filter.update(cx, |filter, cx| {
                filter.focus(window, cx);
                filter.insert(text.clone(), window, cx);
            });
        }
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.read(cx).value().is_empty() {
            return cx.propagate();
        }
        self.filter
            .update(cx, |filter, cx| filter.set_value("", window, cx));
        self.grid.update(cx, |grid, cx| grid.filter("", cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The field and what it leaves, or why there is nothing.
    fn page(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let words = |text: SharedString| {
            div()
                .px(px(20.))
                .pt(px(16.))
                .t13()
                .text_color(p.text_2)
                .child(text)
        };
        let page = div().flex_1().min_h_0().flex().flex_col();
        match &self.there {
            There::Loading if self.wait.is_some() => return page,
            There::Loading => return page.child(words("Loading the conversation".into())),
            There::Failed(why) => return page.child(words(why.clone().into())),
            There::Nothing => {
                let nothing = "This thread has no pictures. Those that its agent looks at and those that you send are shown here.";
                return page.child(words(nothing.into()));
            }
            There::Some => {}
        }
        let query = self.filter.read(cx).value();
        let (shown, all) = self.grid.read(cx).count();
        let filter = field(self.filter.focus_handle(cx).is_focused(window), cx)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(HEIGHT))
            .px(px(8.))
            .bg(p.display)
            .child(icon("icons/search.svg", 16., p.text_3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(input(&self.filter, false, cx).t13()),
            )
            .when(!query.is_empty(), |d| {
                let of = format!("{} of {}", count(shown as u64), count(all as u64));
                d.child(
                    div()
                        .flex_none()
                        .t12()
                        .figures()
                        .text_color(p.text_2)
                        .child(of),
                )
            });
        page.child(div().flex_none().px(px(12.)).py(px(8.)).child(filter))
            .map(|d| match shown {
                0 => d.child(words(format!("No picture matches \"{query}\".").into())),
                _ => d.child(div().flex_1().min_h_0().child(
                    AnyView::from(self.grid.clone()).cached(StyleRefinement::default().size_full()),
                )),
            })
    }
}

impl Focusable for Pictures {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Pictures {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context(context::PICTURES)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::typed))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(|s, _: &keys::Left, _, cx| s.go(To::Left, cx)))
            .on_action(cx.listener(|s, _: &keys::Right, _, cx| s.go(To::Right, cx)))
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.go(To::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.go(To::Down, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.go(To::PageUp, cx)))
            .on_action(cx.listener(|s, _: &keys::PageDown, _, cx| s.go(To::PageDown, cx)))
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.go(To::First, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.go(To::Last, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, window, cx| {
                s.grid.update(cx, |grid, cx| grid.open(None, window, cx));
            }))
            .child(self.page(window, cx))
    }
}

#[cfg(test)]
impl Pictures {
    pub fn grid(&self) -> &Entity<Grid> {
        &self.grid
    }
}
