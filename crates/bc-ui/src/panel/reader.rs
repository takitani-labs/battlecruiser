//! A text for people that the conversation names, as it is meant to be read. One at a time, and it can lead to others.

use super::*;
use crate::format::short_path;
use crate::keys;
use crate::previews::{FEW, Previews};
use crate::store::{CallFailed, ConversationEvent, Link, StoreEvent};
use crate::theme::{HEIGHT, Themed as _};
use crate::transcript::{Named, Transcript, TranscriptEvent, Wish};
use crate::widgets::{Look, Type as _, action, icon, waiting};
use bc_proto::{Call, Change, Content, Reply, Status, ThreadId, ToolKind};
use gpui::{
    Div, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Task, div, px,
};
use gpui_component::tooltip::Tooltip;
use std::time::Duration;

pub const ABOUT: About = About {
    feature: Some(bc_proto::Feature::File),
    tab: Tab::File,
    name: "File",
    icon: "icons/book-open.svg",
    key: "Ctrl+Shift+F",
    says: |_, _| Says::Nothing,
    make: make::<Reader>,
};

pub struct Reader {
    id: ThreadId,
    thread: Entity<Conversation>,
    store: Entity<Store>,
    focus: FocusHandle,
    listening: Vec<Subscription>,
    /// From one to what it leads to. The last one shows.
    steps: Vec<Step>,
    asked: Option<Task<()>>,
    /// The answer takes long enough for a word.
    slow: bool,
}

struct Step {
    named: SharedString,
    /// The one that named it.
    beside: Option<String>,
    /// Where it is, once it was read.
    path: Option<String>,
    /// Why there is nothing newer.
    failed: Option<String>,
    text: Entity<Conversation>,
    view: Entity<Transcript>,
    _events: Subscription,
}

/// The name of a file, and the folder that it is in as far as it is known.
fn split(path: &str) -> (&str, &str) {
    let path = path.trim_end_matches('/');
    match path.rsplit_once('/') {
        Some(("", name)) => (name, "/"),
        Some((folder, name)) => (name, folder),
        None => (path, ""),
    }
}

fn may_have_written(change: &Change) -> bool {
    let wrote = |tool: &bc_proto::Tool| matches!(tool.kind, ToolKind::Edit | ToolKind::Command);
    change.turns.iter().any(|turn| turn.end.is_some())
        || change.items.iter().any(|item| {
            item.status != Status::Running
                && matches!(&item.content, Content::Tool(tool) if wrote(tool))
        })
}

impl Step {
    fn path(&self) -> &str {
        self.path.as_deref().unwrap_or(&self.named)
    }
}

impl View for Reader {
    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: thread.read(cx).thread(),
            thread,
            store,
            focus: cx.focus_handle(),
            listening: vec![],
            steps: vec![],
            asked: None,
            slow: false,
        }
    }

    fn shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.listening.clear();
        self.asked = None;
        if !shown {
            if let Some(step) = self.steps.last() {
                step.view.update(cx, |view, cx| view.rest(cx));
            }
            return;
        }
        let changed = cx.subscribe_in(&self.thread, window, |this, _, event, window, cx| {
            if matches!(event, ConversationEvent::Changed(change) if may_have_written(change)) {
                this.read(window, cx);
            }
        });
        let back = cx.subscribe_in(&self.store, window, |this, store, event, window, cx| {
            if *event == StoreEvent::Link && *store.read(cx).link() == Link::Online {
                this.read(window, cx);
            }
        });
        self.listening = vec![changed, back];
        self.read(window, cx);
    }

    fn copy_selected(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let step = self.steps.last();
        step.is_some_and(|step| step.view.update(cx, |view, cx| view.copy_selected(cx)))
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.steps.last().filter(|step| step.path.is_some());
        if let Some(step) = step {
            step.view
                .update(cx, |view, cx| view.find(false, window, cx));
        }
    }
}

impl Reader {
    pub fn beside(&self, from: gpui::EntityId) -> Option<String> {
        self.steps
            .last()
            .filter(|step| step.view.entity_id() == from)?
            .path
            .clone()
    }

    pub fn open(
        &mut self,
        named: Named,
        beside: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if beside.is_none() {
            if let [only] = self.steps.as_slice()
                && only.named == named.path
                && named.lines.is_none_or(|lines| {
                    only.view.update(cx, |view, cx| view.go_to_lines(lines, cx))
                })
            {
                self.settle(window, cx);
                return;
            }
            self.steps.clear();
        }
        self.asked = None;
        let text = cx.new(|_| Conversation::document());
        let view = cx.new(|cx| {
            let store = self.store.clone();
            let previews = cx.new(|cx| Previews::new(store.clone(), FEW, window, cx));
            let mut view = Transcript::new(store, previews, window, cx);
            view.read(text.clone(), Some(&named), cx);
            view
        });
        let events = cx.subscribe_in(&view, window, |_, view, event, window, cx| {
            if let TranscriptEvent::File(named) = event {
                let action = keys::OpenFile(named.clone(), Wish::Open, Some(view.entity_id()));
                window.dispatch_action(Box::new(action), cx);
            }
        });
        self.steps.push(Step {
            named: named.path,
            beside,
            path: None,
            failed: None,
            text,
            view,
            _events: events,
        });
        self.settle(window, cx);
    }

    /// After a step.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle(cx).focus(window, cx);
        self.read(window, cx);
        cx.notify();
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.steps.len() > 1 {
            self.steps.pop();
            self.settle(window, cx);
        } else {
            cx.propagate();
        }
    }

    /// What is in sight stays until the answer is there.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slow = false;
        let Some(step) = self.steps.last().filter(|_| !self.listening.is_empty()) else {
            return;
        };
        let call = Call::File {
            thread: self.id,
            path: step.path().into(),
            beside: step.beside.clone(),
        };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let slow = cx.spawn(async move |this, cx| {
            let short = Duration::from_millis(150);
            cx.background_executor().timer(short).await;
            let _ = this.update(cx, |this, cx| {
                this.slow = true;
                cx.notify();
            });
        });
        self.asked = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            drop(slow);
            let _ = this.update_in(cx, |this, window, cx| this.has(answer, window, cx));
        }));
    }

    fn has(
        &mut self,
        answer: Result<Reply, CallFailed>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.asked = None;
        let Some(step) = self.steps.last_mut() else {
            return;
        };
        match answer {
            Ok(Reply::File { path, text }) => {
                step.failed = None;
                step.text.update(cx, |step, cx| step.set_document(text, cx));
                if step.path.replace(path).is_none() && self.focus.is_focused(window) {
                    self.focus_handle(cx).focus(window, cx);
                }
            }
            Ok(_) => {}
            // Without a connection the window says so, and with the next one it is read again.
            Err(error) if matches!(error, CallFailed::Refused(_)) || step.path.is_none() => {
                step.failed = Some(error.to_string());
            }
            Err(_) => {}
        }
        cx.notify();
    }

    fn head(&self, step: &Step, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let before = self.steps.iter().rev().nth(1);
        let before = before.map(|step| {
            let name = split(step.path()).0.to_owned();
            action("back", Look::Ghost, cx)
                .debug_selector(|| "back".into())
                .flex_shrink(50.)
                .min_w(px(40.))
                .px(px(8.))
                .child(icon("icons/arrow-left.svg", 16., p.text_2))
                .child(div().cut().child(name))
                .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)))
        });
        let (name, folder) = split(step.path());
        let whole = step.path().to_owned();
        let place = div()
            .id("place")
            .flex_1()
            .min_w_0()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(8.))
            .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
            .child(
                div()
                    .debug_selector(|| "here".into())
                    .cut()
                    .t13()
                    .bold()
                    .child(name.to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .cut()
                    .text_ellipsis_start()
                    .t12()
                    .text_color(p.text_3)
                    .child(short_path(folder)),
            );
        let failed = step.failed.clone().filter(|_| step.path.is_some());
        let failed = failed.map(|why| {
            let line = div().debug_selector(|| "failed".into()).pb(px(8.));
            line.t13().text_color(p.fault).child(why)
        });
        div()
            .flex_none()
            .px(px(16.))
            .py(px(4.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(before)
                    .child(place),
            )
            .children(failed)
    }

    /// Why there is no text.
    fn sentence(&self) -> String {
        match self.steps.last() {
            None => "Click the name of a file in the conversation, and it opens here.".into(),
            Some(Step {
                failed: Some(why), ..
            }) => why.clone(),
            Some(step) if self.slow => format!("Looking for {}", step.named),
            Some(_) => String::new(),
        }
    }
}

impl Focusable for Reader {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.steps.last() {
            Some(step) if step.path.is_some() => step.view.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl Render for Reader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.steps.last();
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &keys::Back, window, cx| this.back(window, cx)))
            .children(step.map(|step| self.head(step, cx)));
        let Some(step) = step.filter(|step| step.path.is_some()) else {
            let sentence = self.sentence();
            let name = sentence.clone();
            let looks = self.slow && self.steps.last().is_some_and(|s| s.failed.is_none());
            let sentence = match looks {
                true => waiting(sentence),
                false => div().child(sentence),
            };
            let p = cx.palette();
            return page.child(
                div()
                    .debug_selector(move || name)
                    .px(px(20.))
                    .pt(px(16.))
                    .t13()
                    .text_color(p.text_2)
                    .child(sentence),
            );
        };
        let text = AnyView::from(step.view.clone());
        let text = text.cached(StyleRefinement::default().size_full());
        page.child(div().flex_1().min_h_0().child(text))
    }
}

#[cfg(test)]
impl Reader {
    /// The one that shows.
    pub fn view(&self) -> Option<Entity<Transcript>> {
        self.steps.last().map(|step| step.view.clone())
    }
}
