//! The shell of a thread. The daemon runs it and says what its screen shows.

mod boxes;
mod calls;
mod dialog;
mod grid;
mod inks;
mod input;
mod lay;
mod place;
mod select;

use super::*;
use crate::format::counted;
use crate::keys::{self, CopyText, context};
use crate::marks::{Mark, mark};
use crate::shortcuts::{Command, key_of};
use crate::store::{Link, StoreEvent};
use crate::theme::{GUTTER, LOW, Themed as _};
use crate::widgets::{Look, Type as _, action, icon, keycap, keycap_exact, keycap_on_primary};
use bc_proto::ThreadId;
use bc_proto::terminal::{Call, Colors, Cursor, PromptKind, Row, Screen};
use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, KeyContext, MouseButton, ParentElement as _,
    Point, StatefulInteractiveElement as _, Task, div, prelude::FluentBuilder as _, px,
};
use gpui_component::scroll::Scrollbar;
use grid::{Cells, grid};
#[cfg(test)]
pub use lay::LAID;
use place::{Past, Shared};
use select::Selection;
#[cfg(test)]
use select::Spot;
use smol::channel::Sender;

pub const ABOUT: About = About {
    feature: Some(bc_proto::Feature::Terminal),
    tab: Tab::Terminal,
    name: "Terminal",
    icon: "icons/square-terminal.svg",
    key: "Ctrl+Shift+T",
    says: |thread, store| match store.runs_program(thread.thread()) {
        true => Says::Text("●".into()),
        false => Says::Quiet,
    },
    make: make::<Terminal>,
};

#[derive(Debug, PartialEq)]
enum State {
    /// Nobody has said yet whether there is a shell.
    Unknown,
    /// None runs.
    None,
    Starting,
    Up,
    Ended,
    Failed(String),
}

pub(crate) struct HideCheck;

impl gpui::EventEmitter<HideCheck> for Terminal {}

pub struct Terminal {
    id: ThreadId,
    pub(crate) instance: Option<bc_proto::RequestId>,
    inline: Option<(Mark, &'static str)>,
    dialog_scroll: gpui::ScrollHandle,
    dialog_selection: Option<usize>,
    store: Entity<Store>,
    focus: FocusHandle,
    /// As the daemon knows it.
    active: bool,
    state: State,
    screen: Screen,
    past: Past,
    place: Shared,
    cells: Option<Cells>,
    /// As the daemon knows them.
    colors: Option<Colors>,
    selection: Option<Selection>,
    /// What the input method has not finished.
    marked: String,
    /// Beside the button at the bottom.
    notice: Option<SharedString>,
    /// Whether to end the shell with its program. The next press does it, and any other one drops this.
    asked: Option<Subscription>,
    /// Part of a line that the wheel has yet to scroll.
    wheel: f32,
    /// Where the pointer is while its button is down.
    pointer: Option<Point<Pixels>>,
    pulling: Option<Task<()>>,

    /// To ask for the shell, or to start it, as soon as the size is known.
    wants: Option<bool>,
    listening: Option<Task<()>>,
    /// Goes when the last update is on the screen.
    unpainted: Option<Sender<()>>,
    loading: Option<Task<()>>,
    resizing: Option<Task<()>>,
    copying: Option<Task<()>>,
    watching: Vec<Subscription>,
}

impl View for Terminal {
    fn new(
        thread: Entity<Conversation>,
        store: Entity<Store>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: thread.read(cx).thread(),
            instance: None,
            inline: None,
            dialog_scroll: Default::default(),
            dialog_selection: None,
            store,
            focus: cx.focus_handle(),
            active: false,
            state: State::Unknown,
            screen: Screen::default(),
            past: Past::default(),
            place: Shared::default(),
            cells: None,
            colors: None,
            selection: None,
            marked: String::new(),
            notice: None,
            asked: None,
            wheel: 0.,
            pointer: None,
            pulling: None,
            wants: None,
            listening: None,
            unpainted: None,
            loading: None,
            resizing: None,
            copying: None,
            watching: vec![],
        }
    }

    fn shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !shown {
            self.tell_focus(false, cx);
            if self.listening.take().is_some() {
                drop(self.call(Call::Close, cx));
            }
            self.watching.clear();
            self.marked.clear();
            (self.wants, self.asked) = (None, None);
            (self.pointer, self.pulling) = (None, None);
            (self.loading, self.resizing, self.unpainted) = (None, None, None);
            return;
        }
        let focus = &self.focus;
        self.watching = vec![
            cx.subscribe(&self.store, |this, store, event, cx| match event {
                StoreEvent::Link if *store.read(cx).link() == Link::Online => {
                    this.attach(false, cx);
                }
                // Its worktree can have come back.
                StoreEvent::Threads if this.state == State::None => cx.notify(),
                _ => {}
            }),
            cx.on_focus(focus, window, Self::refocus),
            cx.on_blur(focus, window, Self::refocus),
            cx.observe_window_activation(window, Self::refocus),
        ];
        (self.wants, self.notice) = (Some(false), None);
        cx.notify();
    }

    fn opened(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        // The last screen of one that ended stays while somebody looks at it.
        if self.wants.is_some() || !matches!(self.state, State::Up | State::Starting | State::Ended)
        {
            self.attach(true, cx);
        }
    }

    fn copy_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let there = self.selection.is_some();
        if there {
            self.copy(&CopyText, window, cx);
        }
        there
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Terminal {
    pub(crate) fn inline(
        &mut self,
        prompt: Option<PromptKind>,
        check: bool,
        cx: &mut Context<Self>,
    ) {
        let header = prompt
            .map(Self::request)
            .or_else(|| check.then_some((Mark::Working, "Agent busy. Message not sent.")));
        if self.inline != header {
            self.inline = header;
            if header.is_some() {
                // The hidden Hybrid terminal can be waiting for a paint before it takes the next frame.
                self.painted();
                self.reset_dialog();
                self.place.change(|place| place.go_to_end());
                self.selection = None;
            }
            cx.notify();
        }
    }

    pub(crate) fn request(kind: PromptKind) -> (Mark, &'static str) {
        match kind {
            PromptKind::Permission => (Mark::Approval, "Permission requested"),
            PromptKind::Question => (Mark::Question, "Answer requested"),
            PromptKind::Auth => (Mark::Question, "Sign in required"),
        }
    }

    fn heading(
        &self,
        (symbol, label): (Mark, &'static str),
        active: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = cx.palette();
        div()
            .id("terminal-request")
            .debug_selector(|| "terminal request".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(LOW + 4.))
            .px(px(10.))
            .bg(p.raised)
            .child(mark(symbol, cx))
            .child(
                div()
                    .flex_1()
                    .cut()
                    .text_color(symbol.color(p))
                    .child(label),
            )
            .when(!active, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(p.fill_hover))
                    .child(div().t12().child(if symbol == Mark::Working {
                        "Focus terminal"
                    } else {
                        "Focus"
                    }))
                    .child(keycap_exact(key_of(Command::NextNeedsYou, cx), cx))
                    .on_click(cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
            })
            .when(symbol == Mark::Working, |d| {
                d.child(
                    action("hide terminal check", Look::Ghost, cx)
                        .debug_selector(|| "hide terminal check".into())
                        .child("Hide")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(HideCheck);
                        })),
                )
            })
    }

    /// Keys go to a shell.
    fn is_live(&self) -> bool {
        matches!(self.state, State::Up | State::Starting)
    }

    fn is_active(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.is_window_active()
    }

    /// The cursor shows whether keys go there.
    fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_focus(self.is_active(window), cx);
        cx.notify();
    }

    fn selects(&self) -> bool {
        self.pointer.is_some()
    }

    fn painted(&mut self) {
        self.unpainted = None;
    }

    fn measured(&mut self, cells: Cells, cx: &mut Context<Self>) {
        self.tell_colors(cx);
        // The prompt notification can arrive before its frame. Resizing the hidden
        // grid in between makes the CLI shorten its options to fit the card.
        if !self.active
            && self.inline.is_some_and(|(mark, _)| mark != Mark::Working)
            && self.screen.frame.dialog.is_none()
            && self.state == State::Up
        {
            return;
        }
        let before = self.cells.replace(cells).map(|cells| cells.size);
        let is_new = before != Some(cells.size);
        if is_new {
            self.place.change(|place| {
                place.height = cells.size.rows.into();
                place.follow(&self.screen);
            });
        }
        if self.wants.is_some() {
            self.connect(cx);
        } else if is_new {
            self.resize(cx);
        }
    }

    fn row(&self, line: u64) -> Option<&Row> {
        match line.checked_sub(self.screen.frame.top) {
            Some(at) => self.screen.rows.get(usize::try_from(at).ok()?),
            None => self.past.row(line),
        }
    }

    /// With the line it is in.
    fn cursor(&self) -> Option<(u64, Cursor)> {
        let frame = &self.screen.frame;
        let cursor = frame.cursor.filter(|_| self.state == State::Up)?;
        Some((frame.top.checked_add(cursor.row.into())?, cursor))
    }

    fn say(&mut self, notice: Option<SharedString>, cx: &mut Context<Self>) {
        if self.notice != notice {
            self.notice = notice;
            cx.notify();
        }
    }

    /// The daemon starts nothing in it until a message has brought it back.
    fn is_removed(&self, cx: &App) -> bool {
        let thread = self.store.read(cx).thread(self.id);
        let worktree = thread.and_then(|t| t.worktree.as_ref());
        worktree.is_some_and(|w| w.removed)
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_live() {
            self.attach(self.instance.is_none(), cx);
        }
        self.focus.focus(window, cx);
    }

    /// What stands in the place of the screen, and what the button there says.
    pub fn offers(&self, cx: &App) -> Option<(&str, &str, Option<&'static str>)> {
        if self.instance.is_some() {
            return match &self.state {
                State::None | State::Failed(_) => Some((
                    "Agent terminal unavailable",
                    "Reconnect to the running terminal.",
                    Some("Reconnect"),
                )),
                _ => None,
            };
        }
        Some(match &self.state {
            State::None if self.is_removed(cx) => (
                "The worktree is removed",
                "The next message brings it back.",
                None,
            ),
            State::None => (
                "No shell runs here",
                "It starts in the folder of the thread.",
                Some("Start a shell"),
            ),
            State::Failed(why) => ("The shell did not start", why, Some("Try again")),
            _ => return None,
        })
    }

    fn offer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = cx.palette();
        let (title, body, label) = self.offers(cx)?;
        let color = match self.state {
            State::Failed(_) => p.fault,
            _ => p.text_2,
        };
        let info = div()
            .w(px(420.))
            .max_w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(icon(ABOUT.icon, 48., color))
            .child(div().mt(px(16.)).heading().child(title.to_owned()))
            .child(
                div()
                    .mt(px(8.))
                    .t14()
                    .text_color(p.text_2)
                    .child(body.to_owned()),
            )
            .children(label.map(|label| {
                action("start shell", Look::Primary, cx)
                    .debug_selector(|| "start shell".into())
                    .mt(px(24.))
                    .h(px(40.))
                    .px(px(16.))
                    .child(label)
                    .child(keycap_on_primary("Enter", true, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
            }));
        let offer = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .px(px(24.))
            .child(info);
        Some(offer.into_any_element())
    }

    fn says(&self) -> Option<SharedString> {
        let below = self.place.get().below();
        match (&self.state, &self.notice) {
            (State::Ended, _) if self.instance.is_some() => Some("The agent exited.".into()),
            (State::Ended, _) => Some("The shell ended.".into()),
            _ if self.asked.is_some() => Some("A program runs in it. Once more ends both.".into()),
            (_, Some(notice)) => Some(notice.clone()),
            _ if self.instance.is_some() && below == 0 => {
                Some("Right-click the agent view icon in the header to choose Native.".into())
            }
            _ => (below > 0).then(|| format!("{} below", counted(below, "line")).into()),
        }
    }

    /// It is always there, so that the size does not change with what it says.
    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette();
        let button = |id: &'static str| {
            action(id, Look::Ghost, cx)
                .debug_selector(|| id.into())
                .h(px(LOW))
                .px(px(8.))
                .t12()
        };
        let button = match self.state {
            _ if self.instance.is_some() => None,
            State::Up => Some(
                button("end shell")
                    .child("End shell")
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.keep(cx)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.end(&keys::EndShell, window, cx);
                    })),
            ),
            State::Ended => Some(
                button("new shell")
                    .child("Start a new one")
                    .child(keycap("Enter", cx))
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            ),
            _ => None,
        };
        let quiet = matches!(self.state, State::None | State::Failed(_));
        div()
            .flex_none()
            .h(px(LOW + 4.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .when(!quiet, |d| d.border_t_1().border_color(p.line))
            .t12()
            .text_color(p.text_2)
            .child(div().flex_1().cut().children(self.says()))
            .children(button)
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.load(cx);
        let mut own = KeyContext::default();
        own.add(context::SCREEN);
        if self.is_live() {
            own.add(context::TERMINAL);
        }
        let dialog = self.dialog();
        let card = dialog.is_some() && self.screen.frame.cursor.is_none();
        let active = self.is_active(window);
        let screen = div()
            .debug_selector(|| "screen".into())
            .flex_1()
            .min_h_0()
            .relative()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::menu))
            .on_scroll_wheel(cx.listener(Self::wheel))
            .child(
                div()
                    .size_full()
                    .pt(px(4.))
                    .pl(px(8.))
                    .pr(px(GUTTER))
                    .child(grid(cx.entity())),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(Scrollbar::vertical(&self.place)),
            )
            .children(self.offer(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(own)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(|this, _: &keys::PageUp, _, cx| this.turn(-1, cx)))
            .on_action(cx.listener(|this, _: &keys::PageDown, _, cx| this.turn(1, cx)))
            .on_action(cx.listener(|this, _: &keys::Pick, window, cx| {
                if !keys::held(cx) {
                    this.start(window, cx);
                }
            }))
            .when_some(self.inline, |d, header| {
                let p = cx.palette();
                d.border_1()
                    .border_color(if active { p.focus } else { header.0.color(p) })
                    .rounded(px(crate::theme::CARD))
                    .overflow_hidden()
                    .child(self.heading(header, active, cx))
            })
            .map(|d| {
                if card {
                    self.painted();
                    d.child(self.dialog_body(cx))
                } else {
                    d.child(screen)
                }
            })
            .when_some(dialog, |d, dialog| {
                d.child(self.dialog_controls(dialog, active, cx))
            })
            .when(self.inline.is_none(), |d| d.child(self.bar(cx)))
    }
}

#[cfg(test)]
impl Terminal {
    /// The first line in sight, and what stands at the bottom.
    pub fn sees(&self) -> (u64, String) {
        let says = self.says().unwrap_or_default();
        (self.place.get().lines().start, says.into())
    }

    pub fn failed(&self) -> Option<&str> {
        match &self.state {
            State::Failed(why) => Some(why),
            _ => None,
        }
    }

    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    pub fn text_in_sight(&self) -> String {
        let rows = self
            .place
            .get()
            .lines()
            .filter_map(|line| Some((line, self.row(line)?)));
        let all = Spot { line: 0, column: 0 }..Spot {
            line: u64::MAX,
            column: 0,
        };
        select::text(&all, rows).trim_end().into()
    }

    pub fn first_cell(&self) -> (Point<Pixels>, Pixels) {
        let cells = self.cells.unwrap();
        (cells.origin, cells.width)
    }
}
