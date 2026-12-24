use super::{Close, Pane, PaneEvent, Setting, Showing};
use crate::format;
use crate::keys::{context, in_part};
use crate::store::{Answered, CallFailed, DraftNews};
use bc_proto::{Call, Config, ErrorCode, Place, Reply, RequestId, State};
use gpui::{
    App, ClipboardEntry, Context, Entity, EntityInputHandler as _, Focusable as _, KeyDownEvent,
    Window,
};
use gpui_component::input::{InputState, Rope};
use std::time::Duration;

/// Of a message and of a draft. A call holds two such texts at most.
pub(super) const MAX_TEXT: usize = 1024 * 1024;
const PICTURE: &str =
    "Pictures can't be pasted yet. Save the picture to a file and paste its path.";

#[derive(Default, Clone, Copy)]
enum Delivery {
    #[default]
    Editing,
    Sending(RequestId),
    Unanswered(RequestId),
    Refused(RequestId),
}

#[derive(Default)]
pub(super) struct Draft {
    pub text: Rope,
    pub revision: u64,
    pub error: Option<String>,
    delivery: Delivery,
    /// Some of it is only here, as far as this window knows.
    pub dirty: bool,
    refused: Option<String>,
    /// The daemon's text, as far as this window knows.
    stored: Rope,
    /// On its way there.
    saving: Option<Rope>,
    /// The connection broke while this was on its way. The next load tells whether it arrived.
    lost: Option<Rope>,
    pub loaded: bool,
    loading: bool,
    /// What came back while a message was on its way.
    returned: String,
}

impl Draft {
    pub fn sending(&self) -> Option<RequestId> {
        match self.delivery {
            Delivery::Sending(id) => Some(id),
            _ => None,
        }
    }

    /// Why the daemon does not have all of it.
    pub fn unsaved(&self) -> Option<&String> {
        self.refused.as_ref().filter(|_| self.dirty)
    }

    /// What the person sees above it.
    pub fn fault(&self) -> Option<String> {
        self.error.as_ref().or(self.unsaved()).cloned()
    }

    /// Nobody knows whether the daemon has this message. It is better to see it twice than to lose it.
    pub fn keep_unanswered(&mut self) {
        if let Delivery::Unanswered(id) = self.delivery {
            self.delivery = Delivery::Refused(id);
        }
    }

    fn edit(&mut self, text: Rope) {
        if self.text == text {
            return;
        }
        self.text = text;
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        self.delivery = Delivery::Editing;
        self.error = None;
        self.refused = None;
    }

    pub fn discard_if_clean(&mut self) {
        if !self.dirty && matches!(self.delivery, Delivery::Editing) {
            *self = Self::default();
        }
    }

    /// A message takes the draft that it names with it, so the first load after the connection broke can tell whether
    /// it arrived.
    fn settle(&mut self, text: &str) {
        if !matches!(self.delivery, Delivery::Unanswered(_)) {
        } else if self.stored != text {
            // Its text was in the draft. What is there now came after it, also when another window wrote it.
            if self.text == self.stored {
                self.delivery = Delivery::Editing;
            }
        } else if !text.is_empty() {
            self.keep_unanswered();
        }
    }

    /// The daemon has this text. When it is news, what is unsaved here stays below it.
    fn take(&mut self, text: &str) {
        if self.sending().is_some() {
            // The message may remove it. The next load is answered after that.
            self.loaded = false;
        } else if self.stored != text {
            self.stored = Rope::from(text);
            let unsaved = self.dirty || matches!(self.delivery, Delivery::Unanswered(_));
            if unsaved && self.text != self.stored {
                self.prepend(text);
            } else {
                self.edit(self.stored.clone());
                self.dirty = false;
            }
        }
    }

    /// The daemon has this text, which was on its way from here.
    fn saved(&mut self, text: Rope) {
        self.dirty = self.text != text || !self.returned.is_empty();
        self.refused = None;
        self.stored = text;
    }

    fn prepend(&mut self, text: &str) {
        if self.sending().is_some() {
            self.returned = join(text, &self.returned);
            self.dirty = true;
        } else {
            self.edit(Rope::from(join(text, &self.text.to_string()).as_str()));
        }
    }

    fn can_save(&self) -> bool {
        // A lost reply may mean the daemon already accepted and removed the draft.
        self.dirty
            && self.loaded
            && self.saving.is_none()
            && matches!(self.delivery, Delivery::Editing | Delivery::Refused(_))
    }

    fn begin(&mut self, place: Place, config: Config) -> Option<Call> {
        if self.text.len() > MAX_TEXT {
            return None;
        }
        let text = self.text.to_string();
        if text.trim().is_empty() {
            return None;
        }
        let request = match self.delivery {
            Delivery::Editing => RequestId::new_v4(),
            Delivery::Sending(_) => return None,
            Delivery::Refused(id) | Delivery::Unanswered(id) => id,
        };
        self.delivery = Delivery::Sending(request);
        let last = self.saving.as_ref().or(self.lost.as_ref());
        let was = last.unwrap_or(&self.stored).to_string();
        Some(match place {
            Place::Thread(thread) => Call::Send {
                request,
                thread,
                account: config.account,
                was,
                text,
            },
            Place::NewIn(project) => Call::Start {
                request,
                project,
                config,
                was,
                text,
            },
        })
    }
}

pub(super) fn composing(field: &Entity<InputState>, window: &mut Window, cx: &mut App) -> bool {
    field.update(cx, |input, cx| {
        input.marked_text_range(window, cx).is_some()
    })
}

pub(super) fn join(first: &str, second: &str) -> String {
    match (first.is_empty(), second.is_empty()) {
        (true, _) => second.into(),
        (_, true) => first.into(),
        _ => format!("{first}\n\n{second}"),
    }
}

pub(super) fn too_long(bytes: usize) -> String {
    format!(
        "This text is too long to send ({}). Put it in a file and name the file.",
        format::bytes(bytes as u64)
    )
}

impl Pane {
    pub(super) fn restore_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(local) = self.current() {
            self.set_text(
                self.field.clone(),
                &local.draft.text.to_string(),
                window,
                cx,
            );
        }
    }

    pub(super) fn load_draft(&mut self, place: Place, cx: &mut Context<Self>) {
        let draft = &mut self.local.entry(place).or_default().draft;
        if !draft.loaded && !draft.loading {
            let call = Call::Draft { place };
            draft.loading = self
                .store
                .update(cx, |store, _| store.draft(place, call, DraftNews::Loaded));
        }
    }

    pub(super) fn draft_news(
        &mut self,
        place: Place,
        news: &DraftNews,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.place() == Some(place);
        let Some(local) = self.local.get_mut(&place) else {
            return;
        };
        let draft = &mut local.draft;
        let before = draft.revision;
        match news {
            DraftNews::Changed(text) => draft.take(text),
            DraftNews::Loaded(result) => {
                draft.loading = false;
                if matches!(result, Err(CallFailed::Unanswered)) {
                    return;
                }
                draft.loaded = true;
                let lost = draft.lost.take();
                if let Ok(Reply::Draft(text)) = result {
                    if let Some(arrived) = lost.filter(|lost| lost == text) {
                        draft.saved(arrived);
                    }
                    draft.settle(text);
                    draft.take(text);
                }
            }
            DraftNews::Saved(Ok(Reply::Draft(text))) => {
                draft.saving = None;
                draft.take(text);
            }
            DraftNews::Saved(Ok(_)) => {
                if let Some(text) = draft.saving.take() {
                    draft.saved(text);
                }
            }
            DraftNews::Saved(Err(CallFailed::Refused(error))) => {
                draft.saving = None;
                if draft.sending().is_none() || matches!(self.close, Close::Waiting { .. }) {
                    self.not_saved(place, error.message.clone(), cx);
                }
                return;
            }
            DraftNews::Saved(Err(_)) => {
                draft.lost = draft.saving.take();
                return;
            }
            DraftNews::Sent(result) => return self.sent(place, result, window, cx),
        }
        if !here {
            draft.discard_if_clean();
        } else {
            if draft.revision != before {
                self.restore_field(window, cx);
            }
            cx.notify();
        }
        if !here || self.debounce.is_none() {
            self.sync_draft(place, cx);
        }
        self.close_if_saved(window, cx);
    }

    pub(super) fn edit(&mut self, place: Place, text: Rope, cx: &mut Context<Self>) {
        self.local.entry(place).or_default().draft.edit(text);
        self.forget_refusal();
        cx.notify();
        if matches!(self.close, Close::Waiting { .. }) {
            return self.sync_draft(place, cx);
        }
        self.debounce = Some(cx.spawn(async move |this, cx| {
            let pause = Duration::from_millis(500);
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |this, cx| {
                this.debounce = None;
                this.sync_draft(place, cx);
            });
        }));
    }

    pub(super) fn sync_draft(&mut self, place: Place, cx: &mut Context<Self>) {
        let here = self.place() == Some(place);
        let draft = &mut self.local.entry(place).or_default().draft;
        if matches!(self.close, Close::Waiting { .. }) {
            draft.keep_unanswered();
        }
        if !draft.loaded && (here || draft.dirty) {
            return self.load_draft(place, cx);
        }
        if !draft.can_save() {
            return;
        }
        let bytes = draft.text.len();
        if bytes > MAX_TEXT {
            return self.not_saved(place, too_long(bytes), cx);
        }
        let call = Call::SaveDraft {
            place,
            was: draft.stored.to_string(),
            text: draft.text.to_string(),
        };
        if self
            .store
            .update(cx, |store, _| store.draft(place, call, DraftNews::Saved))
        {
            draft.saving = Some(draft.text.clone());
        }
    }

    fn not_saved(&mut self, place: Place, why: String, cx: &mut Context<Self>) {
        self.local.entry(place).or_default().draft.refused = Some(why);
        if matches!(self.close, Close::Waiting { .. }) {
            self.close = Close::Refused;
        }
        cx.notify();
    }

    pub(super) fn return_text(
        &mut self,
        place: Place,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            return;
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        draft.prepend(text);
        if draft.sending().is_none() {
            self.forget_refusal();
            if self.place() == Some(place) {
                // At once: until it is stored, this window alone has it.
                self.debounce = None;
                self.restore_field(window, cx);
            }
            self.sync_draft(place, cx);
            cx.notify();
        }
    }

    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.place() else { return };
        if let Place::Thread(id) = place
            && self.conversation(cx).is_none()
            && self
                .store
                .read(cx)
                .thread(id)
                .is_some_and(|t| t.state == State::Question)
        {
            return;
        }
        if composing(&self.field, window, cx)
            || self
                .current()
                .is_none_or(|s| s.draft.sending().is_some() || s.configuring)
        {
            return;
        }
        let bytes = self.field.read(cx).text().len();
        if bytes > MAX_TEXT {
            self.local.entry(place).or_default().draft.error = Some(too_long(bytes));
            cx.notify();
            return;
        }
        if self.move_to_answer(window, cx) {
            return;
        }
        let Some(config) = self.config(cx) else {
            self.pick(Setting::Account, window, cx);
            return;
        };
        if let Place::Thread(id) = place
            && let Some(row) = self.store.read(cx).thread(id)
            && row.config.account != config.account
        {
            if self
                .conversation(cx)
                .is_some_and(|t| !t.live.background.is_empty())
            {
                self.pick(Setting::Account, window, cx);
            } else if bytes > 0 {
                self.configure(config, true, window, cx);
            }
            return;
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        let previous = draft.delivery;
        let Some(call) = draft.begin(place, config) else {
            return;
        };
        if !self
            .store
            .update(cx, |store, _| store.draft(place, call, DraftNews::Sent))
        {
            draft.delivery = previous;
            draft.error = Some(format!("Not sent. {}", CallFailed::Offline));
        }
        self.debounce = None;
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn sent(
        &mut self,
        place: Place,
        result: &Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.place() == Some(place);
        let draft = &mut self.local.entry(place).or_default().draft;
        let returned = std::mem::take(&mut draft.returned);
        let Some(request) = draft.sending() else {
            return;
        };
        match (place, result) {
            (Place::NewIn(_), Ok(Reply::Thread(id))) => {
                *draft = Draft::default();
                if here {
                    self.show(Some(Showing::Thread(*id)), window, cx);
                    self.focus_composer(window, cx);
                    cx.emit(PaneEvent::Started(*id));
                }
                self.local.remove(&place);
            }
            (Place::Thread(_), Ok(Reply::Done)) => {
                *draft = Draft {
                    revision: draft.revision.wrapping_add(1),
                    loaded: draft.loaded,
                    loading: draft.loading,
                    ..Draft::default()
                };
                if here {
                    self.restore_field(window, cx);
                    self.transcript.update(cx, |view, cx| view.go_to_end(cx));
                } else {
                    draft.discard_if_clean();
                }
            }
            (_, result) => {
                let error = result.as_ref().err().unwrap_or(&CallFailed::Unanswered);
                let store = self.store.read(cx);
                draft.delivery = match error {
                    CallFailed::Unanswered => Delivery::Unanswered(request),
                    _ => Delivery::Refused(request),
                };
                draft.error = Some(match error {
                    CallFailed::Refused(e)
                        if e.code == ErrorCode::OtherAccount
                            && let Place::Thread(id) = place
                            && let Some(thread) = store.thread(id)
                            && let Some(account) = store.account(thread.config.account) =>
                    {
                        format!(
                            "This thread now runs on {}. Send again to use it.",
                            account.name
                        )
                    }
                    CallFailed::Unanswered => {
                        format!("{error} Press Enter to send it again. It is never sent twice.")
                    }
                    _ => error.to_string(),
                });
                if returned.is_empty() {
                    self.sync_draft(place, cx);
                }
            }
        }
        self.return_text(place, &returned, window, cx);
        self.close_if_saved(window, cx);
        cx.notify();
    }

    pub(super) fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(place) = self.place() else { return };
        let own = self.answer.focus_handle(cx).is_focused(window);
        let draft = &mut self.local.entry(place).or_default().draft;
        if draft.sending().is_some() && !own {
            return;
        }
        if item
            .entries()
            .iter()
            .any(|e| matches!(e, ClipboardEntry::Image(_)))
        {
            draft.error = Some(PICTURE.into());
            cx.notify();
        } else if let Some(text) = item.text().filter(|s| !s.is_empty()) {
            let target = if own { &self.answer } else { &self.field };
            target.update(cx, |input, cx| {
                input.replace_text_in_range(None, &text, window, cx)
            });
            self.reveal = Some(target.clone());
        }
    }

    pub(crate) fn type_in_composer(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if key.key == "space" && in_part(window, context::BUTTON) {
            return;
        }
        if key.modifiers.control && key.key == "v" && !key.modifiers.alt && !key.modifiers.platform
        {
            self.focus_composer(window, cx);
            self.paste(window, cx);
        } else if (event.prefer_character_input
            || (!key.modifiers.control && !key.modifiers.platform && !key.modifiers.alt))
            && let Some(text) = key
                .key_char
                .as_deref()
                .filter(|s| s.chars().any(|c| !c.is_control()))
        {
            cx.stop_propagation();
            self.focus_composer(window, cx);
            if self.current().is_some_and(|s| s.draft.sending().is_none()) {
                self.field.update(cx, |input, cx| {
                    input.replace_text_in_range(None, text, window, cx)
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
