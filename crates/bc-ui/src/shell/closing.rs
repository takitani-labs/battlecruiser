//! A thread that the person closes leaves the list, and what runs in it ends. Everything else of it stays.

use super::dialog::Dialog;
use super::*;
use crate::store::CallFailed;
use crate::widgets::button;
use bc_proto::{Call, ErrorCode};

/// Why a thread did not close.
pub(super) struct Refused {
    pub thread: ThreadId,
    why: String,
    /// Something runs in it, and the person has not agreed to stop that.
    runs: bool,
}

impl Shell {
    /// `None` is the open one.
    pub(super) fn close(
        &mut self,
        id: Option<ThreadId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keys::held(cx) {
            return;
        }
        if id.is_none()
            && let Some(Showing::New(project)) = self.pane.read(cx).showing()
        {
            return self.close_new(project, window, cx);
        }
        let showing = match self.pane.read(cx).showing() {
            Some(Showing::Thread(id)) => Some(id),
            _ => None,
        };
        let thread = id.or(showing).and_then(|id| self.store.read(cx).thread(id));
        if let Some(thread) = thread.filter(|t| t.closed.is_none()) {
            self.ask_to_close(thread.id, false, window, cx);
        }
    }

    fn close_new(&mut self, project: ProjectId, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .pane
            .update(cx, |pane, cx| pane.discard_new(window, cx))
        {
            return;
        }
        let next = self
            .threads
            .read(cx)
            .after_new(project, self.before_new, cx);
        self.show(next.map(Showing::Thread), true, window, cx);
    }

    fn ask_to_close(
        &mut self,
        thread: ThreadId,
        stop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = Call::CloseThread { thread, stop };
        let answer = self.store.update(cx, |store, _| store.call(call));
        // By the time it is closed, it has left its place in the list.
        let next = self.threads.read(cx).beside(thread, cx);
        let asked = cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(_) => this.closed(thread, next, window, cx),
                Err(error) => {
                    let runs =
                        matches!(&error, CallFailed::Refused(e) if e.code == ErrorCode::Busy);
                    let why = error.to_string();
                    let refused = Refused { thread, why, runs };
                    this.present(Dialog::Close(refused), window, cx);
                }
            });
        });
        asked.detach();
    }

    fn closed(
        &mut self,
        id: ThreadId,
        next: Option<ThreadId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.layer.as_ref().map(|l| &l.content), Some(Dialog::Close(r)) if r.thread == id)
        {
            self.dismiss(window, cx);
        }
        self.leave_tucked(id, next, window, cx);
    }

    fn leave_tucked(
        &mut self,
        id: ThreadId,
        next: Option<ThreadId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane.read(cx).showing() != Some(Showing::Thread(id)) {
            return;
        }
        let store = self.store.read(cx);
        let next = next.filter(|id| store.thread(*id).is_some_and(|t| t.is_open()));
        let project = store.thread(id).map(|t| Showing::New(t.project));
        self.show(next.map(Showing::Thread).or(project), true, window, cx);
    }

    /// `None` is the open one, and pressing it again while viewing a snoozed thread wakes it.
    pub(super) fn snooze(
        &mut self,
        id: Option<ThreadId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keys::held(cx) {
            return;
        }
        let showing = match self.pane.read(cx).showing() {
            Some(Showing::Thread(id)) => Some(id),
            _ => None,
        };
        let Some(thread) = id.or(showing).and_then(|id| self.store.read(cx).thread(id)) else {
            return;
        };
        if thread.closed.is_some() {
            return;
        }
        let target = thread.id;
        if thread.snoozed.is_some() {
            if id.is_none() {
                self.unsnooze(target, window, cx);
            }
            return;
        }
        let call = Call::SnoozeThread { thread: target };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let next = self.threads.read(cx).beside(target, cx);
        let asked = cx.spawn_in(window, async move |this, cx| {
            if answer.await.is_ok() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.leave_tucked(target, next, window, cx)
                });
            }
        });
        asked.detach();
    }

    pub(super) fn unsnooze(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = Call::UnsnoozeThread { thread };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let asked = cx.spawn_in(window, async move |this, cx| {
            if answer.await.is_ok() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_row(Some(thread), window, cx)
                });
            }
        });
        asked.detach();
    }

    pub(super) fn reopen(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let call = Call::ReopenThread { thread };
        let answer = self.store.update(cx, |store, _| store.call(call));
        let asked = cx.spawn_in(window, async move |this, cx| {
            if answer.await.is_ok() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_row(Some(thread), window, cx)
                });
            }
        });
        asked.detach();
    }

    fn agree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Close(refused)) = self.layer.as_ref().map(|l| &l.content)
            && !keys::held(cx)
        {
            self.ask_to_close(refused.thread, refused.runs, window, cx);
        }
    }

    pub(super) fn close_form(&self, refused: &Refused, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let title = self.store.read(cx).thread(refused.thread);
        let title = title.map(|t| t.title.clone()).unwrap_or_default();
        let (question, label, color) = match refused.runs {
            true => ("Close this thread?", "Stop and close", p.text),
            false => ("The thread is not closed", "Try again", p.fault),
        };
        let why = match refused.runs {
            true => format!("{} Closing stops it. The conversation stays.", refused.why),
            false => refused.why.clone(),
        };
        let buttons = div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .child(
                button("cancel", "Cancel", Look::Ghost, cx)
                    .on_click(cx.listener(|s, _, w, cx| s.dismiss(w, cx))),
            )
            .child(
                button("agree", label, Look::Primary, cx)
                    .debug_selector(|| "agree".into())
                    .on_click(cx.listener(|s, _, w, cx| s.agree(w, cx))),
            );
        div()
            .key_context(context::CLOSE)
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| s.agree(w, cx)))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().t16().child(question))
            .child(div().cut().t13().text_color(p.text_2).child(title))
            .child(div().t14().text_color(color).child(why))
            .child(buttons)
    }
}
