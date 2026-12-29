mod rows;

use super::listed::{Listed, There};
use super::{About, Says, Tab, View, make};
use crate::keys::{self, context};
use crate::store::{CallFailed, Conversation, ConversationEvent, Loaded, Store};
use crate::theme::{Themed as _, Type as _};
use crate::widgets::{self, Look, button};
use bc_proto::{Call, Feature, ItemId, Reply};
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use rows::{Act, Move, Rows};
use std::collections::HashSet;

pub const ABOUT: About = About {
    feature: Some(Feature::Prompts),
    tab: Tab::Prompts,
    name: "Prompts",
    icon: "bc/prompts.svg",
    key: "Ctrl+Shift+Y",
    says: |thread, _| {
        if thread.transcript().is_some() {
            Says::Quiet
        } else {
            Says::Nothing
        }
    },
    make: make::<Prompts>,
};

pub struct Prompts {
    thread: Entity<Conversation>,
    store: Entity<Store>,
    focus: FocusHandle,
    filter: Entity<InputState>,
    rows: Entity<Rows>,
    listening: Vec<Subscription>,
    there: There,
    loading: Option<Task<()>>,
    page_error: Option<String>,
    delete_error: Option<String>,
    before: Option<ItemId>,
    end: bool,
    removed: HashSet<ItemId>,
}

impl View for Prompts {
    const CACHED: bool = false;

    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter prompts"));
        let rows = cx.new(|_| Rows::new());
        Self {
            thread,
            store,
            focus: cx.focus_handle(),
            filter,
            rows,
            listening: vec![],
            there: There::Loading,
            loading: None,
            page_error: None,
            delete_error: None,
            before: None,
            end: false,
            removed: HashSet::new(),
        }
    }

    fn shown(&mut self, shown: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.listening.clear();
        self.loading = None;
        if !shown {
            return;
        }
        self.listening = vec![
            cx.subscribe(&self.thread, |this, _, event, cx| {
                if matches!(event, ConversationEvent::Reset) {
                    return this.start(cx);
                }
                let changed = match event {
                    ConversationEvent::Changed(change) => {
                        if this.loading.is_some() {
                            this.removed.extend(&change.removed);
                        }
                        this.rows
                            .update(cx, |rows, cx| rows.change(change, this.before, cx))
                    }
                    ConversationEvent::Unsent(news) => {
                        if this.loading.is_some() {
                            this.removed.extend(&news.removed);
                        }
                        this.rows.update(cx, |rows, cx| rows.unsent(news, cx))
                    }
                    _ => false,
                };
                if changed {
                    this.refresh(cx);
                }
            }),
            cx.subscribe(&self.filter, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.filter(cx);
                }
            }),
            cx.subscribe(&self.rows, |this, _, event, cx| match event {
                rows::Event::NearEnd => this.more(cx),
                rows::Event::Acted => this.dismiss_error(cx),
                rows::Event::Delete(id) => this.delete(*id, cx),
            }),
        ];
        self.start(cx);
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_error(cx);
        self.filter.update(cx, |input, cx| input.focus(window, cx));
    }
}

impl Prompts {
    fn start(&mut self, cx: &mut Context<Self>) {
        self.loading = None;
        self.page_error = None;
        self.delete_error = None;
        self.before = None;
        self.end = false;
        self.removed.clear();
        let pending = match self.thread.read(cx).loaded() {
            Loaded::Ready(t) => t.live.pending.clone(),
            status => {
                self.there = match status {
                    Loaded::Failed(error) => There::Failed(error.message.clone()),
                    _ => There::Loading,
                };
                return cx.notify();
            }
        };
        self.there = There::Some;
        let query = self.filter.read(cx).value();
        self.rows
            .update(cx, |rows, cx| rows.reset(&pending, &query, cx));
        self.ask(cx);
        cx.notify();
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        self.end = false;
        self.retry(cx);
        let query = self.filter.read(cx).value();
        self.rows.update(cx, |rows, cx| rows.filter(&query, cx));
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let rows = self.rows.read(cx);
        if self.end || !rows.query.is_empty() || rows.count().0 < 12 {
            self.more(cx);
        }
        cx.notify();
    }

    fn more(&mut self, cx: &mut Context<Self>) {
        if self.before.is_some()
            && self.loading.is_none()
            && self.page_error.is_none()
            && self.there == There::Some
        {
            self.ask(cx);
        }
    }

    fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        if self.delete_error.take().is_some() {
            cx.notify();
        }
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.dismiss_error(cx);
        if self.page_error.take().is_some() {
            self.ask(cx);
            cx.notify();
        }
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx).thread();
        let before = self.before;
        let answer = self
            .store
            .update(cx, |store, _| store.call(Call::Prompts { thread, before }));
        self.loading = Some(cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = None;
                match answer {
                    Ok(Reply::Prompts(mut page)) => {
                        this.before = page.more;
                        page.entries
                            .retain(|entry| !this.removed.contains(&entry.id));
                        this.removed.clear();
                        let end = this.end && this.before.is_none();
                        this.rows.update(cx, |rows, cx| rows.append(page, end, cx));
                        this.end &= !end;
                        this.refresh(cx);
                    }
                    Err(error) => {
                        this.removed.clear();
                        this.page_error = Some(error.to_string());
                        cx.notify();
                    }
                    _ => {}
                }
            });
        }));
    }

    fn delete(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx).thread();
        let answer = self
            .store
            .update(cx, |store, _| store.call(Call::DeleteUnsent { thread, id }));
        cx.spawn(async move |this, cx| {
            if let Err(CallFailed::Refused(error)) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.delete_error = Some(error.message);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn typed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = keys::typed(event)
            && self.there == There::Some
            && self.focus.is_focused(window)
        {
            cx.stop_propagation();
            self.filter.update(cx, |input, cx| {
                input.focus(window, cx);
                input.insert(text.to_owned(), window, cx);
            });
        }
    }

    fn back(&mut self, _: &keys::Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter.read(cx).value().is_empty() {
            return cx.propagate();
        }
        self.filter
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.filter(cx);
        self.focus.focus(window, cx);
    }

    fn go(&mut self, to: Move, cx: &mut Context<Self>) {
        self.retry(cx);
        self.end = matches!(to, Move::Last) && (self.loading.is_some() || self.before.is_some());
        if self.end {
            self.more(cx);
        } else {
            self.rows.update(cx, |rows, cx| rows.go(to, cx));
        }
    }

    fn act(&self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        self.rows
            .update(cx, |rows, cx| rows.act(rows.mark, act, window, cx));
    }
}

impl Focusable for Prompts {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Prompts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.rows.read(cx).count();
        let loading = self.loading.is_some();
        let waiting = loading || self.page_error.is_some();
        let there = if count.1 == 0
            && !waiting
            && self.there == There::Some
            && self.filter.read(cx).value().is_empty()
        {
            &There::Nothing
        } else {
            &self.there
        };
        let page = Listed {
            there,
            waits: waiting,
            nothing: "This thread has no prompts.",
            no_one: "No prompt",
            filter: &self.filter,
            count,
            list: self.rows.clone().into(),
        };
        let failure = |why: &String, retry| {
            let reason = div()
                .flex_1()
                .min_w_0()
                .debug_selector(|| why.clone())
                .child(why.clone());
            div()
                .flex()
                .items_center()
                .px(px(16.))
                .py(px(6.))
                .t12()
                .text_color(cx.palette().fault)
                .child(reason)
                .when(retry, |d| {
                    d.child(
                        button("retry-prompts", "Try again", Look::Ghost, cx)
                            .debug_selector(|| "Try again".into())
                            .on_click(cx.listener(|s, _, _, cx| s.retry(cx))),
                    )
                })
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .key_context(context::PROMPTS)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::typed))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(|s, _: &keys::FocusPrompts, w, cx| {
                s.dismiss_error(cx);
                s.focus.focus(w, cx);
            }))
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.go(Move::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.go(Move::Down, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.go(Move::PageUp, cx)))
            .on_action(cx.listener(|s, _: &keys::PageDown, _, cx| s.go(Move::PageDown, cx)))
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.go(Move::First, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.go(Move::Last, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| s.act(Act::Open, w, cx)))
            .on_action(cx.listener(|s, _: &keys::CopyRow, w, cx| {
                if s.filter.focus_handle(cx).is_focused(w)
                    && !s.filter.read(cx).selected_range().is_empty()
                {
                    w.dispatch_action(Box::new(gpui_component::input::Copy), cx);
                } else {
                    s.act(Act::Copy, w, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &keys::Remove, w, cx| {
                if s.focus.is_focused(w) {
                    s.act(Act::Delete, w, cx);
                }
            }))
            .child(page.draw(window, cx))
            .children(self.delete_error.as_ref().map(|why| failure(why, false)))
            .children(self.page_error.as_ref().map(|why| failure(why, true)))
            .when(loading && self.delete_error.is_none(), |d| {
                d.child(
                    div()
                        .px(px(16.))
                        .py(px(6.))
                        .t12()
                        .text_color(cx.palette().text_2)
                        .debug_selector(|| "Loading prompts".into())
                        .child(widgets::waiting("Loading prompts")),
                )
            })
    }
}

#[cfg(test)]
impl Prompts {
    pub(crate) fn state(&self, cx: &App) -> ((usize, usize), usize, usize) {
        let rows = self.rows.read(cx);
        (rows.count(), rows.mark, rows.drawings)
    }
}
