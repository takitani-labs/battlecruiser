//! The open thread: transcript, status line and composer.

mod card;
mod clear;
mod dictation;
mod history;
mod interactive;
mod knows;
mod message;
mod replies;
mod settings;
mod skill;
mod slash;
mod status;
mod tiles;
mod translation;
mod unsent;
mod view;
mod worktree;

pub(crate) use interactive::AgentView;
pub(crate) use translation::TranslationMode;

#[cfg(test)]
mod tests;

use crate::format::now;
use crate::keys::{context, in_part};
use crate::previews::{FEW, Previews};
use crate::shots::{Shot, loose};
use crate::store::{Conversation, ConversationEvent, Link, Store, StoreEvent};
use crate::transcript::{Finding, Named, Transcript, TranscriptEvent};
use bc_proto::{
    AccountId, Approach, Call, Config, ItemId, Place, ProjectId, RequestId, ThreadId, TurnId,
};
use card::Card;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _, ScrollHandle,
    Subscription, Task, Window,
};
use gpui_component::input::{InputEvent, InputState, RopeExt as _};
use history::History;
use message::Draft;
use settings::Menu;
use status::{StatusLine, Stop, Stopping};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showing {
    New(ProjectId),
    Thread(ThreadId),
}

impl Showing {
    fn place(self) -> Place {
        match self {
            Self::New(id) => Place::NewIn(id),
            Self::Thread(id) => Place::Thread(id),
        }
    }
}

pub enum PaneEvent {
    ChooseAccounts,
    /// Nothing writes down what the person says.
    ChooseScribe,
    /// No translator is configured or reachable.
    ChooseTranslator,
    /// The window did not close. The reason stands in the composer.
    Refused,
    /// All of it, as `save_all` was to do.
    Saved,
    Started(ThreadId),
    AgentView,
    /// Those that lie in the composer or wait to be read.
    Pictures(Vec<Shot>, usize),
    /// One of those that this item of the thread has.
    Picture(ItemId, usize),
    Subagent(ItemId),
    /// A text that the conversation names.
    File(Named),
    /// Find bar opened or closed.
    Finding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Account,
    Model,
    Effort,
    Mode,
}

#[derive(Default)]
struct Local {
    view: Option<AgentView>,
    submitting: bool,
    opening_terminal: bool,
    returning: Option<RequestId>,
    terminal_error: Option<(String, bool)>,
    draft: Draft,
    history: Option<History>,
    card: Option<Card>,
    answering: Vec<bc_proto::AskId>,
    stopping: Option<Stopping>,
    chosen: Option<Config>,
    /// Of a new thread. Without it, as the settings say.
    approach: Option<Approach>,
    #[cfg(unix)]
    placement: Option<bc_proto::machines::Agent>,
    #[cfg(unix)]
    needs_machine: bool,
    /// What the composer named when somebody began to write in a project. It stays until the draft is empty again.
    kept: Option<Config>,
    configuring: bool,
    fallback: Option<(Config, Option<TurnId>, String)>,
    start: worktree::Start,
    removal_error: Option<String>,
    /// Exact draft text that was already translated, so auto-translate on send skips re-translating it.
    translated: Option<String>,
}

enum Close {
    Open,
    /// Until every message is back and saved, or this timer ends.
    Waiting {
        _timer: Task<()>,
    },
    /// A draft is not saved, and the person was told. The next close drops it.
    Refused,
    PictureFailed(String),
}

pub struct Pane {
    terminal: Option<Entity<crate::panel::terminal::Terminal>>,
    store: Entity<Store>,
    #[cfg(unix)]
    pub(crate) composer_id: u64,
    #[cfg(unix)]
    pub(crate) fleet: Option<gpui::WeakEntity<crate::shell::machines::Fleet>>,
    pub(crate) default_view: AgentView,
    header_view: Option<(AgentView, bool)>,
    showing: Option<Showing>,
    local: BTreeMap<Place, Local>,
    transcript: Entity<Transcript>,
    pub(crate) previews: Entity<Previews>,
    tile_focus: FocusHandle,
    tile_scroll: ScrollHandle,
    /// What the last thread of any project ran on when this was shown. It must not change under the hands of somebody
    /// who writes.
    last_used: Option<Config>,
    /// Its place and its key.
    chosen: (usize, u64),
    /// One after the other: a photo takes some hundred megabytes for a moment.
    decoding: Arc<smol::lock::Mutex<()>>,
    open: Option<(Entity<Conversation>, Subscription)>,
    status: Entity<StatusLine>,
    field: Entity<InputState>,
    placeholder: String,
    quick_replies: Vec<bc_proto::QuickReply>,
    quick_replies_for: Option<(Option<ProjectId>, bool)>,
    fetching_replies: Option<Task<()>>,
    dismissed: HashSet<(ThreadId, TurnId)>,
    answer: Entity<InputState>,
    restored: Vec<(Entity<InputState>, usize)>,
    reveal: Option<Entity<InputState>>,
    card_focus: FocusHandle,
    awaiting: bool,
    scroll: ScrollHandle,
    menu: Option<Menu>,
    slash: slash::Slash,
    closing: Option<Setting>,
    /// There is only room for the icon of the choice where a thread starts.
    start_is_cut: bool,
    close: Close,
    /// Nothing closes when all is saved: another window goes on with it.
    stays: bool,
    /// Calls whose answer can bring text back.
    returning: usize,
    asked_back: HashSet<RequestId>,
    signing_in: HashMap<AccountId, HashSet<ThreadId>>,
    after_sign_in: HashMap<ThreadId, AccountId>,
    debounce: Option<Task<()>>,
    clear: clear::Clear,
    dictation: Option<dictation::Dictation>,
    translation: Option<translation::Translating>,
    translation_toggle: Option<Task<()>>,
    unsent: unsent::Unsent,
    expiry: Option<(i64, Task<()>)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PaneEvent> for Pane {}

impl Pane {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previews = cx.new(|cx| Previews::new(store.clone(), FEW, window, cx));
        let transcript = cx.new(|cx| {
            let mut view = Transcript::new(store.clone(), previews.clone(), window, cx);
            view.set_external_rail(true);
            view
        });
        let mut input = |rows, cx: &mut Context<InputState>| {
            InputState::new(window, cx)
                .auto_grow(1, rows)
                .submit_on_enter(true)
        };
        let field = cx.new(|cx| input(12, cx));
        let answer = cx.new(|cx| input(6, cx).placeholder("Type your own answer"));
        let card_focus = cx.focus_handle();
        let tile_focus = cx.focus_handle().tab_stop(true);
        let status = cx.new(|_| StatusLine::new(field.clone(), card_focus.clone()));
        let subscriptions = vec![
            cx.observe(&previews, |_, _, cx| cx.notify()),
            cx.on_focus(&tile_focus, window, |this, _, cx| this.show_chosen(cx)),
            cx.subscribe_in(&store, window, Self::store_changed),
            cx.observe_window_activation(window, |this, window, cx| {
                this.restore_caret(this.field.clone(), window, cx);
                this.restore_caret(this.answer.clone(), window, cx);
            }),
            cx.subscribe_in(
                &transcript,
                window,
                |this, _, event, window, cx| match event {
                    TranscriptEvent::Picture(item, index) => {
                        cx.emit(PaneEvent::Picture(*item, *index));
                    }
                    TranscriptEvent::Pending(pictures, index) => {
                        let shots = pictures.iter().map(|p| loose(*p, None)).collect();
                        cx.emit(PaneEvent::Pictures(shots, *index));
                    }
                    TranscriptEvent::Subagent(id) => cx.emit(PaneEvent::Subagent(*id)),
                    TranscriptEvent::File(named) => cx.emit(PaneEvent::File(named.clone())),
                    TranscriptEvent::Leave => this.focus_composer(window, cx),
                    TranscriptEvent::PickAccount => this.pick(Setting::Account, window, cx),
                    TranscriptEvent::SignIn(account) => {
                        if let Some(Showing::Thread(thread)) = this.showing {
                            this.signing_in.entry(*account).or_default().insert(thread);
                        }
                        this.store
                            .update(cx, |store, cx| store.start_sign_in(*account, cx));
                        // Now, and not when it is done: the person can be typing anywhere then.
                        this.focus_composer(window, cx);
                    }
                    TranscriptEvent::TakeBack(request) => {
                        if let Some(Showing::Thread(thread)) = this.showing
                            && let Some(t) = this.conversation(cx)
                            && let Some(p) = t.live.pending.iter().find(|p| p.request == *request)
                        {
                            this.take_back(thread, vec![(p.request, p.prompt.clone())], window, cx);
                        }
                    }
                },
            ),
            cx.subscribe(&transcript, |_, _, _: &Finding, cx| {
                cx.emit(PaneEvent::Finding);
            }),
            cx.subscribe_in(&field, window, |this, field, event, window, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(place) = this.place()
                {
                    this.awaiting = false;
                    let text = field.read(cx).text().clone();
                    this.before_edit(place, &text, cx);
                    if this.can_compose(cx) {
                        this.type_command(&text, cx);
                    }
                    this.edit(place, text, window, cx);
                }
            }),
            cx.subscribe(&answer, |this, field, event, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(card) = this.card_mut()
                {
                    card.type_answer(field.read(cx).value());
                    this.forget_refusal();
                    this.scroll.scroll_to_bottom();
                    cx.notify();
                }
            }),
            cx.subscribe_in(&status, window, |this, _, stop: &Stop, window, cx| {
                this.stop(stop.force, cx);
                this.focus_composer(window, cx);
            }),
        ];
        let pane = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            pane.update(cx, |pane, cx| pane.should_close(window, cx))
                .unwrap_or(true)
        });
        Self {
            store,
            terminal: None,
            #[cfg(unix)]
            composer_id: 0,
            #[cfg(unix)]
            fleet: None,
            default_view: AgentView::default(),
            header_view: None,
            showing: None,
            local: BTreeMap::new(),
            transcript,
            previews,
            tile_focus,
            tile_scroll: ScrollHandle::new(),
            last_used: None,
            chosen: (0, 0),
            decoding: Default::default(),
            open: None,
            status,
            field,
            placeholder: String::new(),
            quick_replies: vec![],
            quick_replies_for: None,
            fetching_replies: None,
            dismissed: HashSet::new(),
            answer,
            restored: Vec::new(),
            reveal: None,
            card_focus,
            awaiting: false,
            scroll: ScrollHandle::new(),
            menu: None,
            slash: Default::default(),
            closing: None,
            start_is_cut: false,
            close: Close::Open,
            stays: false,
            returning: 0,
            asked_back: HashSet::new(),
            signing_in: HashMap::new(),
            after_sign_in: HashMap::new(),
            debounce: None,
            clear: Default::default(),
            dictation: None,
            translation: None,
            translation_toggle: None,
            unsent: Default::default(),
            expiry: None,
            _subscriptions: subscriptions,
        }
    }

    #[cfg(unix)]
    pub(crate) fn flush_for_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_id += 1;
        self.close = Close::Open;
        self.stays = false;
        self.rest(cx);
        self.awaiting = false;
        self.menu = None;
        self.keep_answers(window, cx);
        self.keep_own(window, cx);
        self.sync_drafts(cx);
    }

    #[cfg(unix)]
    pub(crate) fn close_for_fleet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let close = self.should_close(window, cx);
        // A late save must go back through the window's check of every machine.
        self.stays = matches!(self.close, Close::Waiting { .. });
        close
    }

    #[cfg(unix)]
    pub(crate) fn has_draft(&self, place: Place) -> bool {
        self.local.get(&place).is_some_and(|local| {
            !local.draft.is_empty()
                || local.draft.dirty
                || local.draft.locked()
                || local.opening_terminal
                || local.draft.has_stored()
                || self.translates(place)
        })
    }

    #[cfg(unix)]
    pub(crate) fn require_machine(&mut self, project: ProjectId, required: bool) {
        if required {
            self.composer_id += 1;
        }
        self.local
            .entry(Place::NewIn(project))
            .or_default()
            .needs_machine = required;
    }

    #[cfg(unix)]
    pub(crate) fn needs_placement(&self) -> bool {
        self.current().is_some_and(|local| local.needs_machine)
    }

    #[cfg(unix)]
    pub(crate) fn draft_loaded(&self) -> bool {
        self.current().is_some_and(|local| local.draft.loaded)
    }

    #[cfg(unix)]
    pub(crate) fn wants_worktree(&self, cx: &App) -> bool {
        self.current()
            .and_then(|local| local.draft.worktree)
            .or_else(|| self.in_worktree(cx))
            == Some(true)
    }

    #[cfg(unix)]
    pub(crate) fn place_account(
        &mut self,
        project: bc_proto::ProjectId,
        config: Config,
        worktree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = self.local.entry(Place::NewIn(project)).or_default();
        local.needs_machine = false;
        local.draft.choose_worktree(worktree);
        local.draft.error = None;
        local.placement = self
            .store
            .read(cx)
            .account(config.account)
            .map(|a| bc_proto::machines::Agent::of(a, &config));
        local.chosen = Some(config);
        self.refresh(window, cx);
    }

    pub(crate) fn saved(&self) -> bool {
        self.returning == 0
            && self.unsent.saved()
            && !self
                .local
                .values()
                .any(|local| local.draft.dirty || local.draft.pending())
    }

    /// Runs `then` with an answer that can bring text back, also when the window is about to close.
    fn when_back<T: 'static>(
        &mut self,
        answer: impl Future<Output = T> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.returning += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.returning -= 1;
                then(this, answer, window, cx);
                this.close_if_saved(window, cx);
            });
        })
        .detach();
    }

    fn sync_drafts(&mut self, cx: &mut Context<Self>) {
        self.sync_unsent(cx);
        self.debounce = None;
        for place in self.local.keys().copied().collect::<Vec<_>>() {
            self.sync_draft(place, cx);
        }
    }

    /// Says no at first when a draft would be lost. It closes by itself once all is saved, or shows why it does not.
    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.close {
            Close::Waiting { .. } => return false,
            Close::Refused | Close::PictureFailed(_) => return true,
            Close::Open => {}
        }
        self.keep_answers(window, cx);
        self.keep_own(window, cx);
        if self.saved() {
            return true;
        }
        cx.notify();
        if self.store.read(cx).link() != &Link::Online
            && !self.local.values().any(|s| s.draft.pending())
        {
            self.refuse(Close::Refused, cx);
            return false;
        }
        let _timer = cx.spawn(async move |this, cx| {
            let second = std::time::Duration::from_secs(1);
            cx.background_executor().timer(second).await;
            let _ = this.update(cx, |this, cx| this.refuse(Close::Refused, cx));
        });
        self.close = Close::Waiting { _timer };
        self.sync_drafts(cx);
        false
    }

    /// `PaneEvent::Saved` or `PaneEvent::Refused` says how that went.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_refusal();
        self.stays = true;
        if self.should_close(window, cx) {
            self.stays = false;
            cx.emit(PaneEvent::Saved);
        }
    }

    fn refuse(&mut self, close: Close, cx: &mut Context<Self>) {
        self.close = close;
        self.stays = false;
        cx.emit(PaneEvent::Refused);
        cx.notify();
    }

    /// Why the window did not close.
    pub fn refusal(&self, cx: &App) -> Option<String> {
        if let Close::PictureFailed(why) = &self.close {
            return Some(format!("{why} Close the window again to drop it."));
        }
        if !matches!(self.close, Close::Refused) {
            return None;
        }
        let mut drafts = self.local.values().map(|local| &local.draft);
        let why = if !self.unsent.saved() {
            if self.store.read(cx).link() != &Link::Online {
                "There is no connection to the daemon, so an unsent prompt is not saved."
            } else {
                self.unsent
                    .error()
                    .unwrap_or("The daemon has not confirmed saving an unsent prompt.")
            }
        } else if self.store.read(cx).link() != &Link::Online {
            "There is no connection to the daemon, so your draft is not saved."
        } else if let Some(why) = drafts.clone().find_map(Draft::unsaved) {
            why
        } else if drafts.any(|draft| draft.tiles.iter().any(|t| t.picture().is_none())) {
            "A picture is still being read."
        } else {
            "The daemon does not answer, so your draft is not saved."
        };
        Some(format!("{why} Close the window again to drop it."))
    }

    /// What the next close would drop is not what the person was told.
    fn forget_refusal(&mut self) {
        if matches!(self.close, Close::Refused | Close::PictureFailed(_)) {
            self.close = Close::Open;
        }
    }

    fn close_if_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = matches!(self.close, Close::Waiting { .. });
        if waiting {
            // What was typed into a card since then, or came back with one.
            self.keep_answers(window, cx);
        }
        if self.saved() && (waiting || matches!(self.close, Close::Refused)) {
            self.close = Close::Open;
            cx.notify();
            if waiting && std::mem::take(&mut self.stays) {
                cx.emit(PaneEvent::Saved);
            } else if waiting {
                window.remove_window();
            }
        }
    }

    pub fn showing(&self) -> Option<Showing> {
        self.showing
    }

    pub fn thread(&self) -> Option<Entity<Conversation>> {
        self.open.as_ref().map(|(thread, _)| thread.clone())
    }

    /// Something covers it. Nothing here counts time until it is drawn again.
    pub fn rest(&self, cx: &mut App) {
        self.rest_recording(cx);
        self.status.update(cx, |status, cx| status.rest(cx));
        self.transcript.update(cx, |view, cx| view.rest(cx));
    }

    fn place(&self) -> Option<Place> {
        self.showing.map(Showing::place)
    }

    fn current(&self) -> Option<&Local> {
        self.local.get(&self.place()?)
    }

    fn conversation<'a>(&'a self, cx: &'a App) -> Option<&'a bc_proto::Transcript> {
        self.open.as_ref()?.0.read(cx).transcript()
    }

    /// Moves no focus. The shell chooses what to focus after switching.
    pub fn show(&mut self, what: Option<Showing>, window: &mut Window, cx: &mut Context<Self>) {
        if self.showing == what {
            return;
        }
        #[cfg(unix)]
        {
            self.composer_id += 1;
        }
        self.rest_recording(cx);
        self.debounce = None;
        self.clear = Default::default();
        if let Some(place) = self.place() {
            let translates = self.translates(place);
            let local = self.local.entry(place).or_default();
            if let Some(stop) = &mut local.stopping {
                stop.watch = self.open.take();
            }
            if local.draft.loaded && local.draft.is_blank() {
                local.draft.worktree = None;
            }
            if local.draft.dirty {
                self.sync_draft(place, cx);
            } else if !translates && !local.submitting {
                local.draft.discard_if_clean();
            }
        }
        self.menu = None;
        self.slash.reset();
        self.closing = None;
        self.awaiting = false;
        self.showing = what;
        self.last_used = self.store.read(cx).newest(None).map(|t| t.config.clone());
        self.chosen = (0, 0);
        self.tile_scroll = ScrollHandle::new();
        self.open = match what {
            Some(Showing::Thread(thread)) => Some(self.open_thread(thread, window, cx)),
            _ => None,
        };
        self.quick_replies.clear();
        self.fetch_replies(cx);
        if self.open.is_none() {
            self.previews.update(cx, |cache, cx| {
                cache.begin(crate::previews::View::Transcript, window, cx)
            });
        }
        self.transcript.update(cx, |view, cx| {
            view.show(self.open.as_ref().map(|(open, _)| open.clone()), cx)
        });
        if let Some(place) = self.place() {
            self.local.entry(place).or_default();
            self.look_for_repository(cx);
            self.forget_text(self.field.clone(), window, cx);
            self.restore_field(window, cx);
            self.restore_answer(window, cx);
            self.load_draft(place, cx);
            self.expect_commands(cx);
        } else {
            self.set_text(self.field.clone(), "", window, cx);
        }
        self.refresh(window, cx);
        self.recover_signed_in(window, cx);
    }

    fn open_thread(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Conversation>, Subscription) {
        if let Some(stop) = self
            .local
            .get_mut(&Place::Thread(thread))
            .and_then(|s| s.stopping.as_mut())
            && let Some(watch) = stop.watch.take()
        {
            return watch;
        }
        let open = self
            .store
            .update(cx, |store, cx| store.conversation(thread, cx));
        let changed = cx.subscribe_in(&open, window, move |this, open, event, window, cx| {
            if let ConversationEvent::Unsent(news) = event {
                return this.cleared_news(news, cx);
            }
            if matches!(
                event,
                ConversationEvent::Reset | ConversationEvent::Changed(_)
            ) {
                this.recover_pending(open, window, cx);
                if this.showing == Some(Showing::Thread(thread)) {
                    this.recover_signed_in(window, cx);
                    this.refresh(window, cx);
                }
            }
        });
        (open, changed)
    }

    pub(crate) fn removal(&mut self, thread: ThreadId, why: Option<&str>, cx: &mut Context<Self>) {
        let place = Place::Thread(thread);
        self.local.entry(place).or_default().draft.note =
            why.map(|why| format!("Remove worktree: {why}"));
        if self.place() == Some(place) {
            self.sync_status(cx);
            cx.notify();
        }
    }

    fn store_changed(
        &mut self,
        _: &Entity<Store>,
        event: &StoreEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let StoreEvent::SoundLevel(level) = event {
            return self.sound_level(*level, cx);
        }
        if let StoreEvent::Draft(place, news) = event {
            return self.draft_news(*place, news, window, cx);
        }
        if *event == StoreEvent::QuickRepliesChanged
            || (matches!(event, StoreEvent::Threads | StoreEvent::Features)
                && self.quick_replies_for != self.reply_scope(cx))
        {
            self.fetch_replies(cx);
        }
        if *event == StoreEvent::Link && self.store.read(cx).link() == &Link::Online {
            self.fetch_replies(cx);
            self.forget_refusal();
            for local in self.local.values_mut() {
                // Another window may have changed it while this one was cut off.
                local.draft.loaded = false;
            }
            if (self.current()).is_some_and(|local| local.start.is_unknown()) {
                self.look_for_repository(cx);
            }
            self.sync_drafts(cx);
            self.keep_tiles(window, cx);
        }
        if *event == StoreEvent::Features {
            self.slash.forget();
            if !self.store.read(cx).has(bc_proto::Feature::Dictation) {
                // A completed Hear in this batch still belongs in the draft.
                self.rest_recording(cx);
            }
            if (self.current()).is_some_and(|local| local.start.is_unknown()) {
                self.look_for_repository(cx);
            }
        }
        if *event == StoreEvent::Accounts {
            self.drop_failed_sign_ins(cx);
            self.refresh_picker(window, cx);
        }
        if let StoreEvent::SignedIn(account) = event {
            self.signed_in(*account, window, cx);
        }
        self.refresh(window, cx);
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_terminal(window, cx);
        self.sync_agent_button(cx);
        self.sync_card(window, cx);
        self.sync_settings(window, cx);
        self.sync_status(cx);
        cx.notify();
    }

    pub fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.focus_composer(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn can_add_tabs(&self, cx: &App) -> bool {
        !self.read_only(cx) && self.current().is_some_and(|local| !local.draft.locked())
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).foreground {
            return;
        }
        self.menu = None;
        if let Some(terminal) = &self.terminal
            && !self.hybrid(cx)
        {
            return terminal.focus_handle(cx).focus(window, cx);
        }
        window.focus(&self.field.focus_handle(cx), cx);
        self.restore_caret(self.field.clone(), window, cx);
    }

    pub fn focus_transcript(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.menu = None;
            self.transcript
                .update(cx, |view, cx| view.focus(window, cx));
        }
    }

    pub fn is_finding(&self, cx: &App) -> bool {
        self.transcript.read(cx).is_finding()
    }

    /// Somewhere in the conversation.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_history(cx);
        self.menu = None;
        let leaves = !in_part(window, context::TRANSCRIPT);
        self.transcript
            .update(cx, |view, cx| view.find(leaves, window, cx));
        cx.notify();
    }

    pub fn reveal_pending(&mut self, request: RequestId, cx: &mut Context<Self>) {
        self.transcript
            .update(cx, |view, cx| view.reveal_pending(request, cx));
    }

    pub fn reveal(&mut self, item: ItemId, cx: &mut Context<Self>) {
        self.show_history(cx);
        self.transcript.update(cx, |view, cx| view.reveal(item, cx));
    }

    pub fn step_prompt(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.open.is_some() {
            self.transcript
                .update(cx, |view, cx| view.step_prompt(next, cx));
        }
    }

    pub fn set_pane_width(&mut self, width: gpui::Pixels, window: &Window, cx: &mut App) {
        self.transcript
            .update(cx, |view, cx| view.set_pane_width(width, window, cx));
    }

    fn call(
        &self,
        call: Call,
        cx: &mut App,
    ) -> impl Future<Output = crate::store::Answered> + use<> {
        self.store.update(cx, |store, _| store.call(call))
    }

    /// Undo must not bring back what was written for something else.
    fn forget_text(&mut self, field: Entity<InputState>, window: &mut Window, cx: &mut App) {
        self.restored.retain(|(f, _)| *f != field);
        field.update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn set_text(
        &mut self,
        field: Entity<InputState>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let old = field.read(cx).value();
        // What comes in front of the words that the person writes leaves the caret in its place.
        let below = match text.ends_with(old.as_ref()) {
            true => self.below(&field, cx),
            false => 0,
        };
        self.put_text(field, text, below, window, cx);
    }

    /// How far the caret is from the end, also when the field waits for the keyboard to get it back.
    fn below(&self, field: &Entity<InputState>, cx: &App) -> usize {
        let input = field.read(cx);
        let waiting = self.restored.iter().find(|(f, _)| f == field);
        match (input.cursor(), waiting) {
            (0, Some((_, below))) => *below,
            (caret, _) => input.text().len() - caret,
        }
    }

    /// With the caret so far from the end.
    fn put_text(
        &mut self,
        field: Entity<InputState>,
        text: &str,
        below: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        if field.read(cx).value() == text {
            return;
        }
        self.restored.retain(|(f, _)| *f != field);
        field.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        self.restored.push((field.clone(), below));
        self.restore_caret(field, window, cx);
    }

    /// `set_value` puts the caret at the start, and only the field that has the keyboard can move it: anything else
    /// starts its blinking.
    fn restore_caret(&mut self, field: Entity<InputState>, window: &mut Window, cx: &mut App) {
        let input = field.read(cx);
        if !window.is_window_active() || !input.focus_handle(cx).is_focused(window) {
            return;
        }
        let Some(at) = self.restored.iter().position(|(f, _)| *f == field) else {
            return;
        };
        let (_, below) = self.restored.swap_remove(at);
        if input.cursor() == 0 {
            let text = input.text();
            let place = text.offset_to_position(text.len().saturating_sub(below));
            field.update(cx, |input, cx| input.set_cursor_position(place, window, cx));
            self.reveal = Some(field);
        }
    }
}

#[cfg(test)]
impl Pane {
    pub fn transcript(&self) -> &Entity<Transcript> {
        &self.transcript
    }
}
