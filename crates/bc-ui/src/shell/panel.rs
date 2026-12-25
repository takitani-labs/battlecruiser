use super::*;
use crate::panel::{About, Tab};
use crate::theme::{HEIGHT, SIDEBAR};
use gpui::{DragMoveEvent, EmptyView, Pixels, SharedString, Stateful, canvas};
use gpui_component::tooltip::Tooltip;

/// With less room than this the panel takes the place of the conversation.
const ROOM: f32 = 960.;
/// What the conversation keeps, and the least and the first width of the panel.
const CONVERSATION: f32 = 480.;
const LEAST: f32 = 360.;
pub(super) const FIRST: f32 = 480.;

/// The border between the two, while it is dragged.
struct Edge;

/// Holds the focus of a tab that draws no place for it, as when it has nothing to show. Without one no key reaches the
/// window. The place that the tab draws comes later and counts. An element that tracks it would be a second stop for Tab.
fn place(focus: FocusHandle) -> impl IntoElement {
    canvas(
        move |_, window, cx| window.set_focus_handle(&focus, cx),
        |_, _, _, _| {},
    )
    .absolute()
}

impl Shell {
    /// As much of that width as fits beside the conversation.
    fn fit(&self, width: Pixels, window: &Window) -> Option<Pixels> {
        let mut room = window.viewport_size().width;
        if self.visible(window) {
            room -= px(SIDEBAR);
        }
        (room >= px(ROOM)).then(|| width.clamp(px(LEAST), room - px(CONVERSATION)))
    }

    pub(super) fn beside(&self, window: &Window) -> Option<Pixels> {
        self.fit(self.panel.width, window)
    }

    /// The panel has the place of the conversation and its composer.
    pub(super) fn covered(&self, window: &Window) -> bool {
        self.panel.made().is_some() && self.beside(window).is_none()
    }

    pub(super) fn show_tab(
        &mut self,
        tab: Option<Tab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = self.pane.read(cx).thread();
        if self.panel.thread() != thread.as_ref() {
            self.panel.listening = thread.as_ref().map(|thread| {
                cx.observe(thread, |s, _, cx| {
                    if s.panel.refresh(cx) {
                        cx.notify();
                    }
                })
            });
        }
        self.panel.show(tab, thread, window, cx);
        self.panel.refresh(cx);
        self.rest_covered(window, cx);
        cx.notify();
    }

    pub(super) fn open_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.read(cx).thread().is_none() {
            return;
        }
        self.show_tab(Some(tab), window, cx);
        self.panel.back = None;
        if let Some(made) = self.panel.made() {
            made.opened(window, cx);
        }
        self.overlay = false;
        self.take_focus(window, cx);
    }

    /// Opens the tab, goes to it, or closes it from inside.
    pub(super) fn tab_key(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.tab() == Some(tab) && in_part(window, context::PANEL) {
            self.close_panel(window, cx);
        } else {
            self.open_tab(tab, window, cx);
        }
    }

    pub(super) fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inside = in_part(window, context::PANEL);
        self.show_tab(None, window, cx);
        if inside {
            self.leave_panel(window, cx);
        }
    }

    /// For what shows in the conversation, or in that of the thread that opens next.
    pub(super) fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.beside(window).is_none() {
            self.close_panel(window, cx);
        }
    }

    /// And remembers from where.
    fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !in_part(window, context::PANEL) {
            // The composer has more to do than to take the focus.
            let from = window
                .focused(cx)
                .filter(|_| !in_part(window, context::COMPOSER));
            let ask = self.pane.read(cx).ask();
            let ask = ask.filter(|_| in_part(window, context::CARD));
            self.panel.from = from.map(|from| (from, ask));
        }
        self.focus_panel(window, cx);
    }

    pub(super) fn focus_panel(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(made) = self.panel.made() {
            made.focus_handle(cx).focus(window, cx);
        }
    }

    fn leave_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.panel.from.take() {
            // Nobody has read another question yet, and it takes a single key as its answer.
            Some((_, Some(ask))) if self.pane.read(cx).ask() != Some(ask) => {
                self.focus_main(window, cx)
            }
            Some((from, _)) => from.focus(window, cx),
            None => self.focus_main(window, cx),
        }
    }

    /// After the room beside the conversation may have changed. The panel goes and comes with it, but covers the
    /// conversation for whoever is in the panel. A dialog gives the focus back first.
    pub(super) fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.beside(window).is_some();
        if self.layer.is_none() && std::mem::replace(&mut self.panel.room, room) != room {
            if room && let Some(tab) = self.panel.back.take() {
                self.show_tab(Some(tab), window, cx);
            } else if !room && !in_part(window, context::PANEL) {
                self.panel.back = self.panel.tab();
                self.show_tab(None, window, cx);
            }
        }
        self.rest_covered(window, cx);
    }

    pub(super) fn rest_covered(&self, window: &Window, cx: &mut Context<Self>) {
        if self.covered(window) {
            self.pane.update(cx, |pane, cx| pane.rest(cx));
        }
    }

    /// In the header of the thread it has no name, and in the row of the panel it has one.
    fn tab_button(
        &self,
        about: &'static About,
        says: Option<SharedString>,
        named: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.palette();
        let shown = self.panel.tab() == Some(about.tab);
        let ink = if shown { p.text } else { p.text_2 };
        let id = format!("{} {}", if named { "tab" } else { "show" }, about.name);
        action(SharedString::from(id.clone()), Look::Ghost, cx)
            .debug_selector(|| id)
            .px(px(8.))
            .text_color(ink)
            .when(shown, |d| d.bg(p.selected))
            .tooltip(move |window, cx| {
                Tooltip::new(format!("{} ({})", about.name, about.key)).build(window, cx)
            })
            .child(icon(about.icon, 16., ink))
            .when(named, |d| {
                // In a narrow panel the names give way, that of the tab in sight last.
                let digits = says.as_ref().map_or(0, |says| says.chars().count());
                d.gap(px(6.))
                    .flex_shrink(if shown { 1. } else { 50. })
                    .min_w(px(44. + 8. * digits as f32))
                    .child(div().cut().child(about.name))
            })
            .children(says.map(|says| {
                div()
                    .flex_none()
                    .t12()
                    .figures()
                    .text_color(p.text_2)
                    .child(says)
            }))
    }

    pub(super) fn tab_buttons(&self, cx: &Context<Self>) -> impl Iterator<Item = Stateful<Div>> {
        self.panel.tabs().map(move |(about, says)| {
            self.tab_button(about, says, false, cx)
                .on_click(cx.listener(move |s, _, window, cx| {
                    if s.panel.tab() == Some(about.tab) {
                        s.close_panel(window, cx);
                    } else {
                        s.open_tab(about.tab, window, cx);
                    }
                }))
        })
    }

    /// What leads from tab to tab and out of the panel.
    fn tab_row(&self, about: &'static About, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let tabs = self.panel.tabs().map(|(about, says)| {
            self.tab_button(about, says, true, cx)
                .on_click(cx.listener(move |s, _, window, cx| s.open_tab(about.tab, window, cx)))
        });
        let tabs = div().flex_1().min_w_0().flex().gap(px(4.)).children(tabs);
        // A terminal takes every other key, so the one that leads out has to be in sight.
        let way = div()
            .debug_selector(|| "way out".into())
            .flex_none()
            .t12()
            .text_color(p.text_3)
            .child(about.key);
        let close = action("close-panel", Look::Ghost, cx)
            .debug_selector(|| "close panel".into())
            .px(px(8.))
            .child(icon("icons/close.svg", 16., p.text_2))
            .tooltip(|window, cx| Tooltip::new(format!("Close ({})", about.key)).build(window, cx))
            .on_click(cx.listener(|s, _, window, cx| s.close_panel(window, cx)));
        div()
            .h(px(HEIGHT + 8.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .border_b_1()
            .border_color(p.line)
            // A click beside the buttons leaves the focus where it is.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .child(tabs)
            .child(way)
            .child(close)
    }

    pub(super) fn side(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let made = self.panel.made()?;
        let focus = made.focus_handle(cx);
        // Before the first frame of the tab, the window does not know yet where its focus is.
        let inside = focus.is_focused(window) || in_part(window, context::PANEL);
        let beside = self.beside(window);
        let p = cx.palette();
        let panel = div()
            .debug_selector(|| "panel".into())
            .key_context(context::PANEL)
            .relative()
            .h_full()
            .flex()
            .flex_col()
            .child(self.tab_row(self.panel.about()?, cx))
            .child(place(focus))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(made.view()),
            )
            // It covers a question too.
            .when(beside.is_none(), |d| {
                let line = self.pane.read(cx).waiting(cx);
                d.children(line.map(|line| div().border_t_1().border_color(p.line).child(line)))
            })
            .when(inside, |d| {
                let ring = div().debug_selector(|| "panel ring".into());
                d.child(ring.absolute().inset_0().border_2().border_color(p.focus))
            });
        let Some(width) = beside else {
            return Some(panel.flex_1().min_w_0());
        };
        let line = p.focus;
        let edge = div()
            .id("edge")
            .group("edge")
            .debug_selector(|| "edge".into())
            .absolute()
            .top_0()
            // Its middle lies on the border.
            .left(px(-5.))
            .w(px(8.))
            .h_full()
            .occlude()
            .cursor_col_resize()
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| EmptyView))
            .child(
                div()
                    .ml(px(4.))
                    .w(px(2.))
                    .h_full()
                    .group_hover("edge", move |s| s.bg(line)),
            );
        let panel = panel
            .flex_none()
            .w(width)
            .border_l_1()
            .border_color(p.line)
            .child(edge)
            .on_drag_move(cx.listener(|s, drag: &DragMoveEvent<Edge>, window, cx| {
                let width = window.viewport_size().width - drag.event.position.x;
                if let Some(width) = s.fit(width, window) {
                    s.panel.width = width;
                    cx.notify();
                }
            }));
        Some(panel)
    }
}
