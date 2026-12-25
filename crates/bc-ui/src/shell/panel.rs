use super::*;
use crate::panel::subagents::Subagents;
use crate::panel::{About, Tab};
use crate::theme::{HEIGHT, SIDEBAR};
use bc_proto::ItemId;
use gpui::{AnyView, DragMoveEvent, EmptyView, Pixels, SharedString, Stateful, StyleRefinement};
use gpui_component::tooltip::Tooltip;

/// With less room than this the panel takes the place of the conversation.
const ROOM: f32 = 960.;
/// What the conversation keeps, and the least and the first width of the panel.
const CONVERSATION: f32 = 480.;
const LEAST: f32 = 360.;
pub(super) const FIRST: f32 = 480.;

/// The border between the two, while it is dragged.
struct Edge;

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
                    if s.panel.ask(cx) {
                        cx.notify();
                    }
                })
            });
        }
        self.panel.show(tab, thread, window, cx);
        self.panel.ask(cx);
        self.rest_covered(window, cx);
        cx.notify();
    }

    pub(super) fn open_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.read(cx).thread().is_none() {
            return;
        }
        self.show_tab(Some(tab), window, cx);
        self.overlay = false;
        self.take_focus(window, cx);
        self.panel.pushed = false;
    }

    pub(super) fn open_subagent(
        &mut self,
        id: ItemId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab(Tab::Subagents, window, cx);
        let view = self.panel.made().map(|made| made.view().downcast());
        if let Some(Ok(view)) = view {
            view.update(cx, |view: &mut Subagents, cx| view.open(id, window, cx));
        }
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

    /// For what shows in the conversation.
    pub(super) fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.covered(window) {
            self.show_tab(None, window, cx);
        }
    }

    /// And remembers from where.
    fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !in_part(window, context::PANEL) {
            // The composer has more to do than to take the focus.
            let from = window.focused(cx);
            self.panel.from = from.filter(|_| !in_part(window, context::COMPOSER));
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
            Some(from) => from.focus(window, cx),
            None => self.focus_main(window, cx),
        }
    }

    /// After the room for the conversation changed. When the panel covers what has the focus it takes it, and gives it
    /// back with the place.
    pub(super) fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let inside = in_part(window, context::PANEL);
        if !self.covered(window) {
            if std::mem::take(&mut self.panel.pushed) && inside {
                self.leave_panel(window, cx);
            }
        } else if !inside && !in_part(window, context::SIDEBAR) && self.layer.is_none() {
            self.take_focus(window, cx);
            self.panel.pushed = true;
        }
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
            .child(icon(about.icon, 16., ink))
            .when(named, |d| {
                d.gap(px(6.)).child(div().cut().child(about.name))
            })
            // The names of the others give way in a narrow panel.
            .when(named && !shown, |d| d.flex_shrink_1().min_w_0())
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
        let some = |(about, says): &(&About, Option<SharedString>)| {
            about.tab != Tab::Subagents || says.is_some()
        };
        self.panel.tabs().filter(some).map(move |(about, says)| {
            self.tab_button(about, says, false, cx)
                .tooltip(move |window, cx| {
                    Tooltip::new(format!("{} ({})", about.name, about.key)).build(window, cx)
                })
                .on_click(cx.listener(move |s, _, window, cx| {
                    if s.panel.tab() == Some(about.tab) {
                        s.close_panel(window, cx);
                    } else {
                        s.open_tab(about.tab, window, cx);
                    }
                }))
        })
    }

    pub(super) fn side(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let view = self.panel.made()?.view();
        let p = cx.palette();
        let tabs = self.panel.tabs().map(|(about, says)| {
            self.tab_button(about, says, true, cx)
                .on_click(cx.listener(move |s, _, window, cx| s.open_tab(about.tab, window, cx)))
        });
        let close = action("close-panel", Look::Ghost, cx)
            .debug_selector(|| "close panel".into())
            .px(px(8.))
            .ml_auto()
            .child(icon("icons/close.svg", 16., p.text_2))
            .tooltip(|window, cx| Tooltip::new("Close").build(window, cx))
            .on_click(cx.listener(|s, _, window, cx| s.close_panel(window, cx)));
        let row = div()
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
            .children(tabs)
            .child(close);
        let panel = div()
            .debug_selector(|| "panel".into())
            .key_context(context::PANEL)
            .relative()
            .h_full()
            .flex()
            .flex_col()
            // Whoever uses it keeps the focus in it.
            .capture_any_mouse_down(cx.listener(|s, _, _, _| s.panel.pushed = false))
            .child(row)
            .child(div().flex_1().min_h_0().child(AnyView::cached(
                view,
                StyleRefinement::default().size_full(),
            )));
        let Some(width) = self.beside(window) else {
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
            // It leaves the focus where it is.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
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
