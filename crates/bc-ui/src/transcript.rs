//! What was said and done in the open thread.

pub(crate) mod body;
mod document;
mod draw;
mod failure;
mod find;
mod interaction;
mod links;
mod markdown;
mod peek;
mod printing;
mod rail;
mod reveal;
mod rows;
mod selection;
mod subagents;
mod update;

pub(crate) use document::chunks;
pub(crate) use draw::{DIGITS, SIGN, Text, colours, command, visible_line};
pub(crate) use failure::{SignIn, elsewhere};
pub(crate) use links::{Named, Wish};
pub(crate) use selection::word;

use crate::format::now;
use crate::keys::{self, context};
use crate::previews::{Previews, View};
use crate::store::{Conversation, ConversationEvent, Loaded, Store, StoreEvent};
use crate::theme::{LOW, Messages, Themed as _, column, fonts_version};
use crate::widgets::{self, Focusable as _, Type as _};
use bc_proto::{AccountId, Call, ItemId, Outcome, Reply, RequestId, Status, ThreadId, TurnId};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, FollowMode, InteractiveElement as _,
    IntoElement, ListAlignment, ListState, MouseButton, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    list, prelude::FluentBuilder as _, px,
};
use gpui_component::{scroll::ScrollableElement as _, tooltip::Tooltip};
use printing::Printing;
use rows::{Key, Kind, Model, PartId, Row};
use selection::{Frame, Selection};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

pub struct Transcript {
    store: Entity<Store>,
    open: Option<(Entity<Conversation>, Subscription)>,
    /// The thread, when this is one of its subagents.
    within: Option<(Entity<Conversation>, Subscription)>,
    /// Set while showing a subagent or delegated thread inside the Subagents panel.
    inside: Option<subagents::Inside>,
    /// It is no conversation: it begins at its start, and nothing comes after its end.
    document: bool,
    web_only: bool,
    code: Option<crate::code::Language>,
    lines: Option<(u32, u32)>,
    /// It was out of sight and shows what it had then, until the same pages are here again.
    returning: bool,
    previews: Entity<Previews>,
    _subscriptions: [Subscription; 3],
    focus: FocusHandle,
    rows: Vec<Row>,
    model: Model,
    list: ListState,
    metrics: Option<(f32, f32, usize, Messages)>,
    following: bool,
    cursor: Option<Key>,
    /// The line that a person has just opened, until the start of what it holds is in sight.
    opened: Option<Opened>,
    selection: Selection,
    frame: Rc<Frame>,
    hovered: Option<Key>,
    link: Option<selection::LinkHit>,
    /// The pointer left the window.
    away: bool,
    peek: Option<peek::Peek>,
    /// Somebody wants to see this one, and it is not here yet.
    seeking: Option<ItemId>,
    find: Option<find::Find>,
    /// What was typed there last.
    sought: SharedString,
    refresh: Option<(i64, Task<()>)>,
    horizontal: HashMap<Key, Pixels>,
    parsing: HashMap<ItemId, Task<()>>,
    /// The output that is in sight while its program goes on.
    printing: HashMap<PartId, Printing>,
    loading: Option<Task<()>>,
    unseen: bool,
    seeing: Option<(TurnId, Task<()>)>,
    seen: Option<TurnId>,
    clock: widgets::Clock,
    rail: rail::Rail,
}

#[derive(Clone, Copy)]
struct Opened {
    /// The last of its rows, with the height that this had.
    line: Key,
    height: Pixels,
    /// What came below it and all that it showed.
    next: Option<Key>,
}

pub enum TranscriptEvent {
    /// A failure offers another account.
    PickAccount,
    /// Another one offers to sign in to this one.
    SignIn(AccountId),
    /// The message goes back into the composer.
    TakeBack(RequestId),
    /// One of those that this item has.
    Picture(ItemId, usize),
    /// One of a message that is not in the thread yet.
    Pending(Vec<bc_proto::Picture>, usize),
    Subagent(ItemId),
    /// A text that one of the rows names, with as much of its path as it has.
    File(Named),
    /// Escape: back to the composer.
    Leave,
}

/// The find bar opened or closed.
pub struct Finding;

impl EventEmitter<TranscriptEvent> for Transcript {}
impl EventEmitter<Finding> for Transcript {}

impl Transcript {
    pub fn new(
        store: Entity<Store>,
        previews: Entity<Previews>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let active = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.rest(cx);
            }
            cx.notify();
        });
        let changed = cx.subscribe(&store, |this, _, event: &StoreEvent, cx| {
            if *event == StoreEvent::Features {
                cx.notify();
                return;
            }
            if this.open.is_none() {
                return;
            }
            match event {
                StoreEvent::Accounts => {
                    this.account_info(cx);
                    this.rebuild(cx);
                }
                StoreEvent::Threads => {
                    let unseen = this.unseen;
                    this.thread_info(cx);
                    if unseen != this.unseen {
                        cx.notify();
                    }
                }
                _ => {}
            }
        });
        let list = ListState::new(0, ListAlignment::Top, px(2100.));
        list.set_follow_mode(FollowMode::Tail);
        let rail = rail::Rail::new(cx);
        Self {
            store,
            open: None,
            within: None,
            inside: None,
            document: false,
            web_only: false,
            code: None,
            lines: None,
            returning: false,
            _subscriptions: [
                active,
                changed,
                cx.observe(&previews, |_, _, cx| cx.notify()),
            ],
            previews,
            focus: cx.focus_handle(),
            list,
            rows: vec![],
            model: Model::default(),
            metrics: None,
            following: true,
            cursor: None,
            opened: None,
            selection: Selection::default(),
            frame: Rc::default(),
            hovered: None,
            link: None,
            away: false,
            peek: None,
            seeking: None,
            find: None,
            sought: SharedString::default(),
            refresh: None,
            horizontal: HashMap::new(),
            parsing: HashMap::new(),
            printing: HashMap::new(),
            loading: None,
            unseen: false,
            seeing: None,
            seen: None,
            clock: widgets::Clock::default(),
            rail,
        }
    }

    pub fn show(&mut self, conversation: Option<Entity<Conversation>>, cx: &mut Context<Self>) {
        if self.conversation() == conversation.as_ref() {
            return;
        }
        self.forget_find(cx);
        self.open = None;
        self.returning = false;
        if let Some(open) = conversation {
            self.listen(open, cx);
        }
        self.model = Model::default();
        self.list.splice(0..self.rows.len(), 0);
        self.rows.clear();
        self.hovered = None;
        self.link = None;
        self.peek = None;
        self.refresh = None;
        self.horizontal.clear();
        self.cursor = None;
        self.selection = Selection::default();
        self.seen = None;
        self.seeing = None;
        self.loading = None;
        self.parsing.clear();
        self.printing.clear();
        self.rail.clear(cx);
        self.account_info(cx);
        self.thread_info(cx);
        self.begin(cx);
        if let Some(open) = self.conversation() {
            if matches!(open.read(cx).loaded(), Loaded::Not) {
                self.loading = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let _ = view.update(cx, |this, cx| {
                        this.loading = None;
                        cx.notify();
                    });
                }));
            } else {
                self.changed(&ConversationEvent::Reset, cx);
            }
        }
    }

    /// An unnamed Markdown document has no folder in which to look up files.
    pub fn read(
        &mut self,
        document: Entity<Conversation>,
        named: Option<&Named>,
        cx: &mut Context<Self>,
    ) {
        self.document = true;
        self.web_only = named.is_none();
        self.focus = self.focus.clone().tab_stop(named.is_none());
        if let Some(named) = named.filter(|n| !links::is_document(&n.path)) {
            self.code = Some(crate::code::Language::file(&named.path));
            self.lines = named.lines;
        }
        self.list.set_follow_mode(FollowMode::Normal);
        self.show(Some(document), cx);
    }

    fn links(&self, cx: &App) -> links::Allowed {
        if self.web_only {
            links::Allowed::Web
        } else if self.store.read(cx).has(bc_proto::Feature::File) {
            links::Allowed::All
        } else {
            links::Allowed::NoFiles
        }
    }

    pub fn go_to_lines(&mut self, lines: (u32, u32), cx: &mut Context<Self>) -> bool {
        if !(1..=self.rows.len()).contains(&(lines.0 as usize)) {
            return false;
        }
        self.lines = Some(lines);
        self.cursor = None;
        self.file_start();
        cx.notify();
        true
    }

    fn file_start(&self) {
        let first = self.lines.map_or(1, |(first, _)| first as usize);
        self.list.scroll_to(gpui::ListOffset {
            item_ix: first.min(self.rows.len()).saturating_sub(4),
            offset_in_item: px(0.),
        });
    }

    /// Where whoever opens it wants to be.
    fn begin(&mut self, cx: &mut Context<Self>) {
        match self.document {
            true => self.home(cx),
            false => self.go_to_end(cx),
        }
    }

    /// Nobody looks at it.
    pub fn rest(&mut self, cx: &mut Context<Self>) {
        self.seeing = None;
        self.link = None;
        self.peek = None;
        self.selection.release();
        self.clock.set(None, cx);
    }

    fn conversation(&self) -> Option<&Entity<Conversation>> {
        self.open.as_ref().map(|(entity, _)| entity)
    }

    fn account_info(&mut self, cx: &App) {
        let store = self.store.read(cx);
        let accounts = store.accounts();
        self.model.names = accounts
            .map(|a| (a.id, (store.label(a), a.agent.clone())))
            .collect();
        self.model.sign_ins = store.accounts().map(|a| (a.id, store.sign_in(a))).collect();
    }

    fn thread_info(&mut self, cx: &App) {
        let thread = self
            .conversation()
            .and_then(|open| self.store.read(cx).thread(open.read(cx).thread()));
        self.unseen = thread.is_some_and(|t| t.unseen);
        if !self.unseen {
            self.seeing = None;
        }
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if self.cursor.is_none() {
            self.cursor = self.visible_cursor(true);
            cx.notify();
        }
    }

    pub fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        self.seeking = None;
        self.rail.cancel_seek();
        let distance = (self.list.viewport_bounds().size.height - px(42.)).max(px(1.));
        self.list.scroll_by(if down { distance } else { -distance });
        self.cursor = None;
        cx.notify();
    }

    pub fn go_to_end(&mut self, cx: &mut Context<Self>) {
        self.seeking = None;
        self.rail.cancel_seek();
        match self.document {
            true => self.list.scroll_to_end(),
            false => self.list.set_follow_mode(FollowMode::Tail),
        }
        self.cursor = None;
        cx.notify();
    }

    /// The turn of this call is over. It may go on for hours, so it counts minutes.
    fn left_running(&self, call: Key, cx: &App) -> bool {
        let Key::Call(id) = call else {
            return false;
        };
        let open = self.conversation().map(|open| open.read(cx));
        let turns = open.and_then(|open| Some(&open.transcript()?.page.turns));
        let turn = turns.and_then(|turns| turns.iter().rfind(|t| t.id.0 < id.0));
        turn.is_some_and(|turn| turn.end.is_some())
    }

    fn after_draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.store.read(cx).foreground {
            return self.rest(cx);
        }
        let following = self.list.is_following_tail();
        if self.following != following {
            self.following = following;
            cx.notify();
        }
        self.reveal_opened(cx);
        self.look_at_output(cx);
        self.look(cx);
        self.bring_into_sight(cx);
        self.sync_rail_after_draw(window, cx);
        if self.cursor.is_none()
            && self.focus.is_focused(window)
            && let Some(key) = self.visible_cursor(true)
        {
            self.cursor = Some(key);
            cx.notify();
        }
        if self.list.logical_scroll_top().item_ix < 8
            && let Some(open) = self.conversation()
        {
            open.update(cx, |open, cx| open.load_older(cx));
        }
        let active = window.is_window_active();
        let seconds = self.visible().filter_map(|(row, _)| match &row.kind {
            Kind::Call {
                status: Status::Running,
                inside,
                ..
            } => {
                let minutes = inside.is_none() && self.left_running(row.key, cx);
                Some(if minutes { 60 } else { 1 })
            }
            _ => None,
        });
        let counting = seconds.min().filter(|_| active);
        self.clock.set(counting.map(Duration::from_secs), cx);
        self.hover(window.mouse_position(), window, cx);
        self.peek(window, cx);
        let changes = self.visible().filter_map(|(row, _)| match row.kind {
            Kind::Failure { refresh, .. } => refresh,
            _ => None,
        });
        let refresh = changes.min().filter(|_| active);
        if self.refresh.as_ref().map(|(at, _)| *at) != refresh {
            self.refresh = refresh.map(|at| {
                let wait = Duration::from_millis(at.saturating_sub(now()).max(0) as u64);
                let timer = cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = view.update(cx, |this, cx| {
                        this.refresh = None;
                        this.rebuild(cx);
                    });
                });
                (at, timer)
            });
        }
        let turn = self.visible_end(window, cx);
        if self.seeing.as_ref().map(|(id, _)| *id) == turn {
            return;
        }
        self.seeing = turn.map(|id| {
            let timer = cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = view.update_in(cx, |this, window, cx| {
                    if let Some(open) = this.conversation()
                        && this.visible_end(window, cx) == Some(id)
                    {
                        let thread = open.read(cx).thread();
                        this.mark_seen(thread, id, cx);
                    }
                    this.seeing = None;
                });
            });
            (id, timer)
        });
    }

    fn mark_seen(&mut self, thread: ThreadId, turn: TurnId, cx: &mut Context<Self>) {
        self.seen = Some(turn);
        let reply = self
            .store
            .update(cx, |store, _| store.call(Call::Seen { thread, turn }));
        cx.spawn(async move |view, cx| {
            if !matches!(reply.await, Ok(Reply::Done)) {
                let _ = view.update(cx, |this, _| {
                    if this.seen == Some(turn) {
                        this.seen = None;
                    }
                });
            }
        })
        .detach();
    }

    fn visible_end(&self, window: &Window, cx: &App) -> Option<TurnId> {
        if !self.unseen
            || !self.store.read(cx).foreground
            || !window.is_window_active()
            || !self.parsing.is_empty()
        {
            return None;
        }
        let turns = &self.conversation()?.read(cx).transcript()?.page.turns;
        let turn = turns.iter().rev().find(|turn| turn.end.is_some())?;
        let failed = matches!(turn.end.as_ref()?.outcome, Outcome::Failed(_));
        // The bounds come from sums over the whole list, which are not exact.
        let bottom = self.list.viewport_bounds().bottom() + px(1.);
        let shown = self.visible().any(|(row, bounds)| {
            bounds.bottom() < bottom
                && match (row.key, &row.kind) {
                    (Key::Footer(id), _) => id == turn.id && !failed,
                    (Key::Failure(id, _), Kind::Failure { last, .. }) => id == turn.id && *last,
                    _ => false,
                }
        });
        (shown && self.seen != Some(turn.id)).then_some(turn.id)
    }
}

impl Transcript {
    /// Floats over the conversation, at the right edge of its column.
    fn jump(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = cx.palette();
        let hover = p.fill;
        let button = div()
            .id("go-to-end")
            .debug_selector(|| "go-to-end".into())
            .size(px(LOW))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .block_mouse_except_scroll()
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .hover(move |s| s.bg(hover))
            .focus_stop(cx)
            .tooltip(|window, cx| Tooltip::new("Go to the end").build(window, cx))
            .child(widgets::icon("icons/arrow-down.svg", 16., p.text_2))
            .on_click(cx.listener(|this, _, _, cx| this.go_to_end(cx)));
        let row = div().w_full().max_w(px(column(cx))).flex().justify_end();
        div()
            .absolute()
            .bottom(px(8.))
            .left_0()
            .right_0()
            .px(px(16.))
            .flex()
            .justify_center()
            .child(row.child(button))
    }
}

impl Render for Transcript {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.previews
            .update(cx, |cache, cx| cache.begin(View::Transcript, window, cx));
        let metrics = (
            window.scale_factor(),
            column(cx),
            fonts_version(),
            Messages::now(cx),
        );
        if self
            .metrics
            .replace(metrics)
            .is_some_and(|previous| previous != metrics)
        {
            self.list.remeasure();
        }
        self.frame = Rc::default();
        self.selection.resolve(&self.rows);
        self.sync_rail_before_draw(window, cx);
        cx.defer_in(window, |this, window, cx| this.after_draw(window, cx));
        let empty = self.empty_outside(cx);
        let label = self
            .conversation()
            .and_then(|open| match open.read(cx).loaded() {
                Loaded::Not if self.loading.is_none() && self.rows.is_empty() => {
                    Some(widgets::waiting("Loading conversation"))
                }
                Loaded::Failed(e) => Some(div().child(e.message.clone())),
                _ => None,
            });
        let list = list(
            self.list.clone(),
            cx.processor(|this, ix, window, cx| this.row(ix, window, cx)),
        )
        .size_full()
        .pb(px(8.));
        let p = cx.palette();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .key_context(context::TRANSCRIPT)
            .read14()
            .text_color(p.text)
            .on_action(cx.listener(|this, _: &keys::Up, _, cx| this.arrow(false, cx)))
            .on_action(cx.listener(|this, _: &keys::Down, _, cx| this.arrow(true, cx)))
            .on_action(cx.listener(|this, _: &keys::First, _, cx| this.home(cx)))
            .on_action(cx.listener(|this, _: &keys::Last, _, cx| this.go_to_end(cx)))
            .on_action(cx.listener(|this, _: &keys::PageUp, _, cx| this.page(false, cx)))
            .on_action(cx.listener(|this, _: &keys::PageDown, _, cx| this.page(true, cx)))
            .on_action(cx.listener(|this, _: &keys::PreviousPrompt, _, cx| {
                this.step_prompt(false, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::NextPrompt, _, cx| {
                this.step_prompt(true, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::Pick, _, cx| this.enter(cx)))
            .on_action(cx.listener(|this, _: &keys::CopyRow, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &keys::CopyText, _, cx| {
                this.copy_selected(cx);
            }))
            .on_action(cx.listener(|_, action: &keys::CopyLink, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(action.0.to_string()));
            }))
            .on_action(cx.listener(|this, _: &keys::Back, window, cx| this.escape(window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::menu))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.mouse_up_out(cx)),
            )
            .map(|d| match empty {
                Some(words) => d.child(
                    div()
                        .debug_selector(|| "no transcript".into())
                        .px(px(20.))
                        .pt(px(16.))
                        .t13()
                        .text_color(p.text_2)
                        .child(words),
                ),
                None => d
                    .child(list)
                    .child(self.drag_listener(cx))
                    .vertical_scrollbar(&self.list),
            })
            .when_some(label, |d, text| {
                let label = div().debug_selector(|| "label".into());
                d.child(label.absolute().top(px(16.)).left(px(16.)).child(text))
            })
            .when(empty.is_none(), |d| d.children(self.inline_rail()))
            .when(!self.following && !self.document && empty.is_none(), |d| {
                d.child(self.jump(cx))
            })
            .children(self.find_bar(window, cx))
            .children(self.peeked(window, cx))
    }
}

#[cfg(test)]
mod tests;
