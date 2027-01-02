use super::tiles::{Tile, merge, put_first};
use super::{AgentView, Close, Pane, PaneEvent, Setting, Showing};
use crate::clipboard::{self, Pasted};
use crate::format;
use crate::keys::{self, context, in_part};
use crate::store::{Answered, CallFailed, DraftNews};
use bc_proto::{
    Approach, Call, Config, Draft as Kept, ErrorCode, MAX_PICTURES, MAX_PICTURES_BYTES, Picture,
    PictureId, Place, Prompt, Reply, RequestId, State, retag,
};
use gpui::{App, Context, Entity, EntityInputHandler as _, Focusable as _, KeyDownEvent, Window};
use gpui_component::input::{InputState, Rope};
use std::time::Duration;

/// Of a message and of a draft. A call holds two such texts at most.
pub(super) const MAX_TEXT: usize = 1024 * 1024;
pub(super) const ANSWER: &str =
    "An answer can't hold pictures or tabs. They stay here for your next message.";
pub(super) const CHANGED: &str = "The message changed before it was sent. Press Enter to send it.";

#[derive(Default, Clone, Copy)]
enum Delivery {
    #[default]
    Editing,
    Sending(RequestId),
    Unanswered(RequestId),
    Refused(RequestId),
}

pub(super) enum Hold {
    Native(Config),
    Hybrid(RequestId),
}

#[derive(Default)]
pub(super) struct Draft {
    pub text: Rope,
    pub tiles: Vec<Tile>,
    /// Whether the new thread gets a worktree: what the person chose, or saw when it was saved.
    pub worktree: Option<bool>,
    /// Enter was pressed. It goes out by itself as soon as the daemon has all of its pictures.
    pub hold: Option<Hold>,
    pub revision: u64,
    pub error: Option<String>,
    /// Why what was pasted is not there. Whoever goes on typing meanwhile must see it too, so only the next paste and the
    /// message that goes out take it away.
    pub missing: Option<String>,
    /// What went wrong elsewhere in the thread while nobody looked. It stays as long.
    pub note: Option<String>,
    delivery: Delivery,
    /// Some of it is only here, as far as this window knows.
    pub dirty: bool,
    refused: Option<String>,
    /// What the daemon has, as far as this window knows.
    stored: Kept,
    /// On its way there.
    saving: Option<Kept>,
    overdue: bool,
    /// The connection broke while this was on its way. The next load tells whether it arrived.
    lost: Option<Kept>,
    pub loaded: bool,
    loading: bool,
    /// What came back while a message was on its way.
    returned: Prompt,
}

impl Draft {
    pub fn sending(&self) -> Option<RequestId> {
        match self.delivery {
            Delivery::Sending(id) => Some(id),
            _ => None,
        }
    }

    pub fn locked(&self) -> bool {
        self.sending().is_some() || self.hold.is_some()
    }

    pub fn pending(&self) -> bool {
        self.tiles.iter().any(|tile| tile.kept().is_none())
    }

    fn pictures(&self) -> impl Iterator<Item = Picture> + '_ {
        self.tiles.iter().filter_map(Tile::kept)
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty() && self.text.len() == 0
    }

    pub fn is_blank(&self) -> bool {
        self.tiles.is_empty() && self.text.chars().all(char::is_whitespace)
    }

    pub fn has_stored(&self) -> bool {
        self.loaded && (!self.stored.prompt.is_empty() || self.saving.is_some())
    }

    /// Whatever happens to the tiles, the tags in the text go along. Says where each of them is now.
    pub fn arrange(&mut self, change: impl FnOnce(&mut Vec<Tile>)) -> Vec<Option<usize>> {
        let was: Vec<_> = self.tiles.iter().map(Tile::name).collect();
        change(&mut self.tiles);
        let now = |(key, picture): (u64, Option<PictureId>)| {
            let at = self.tiles.iter().position(|tile| tile.name().0 == key);
            // Another tile shows the same picture.
            at.or_else(|| find(self.tiles.iter().map(Tile::picture), picture?))
        };
        let places: Vec<_> = was.into_iter().map(now).collect();
        if places.iter().enumerate().any(|(i, now)| *now != Some(i)) {
            let text = Rope::from(retag(&self.text.to_string(), &places).as_str());
            if text != self.text {
                self.text = text;
                self.needs_save();
                self.settle_dirty();
            }
        }
        places
    }

    pub fn prompt(&self) -> Prompt {
        Prompt {
            text: self.text.to_string(),
            pictures: self.pictures().collect(),
        }
    }

    pub fn matches(&self, prompt: &Prompt) -> bool {
        self.text == prompt.text.as_str() && self.pictures().eq(prompt.pictures.iter().copied())
    }

    pub fn kept(&self) -> Kept {
        let prompt = self.prompt();
        Kept {
            worktree: self.worktree.filter(|_| !prompt.is_empty()),
            prompt,
        }
    }

    fn is_kept(&self, kept: &Kept) -> bool {
        let Kept { prompt, worktree } = kept;
        self.matches(prompt) && (prompt.is_empty() || self.worktree == *worktree)
    }

    /// Asked again when the message goes out. What is still being read may be here already.
    pub(super) fn limit(&self) -> Option<String> {
        let pictures: Vec<_> = self.tiles.iter().filter_map(Tile::picture).collect();
        let count = pictures.len();
        if count > MAX_PICTURES {
            return Some(format!(
                "A message can hold {MAX_PICTURES} pictures. This one has {count}."
            ));
        }
        let bytes = pictures.iter().fold(0u64, |n, p| n.saturating_add(p.bytes));
        (bytes > MAX_PICTURES_BYTES).then(|| {
            format!(
                "A message can hold {} MB of pictures. This one has {} MB.",
                MAX_PICTURES_BYTES / 1_000_000,
                bytes.div_ceil(1_000_000)
            )
        })
    }

    /// Why the daemon does not have all of it.
    pub fn unsaved(&self) -> Option<&String> {
        self.refused.as_ref().filter(|_| self.dirty)
    }

    /// What the person sees above it.
    pub fn fault(&self) -> Option<String> {
        let own = (self.error.as_ref())
            .or(self.missing.as_ref())
            .or(self.unsaved());
        let all: Vec<_> = self.note.iter().chain(own).map(String::as_str).collect();
        (!all.is_empty()).then(|| all.join("\n"))
    }

    /// Nobody knows whether the daemon has this message. It is better to see it twice than to lose it.
    pub fn keep_unanswered(&mut self) {
        if let Delivery::Unanswered(id) = self.delivery {
            self.delivery = Delivery::Refused(id);
        }
    }

    pub(super) fn edit(&mut self, text: Rope) {
        if self.text == text {
            return;
        }
        self.text = text;
        self.changed();
    }

    /// The message is the same one, so what is known about its way stays.
    pub fn choose_worktree(&mut self, worktree: bool) {
        self.worktree = Some(worktree);
        self.dirty |= !self.is_kept(&self.stored);
    }

    pub fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        // Enter was pressed for something else.
        self.error = self.hold.take().map(|_| CHANGED.into());
        self.needs_save();
    }

    pub fn needs_save(&mut self) {
        self.dirty = true;
        self.delivery = Delivery::Editing;
        self.refused = None;
    }

    pub fn discard_if_clean(&mut self) {
        if !self.dirty
            && !self.pending()
            && self.hold.is_none()
            && self.error.is_none()
            && self.missing.is_none()
            && self.note.is_none()
            && matches!(self.delivery, Delivery::Editing)
        {
            *self = Self::default();
        }
    }

    /// A message takes the draft that it names with it, so the first load after the connection broke can tell whether
    /// it arrived.
    fn settle(&mut self, prompt: &Prompt) {
        if matches!(self.delivery, Delivery::Unanswered(_)) {
            if self.stored.prompt != *prompt {
                if self.matches(&self.stored.prompt) {
                    self.delivery = Delivery::Editing;
                }
            } else if !prompt.is_empty() {
                self.keep_unanswered();
            }
        }
    }

    /// The daemon has this now. Each part that is news is joined with what was changed here since the last news.
    fn take(&mut self, news: &Kept) {
        if self.sending().is_some() {
            // The message may remove it. The next load is answered after that.
            self.loaded = false;
            return;
        }
        if self.stored == *news {
            return;
        }
        let before = self.kept();
        // A message without an answer may never have arrived, so all of it counts as written here.
        let was = match self.delivery {
            Delivery::Unanswered(_) => Kept::default(),
            _ => self.stored.clone(),
        };
        let sent = self.saving.as_ref().or(self.lost.as_ref());
        let known = |same: fn(&Kept, &Kept) -> bool| {
            same(&self.stored, news) || sent.is_some_and(|sent| same(sent, news))
        };
        let same_text = known(|a, b| a.prompt.text == b.prompt.text);
        let same_pictures = known(|a, b| a.prompt.pictures == b.prompt.pictures);
        let same_worktree = known(|a, b| a.worktree == b.worktree);
        let (mine, theirs) = (&before.prompt.text, &news.prompt.text);
        let passive =
            (sent.is_none() || mine == theirs) && before.prompt == was.prompt && !self.pending();
        if !same_pictures {
            self.arrange(|tiles| merge(tiles, &was.prompt.pictures, &news.prompt.pictures));
        }
        // As pictures finish uploading elsewhere, the same tags can come with a different set of pictures.
        if !same_pictures && passive {
            self.text = theirs.as_str().into();
        } else if !same_text && mine != theirs {
            let pictures = self.tiles.iter().map(Tile::picture);
            let theirs = follow(&news.prompt, pictures);
            self.text = if *mine == was.prompt.text {
                theirs.as_str().into()
            } else {
                join(&theirs, &self.text.to_string()).as_str().into()
            };
        }
        // Nobody can join these two, so what was chosen here since then stays.
        if !same_worktree && self.worktree == was.worktree {
            self.worktree = news.worktree;
        }
        if self.kept() != before {
            self.changed();
        }
        self.saved(news.clone());
    }

    fn saved(&mut self, kept: Kept) {
        self.stored = kept;
        self.refused = None;
        self.settle_dirty();
    }

    pub fn settle_dirty(&mut self) {
        self.dirty =
            self.saving.is_some() || !self.is_kept(&self.stored) || !self.returned.is_empty();
    }

    fn prepend(&mut self, prompt: &Prompt) {
        if self.sending().is_some() {
            self.returned = combine(prompt, &self.returned);
            self.dirty = true;
        } else {
            self.arrange(|tiles| put_first(tiles, &prompt.pictures));
            if !prompt.text.is_empty() {
                self.text = Rope::from(join(&prompt.text, &self.text.to_string()).as_str());
            }
            self.changed();
        }
    }

    pub fn append(&mut self, prompt: &Prompt) {
        if self.sending().is_some() {
            self.returned = combine(&self.returned, prompt);
            self.dirty = true;
        } else {
            self.text = Rope::from(join(&self.text.to_string(), &prompt.text).as_str());
            self.changed();
        }
    }

    fn can_save(&self) -> bool {
        // A lost reply may mean the daemon already accepted and removed the draft.
        self.dirty
            && self.loaded
            && self.saving.is_none()
            && matches!(self.delivery, Delivery::Editing | Delivery::Refused(_))
    }

    fn begin(
        &mut self,
        place: Place,
        config: Config,
        worktree: bool,
        approach: Option<Approach>,
        view: AgentView,
    ) -> Option<Call> {
        if self.text.len() > MAX_TEXT {
            return None;
        }
        let prompt = self.prompt();
        if self.pending() || prompt.is_blank() {
            return None;
        }
        let request = match self.delivery {
            Delivery::Editing => RequestId::new_v4(),
            Delivery::Sending(_) => return None,
            Delivery::Refused(id) | Delivery::Unanswered(id) => id,
        };
        self.delivery = Delivery::Sending(request);
        let last = self.saving.as_ref().or(self.lost.as_ref());
        let was = last.unwrap_or(&self.stored).prompt.clone();
        Some(match place {
            Place::Thread(thread) => Call::Send {
                by: None,
                request,
                thread,
                account: config.account,
                was,
                prompt,
            },
            Place::NewIn(project) if view != AgentView::Native => Call::StartInteractive {
                request,
                project,
                config,
                was,
                prompt,
                worktree,
                approach,
            },
            Place::NewIn(project) => Call::Start {
                request,
                project,
                config,
                was,
                prompt,
                worktree,
                approach,
            },
        })
    }
}

pub(super) fn composing(field: &Entity<InputState>, window: &mut Window, cx: &mut App) -> bool {
    field.update(cx, |input, cx| {
        input.marked_text_range(window, cx).is_some()
    })
}

fn extend(first: &mut Vec<Picture>, rest: impl Iterator<Item = Picture>) {
    for p in rest {
        if !first.iter().any(|other| other.id == p.id) {
            first.push(p);
        }
    }
}

fn find(mut all: impl Iterator<Item = Option<Picture>>, id: PictureId) -> Option<usize> {
    all.position(|picture| picture.is_some_and(|p| p.id == id))
}

/// Its text when its pictures are among these.
fn follow(prompt: &Prompt, all: impl Iterator<Item = Option<Picture>> + Clone) -> String {
    let pictures = prompt.pictures.iter();
    let places: Vec<_> = pictures.map(|p| find(all.clone(), p.id)).collect();
    retag(&prompt.text, &places)
}

pub(super) fn combine(first: &Prompt, second: &Prompt) -> Prompt {
    let mut pictures = first.pictures.clone();
    extend(&mut pictures, second.pictures.iter().copied());
    let second = follow(second, pictures.iter().copied().map(Some));
    Prompt {
        text: join(&first.text, &second),
        pictures,
    }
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
        if let DraftNews::Kept(id, result) = news {
            return self.kept_unsent(*id, result, window, cx);
        }
        let here = self.place() == Some(place);
        let translates = self.translates(place);
        let Some(local) = self.local.get_mut(&place) else {
            return;
        };
        let before = local.draft.revision;
        if let DraftNews::Changed(kept)
        | DraftNews::Loaded(Ok(Reply::Draft(kept)))
        | DraftNews::Saved(Ok(Reply::Draft(kept))) = news
            && local.draft.stored != *kept
        {
            local.put_back();
        }
        let draft = &mut local.draft;
        match news {
            DraftNews::Changed(kept) => draft.take(kept),
            DraftNews::Loaded(result) => {
                draft.loading = false;
                if matches!(result, Err(CallFailed::Unanswered)) {
                    return;
                }
                draft.loaded = true;
                if let Ok(Reply::Draft(kept)) = result {
                    if draft.lost.as_ref() == Some(kept) {
                        draft.saved(kept.clone());
                    }
                    draft.settle(&kept.prompt);
                    draft.take(kept);
                }
                draft.lost = None;
            }
            DraftNews::Saved(Ok(Reply::Draft(kept))) => {
                draft.take(kept);
                draft.saving = None;
                draft.settle_dirty();
            }
            DraftNews::Saved(Ok(_)) => {
                if let Some(kept) = draft.saving.take() {
                    draft.saved(kept);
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
            DraftNews::Kept(..) => {}
            DraftNews::Sent(result) => return self.sent(place, result, window, cx),
        }
        if !here {
            if !translates {
                draft.discard_if_clean();
            }
        } else {
            if draft.revision != before {
                self.check_tile_focus(window, cx);
                self.restore_field(window, cx);
            }
            self.refresh(window, cx);
            if matches!(news, DraftNews::Loaded(_)) {
                self.recover_signed_in(window, cx);
            }
        }
        if !here || self.debounce.is_none() {
            self.sync_draft(place, cx);
        }
        self.close_if_saved(window, cx);
    }

    pub(super) fn edit(
        &mut self,
        place: Place,
        text: Rope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = self.local.entry(place).or_default();
        local.draft.edit(text);
        let due = local.draft.overdue && local.draft.saving.is_some();
        if let Some(history) = &mut local.history {
            history.waits = false;
        }
        self.clear.first = None;
        self.sync_settings(window, cx);
        self.forget_refusal();
        cx.notify();
        if matches!(self.close, Close::Waiting { .. }) {
            return self.sync_draft(place, cx);
        }
        if due || self.debounce.is_some() {
            return;
        }
        self.debounce = Some(cx.spawn(async move |this, cx| {
            let pause = Duration::from_millis(500);
            cx.background_executor().timer(pause).await;
            let _ = this.update(cx, |this, cx| {
                this.debounce = None;
                if let Some(local) = this.local.get_mut(&place) {
                    local.draft.overdue = local.draft.saving.is_some();
                    if local.draft.can_save() {
                        local.draft.settle_dirty();
                    }
                }
                this.sync_draft(place, cx);
            });
        }));
    }

    pub(super) fn sync_draft(&mut self, place: Place, cx: &mut Context<Self>) {
        let here = self.place() == Some(place);
        let local = self.local.entry(place).or_default();
        let seen = local
            .in_worktree(place, self.store.read(cx))
            .filter(|_| !local.draft.is_blank());
        let recalled = local.is_recalled();
        let draft = &mut local.draft;
        if matches!(self.close, Close::Waiting { .. }) {
            draft.keep_unanswered();
        }
        if !draft.loaded && (here || draft.dirty) {
            return self.load_draft(place, cx);
        }
        if recalled || !draft.can_save() {
            return;
        }
        let bytes = draft.text.len();
        if bytes > MAX_TEXT {
            return self.not_saved(place, too_long(bytes), cx);
        }
        draft.worktree = draft.worktree.or(seen);
        let kept = draft.kept();
        let call = Call::SaveDraft {
            place,
            was: draft.stored.prompt.clone(),
            prompt: kept.clone(),
        };
        if self
            .store
            .update(cx, |store, _| store.draft(place, call, DraftNews::Saved))
        {
            draft.overdue = false;
            draft.saving = Some(kept);
        }
    }

    fn not_saved(&mut self, place: Place, why: String, cx: &mut Context<Self>) {
        self.local.entry(place).or_default().draft.refused = Some(why);
        if matches!(self.close, Close::Waiting { .. }) {
            self.refuse(Close::Refused, cx);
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
        if !text.is_empty() {
            self.return_prompt(place, &text.into(), window, cx);
        }
    }

    pub(crate) fn return_prompt(
        &mut self,
        place: Place,
        prompt: &Prompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !prompt.is_empty() {
            self.put_in(place, |draft| draft.prepend(prompt), window, cx);
        }
    }

    pub(super) fn put_in(
        &mut self,
        place: Place,
        change: impl FnOnce(&mut Draft),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = self.local.entry(place).or_default();
        local.put_back();
        let draft = &mut local.draft;
        change(draft);
        if draft.sending().is_none() {
            self.forget_refusal();
            if self.place() == Some(place) {
                // At once: until it is stored, this window alone has it.
                self.debounce = None;
                self.check_tile_focus(window, cx);
                self.restore_field(window, cx);
                self.sync_settings(window, cx);
            }
            self.sync_draft(place, cx);
            cx.notify();
        }
    }

    #[cfg(unix)]
    fn needs_machine(&mut self, place: Place, cx: &mut Context<Self>) -> bool {
        if let Some(local) = self.local.get_mut(&place)
            && local.needs_machine
        {
            local.draft.error = Some("Choose a machine with Start on before sending.".into());
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hybrid(cx) {
            return self.send_hybrid(window, cx);
        }
        if self.read_only(cx) {
            return;
        }
        let Some(place) = self.place() else { return };
        if self.ends_dictation(cx) {
            return;
        }
        #[cfg(unix)]
        if self.needs_machine(place, cx) {
            return;
        }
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
            || self.translates_here()
            || self
                .current()
                .is_none_or(|s| s.draft.locked() || s.configuring)
        {
            return;
        }
        let bytes = self.field.read(cx).text().len();
        if bytes > MAX_TEXT {
            self.local.entry(place).or_default().draft.error = Some(too_long(bytes));
            cx.notify();
            return;
        }
        self.slash.reset();
        if self.move_to_answer(window, cx) {
            return;
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        if let Some(why) = draft.limit() {
            draft.error = Some(why);
            cx.notify();
            return;
        }
        let has_tiles = !draft.tiles.is_empty();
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
            } else if bytes > 0 || has_tiles {
                self.configure(config, true, window, cx);
            }
            return;
        }
        if !self.translate_for_send(place, config.clone(), window, cx) {
            self.send_after_translate(place, config, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(super) fn send_after_translate(
        &mut self,
        place: Place,
        config: Config,
        cx: &mut Context<Self>,
    ) {
        if self.read_only_at(place, cx) {
            return;
        }
        let draft = &mut self.local.entry(place).or_default().draft;
        if draft.pending() {
            draft.hold = Some(Hold::Native(config));
            self.save_tiles(place, cx);
        } else {
            self.submit(place, config, cx);
        }
    }

    pub(super) fn release_hold(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = &mut self.local.entry(place).or_default().draft;
        if draft.pending() {
            return;
        }
        let Some(hold) = draft.hold.take() else {
            return;
        };
        if let Some(why) = draft.limit() {
            draft.error = Some(why);
            return;
        }
        match hold {
            Hold::Native(config) => self.submit(place, config, cx),
            Hold::Hybrid(instance) => {
                if self.place() == Some(place)
                    && self.owner(cx).is_some_and(|o| o.instance == instance)
                    && self.can_submit(cx)
                {
                    self.submit_hybrid(window, cx);
                } else {
                    self.local.entry(place).or_default().draft.error = Some(
                        "The terminal changed while saving pictures. Check the draft before sending.".into(),
                    );
                }
            }
        }
    }

    #[cfg(unix)]
    pub(super) fn placement_ok(
        &mut self,
        place: Place,
        config: &Config,
        worktree: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.needs_machine(place, cx) {
            return false;
        }
        let local = self.local.entry(place).or_default();
        if let Some(agent) = &local.placement
            && (local.chosen.as_ref() != Some(config)
                || local.draft.worktree != Some(worktree)
                || !self.store.read(cx).has(bc_proto::Feature::Machines)
                || !self
                    .store
                    .read(cx)
                    .account(config.account)
                    .is_some_and(|a| agent.accepts(a, crate::format::now())))
        {
            local.draft.error = Some(
                "That placement is unavailable. Check the worktree and choose a machine again."
                    .into(),
            );
            cx.notify();
            return false;
        }
        true
    }

    fn submit(&mut self, place: Place, config: Config, cx: &mut Context<Self>) {
        if self.read_only_at(place, cx) {
            return;
        }
        let local = self.local.entry(place).or_default();
        if !self.store.read(cx).foreground {
            local.draft.error = Some(CHANGED.into());
            return cx.notify();
        }
        let worktree = local.in_worktree(place, self.store.read(cx)) == Some(true);
        #[cfg(unix)]
        if !self.placement_ok(place, &config, worktree, cx) {
            return;
        }
        let local = self.local.entry(place).or_default();
        let own = local.history.as_ref().and_then(|h| h.own());
        let approach = local.approach;
        let draft = &mut local.draft;
        let previous = draft.delivery;
        let view = if config.teleport.is_none()
            && matches!(place, Place::NewIn(_))
            && self.store.read(cx).has(bc_proto::Feature::Terminal)
        {
            self.default_view
        } else {
            AgentView::Native
        };
        let Some(mut call) = draft.begin(place, config, worktree, approach, view) else {
            return;
        };
        if matches!(place, Place::NewIn(_)) {
            local.view = Some(view);
        }
        // An old message goes out, and the daemon still has what was being written.
        if let Call::Send { was, .. } | Call::Start { was, .. } | Call::StartInteractive { was, .. } =
            &mut call
            && own == Some(&*was)
        {
            *was = Prompt::default();
        }
        if !self
            .store
            .update(cx, |store, _| store.draft(place, call, DraftNews::Sent))
        {
            draft.delivery = previous;
            draft.error = Some(format!("Not sent. {}", CallFailed::Offline));
        }
        if self.place() == Some(place) {
            self.debounce = None;
            self.clear = Default::default();
            self.sync_status(cx);
        }
    }

    fn sent(
        &mut self,
        place: Place,
        result: &Answered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.place() == Some(place);
        let local = self.local.entry(place).or_default();
        let mut returned = std::mem::take(&mut local.draft.returned);
        let Some(request) = local.draft.sending() else {
            return;
        };
        let mut stored = None;
        if let Ok(Reply::Thread(_) | Reply::Done) = result {
            if !self.unsent.saved() {
                self.unsent.sent(place, &local.draft.prompt());
            }
            let own = local.leave_history();
            if !own.is_empty() && own == local.draft.stored.prompt {
                stored = Some(std::mem::take(&mut local.draft.stored));
            }
            returned = combine(&own, &returned);
        }
        let draft = &mut local.draft;
        match (place, result) {
            (Place::NewIn(_), Ok(Reply::Thread(id))) => {
                self.unsent.started(place, *id);
                *draft = Draft::default();
                let view = local.view;
                self.local.entry(Place::Thread(*id)).or_default().view = view;
                if here {
                    self.show(Some(Showing::Thread(*id)), window, cx);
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
                    // It never goes out under this id again.
                    CallFailed::Refused(e) if e.code == ErrorCode::Gone => Delivery::Editing,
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
                            store.label(account)
                        )
                    }
                    // With what comes back it is another message.
                    CallFailed::Unanswered if returned.is_empty() => {
                        format!("{error} Press Enter to send it again. It is never sent twice.")
                    }
                    CallFailed::Refused(e) if e.code == ErrorCode::Gone => {
                        format!("{error} Press Enter to send it as a new one.")
                    }
                    _ => error.to_string(),
                });
                if returned.is_empty() {
                    self.sync_draft(place, cx);
                }
            }
        }
        self.sync_unsent(cx);
        if !returned.is_empty() {
            let draft = &mut self.local.entry(place).or_default().draft;
            if let Some(stored) = stored {
                draft.worktree = stored.worktree;
                draft.stored = stored;
            }
            let error = draft.error.take();
            self.return_prompt(place, &returned, window, cx);
            self.local.entry(place).or_default().draft.error = error;
        }
        self.close_if_saved(window, cx);
        self.refresh(window, cx);
    }

    pub(super) fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(place) = self.place() else { return };
        let own = self.answer.focus_handle(cx).is_focused(window);
        let draft = &mut self.local.entry(place).or_default().draft;
        if draft.locked() && !own {
            return;
        }
        let pasted = clipboard::paste(cx);
        // A long press repeats words, as in every field, and nothing else.
        if keys::held(cx) && !matches!(pasted, Pasted::Text(_)) {
            return;
        }
        draft.missing = None;
        match pasted {
            Pasted::Text(text) => {
                let target = if own { &self.answer } else { &self.field };
                target.update(cx, |input, cx| {
                    input.replace_text_in_range(None, &text, window, cx)
                });
                self.reveal = Some(target.clone());
            }
            Pasted::Nothing(why) => {
                draft.error = None;
                draft.missing = Some(why);
                cx.notify();
            }
            Pasted::Pictures(sources) if !draft.locked() => {
                self.attach(place, sources, own, window, cx);
            }
            _ => {}
        }
    }

    pub(crate) fn type_in_composer(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_compose(cx) {
            return;
        }
        let key = &event.keystroke;
        if key.key == "space"
            && (in_part(window, context::BUTTON) || in_part(window, context::TILES))
        {
            return;
        }
        let held = key.modifiers;
        let other = if cfg!(target_os = "macos") {
            held.control
        } else {
            held.platform
        };
        if ((held.secondary() && key.key == "v") || (held.shift && key.key == "insert"))
            && !held.alt
            && !other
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
            if self.current().is_some_and(|s| !s.draft.locked()) {
                self.field.update(cx, |input, cx| {
                    input.replace_text_in_range(None, text, window, cx)
                });
            }
        }
    }
}

#[cfg(test)]
mod tests;
