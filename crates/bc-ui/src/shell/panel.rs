use super::*;
use crate::format::has_drive;
use crate::panel::changes::Changes;
use crate::panel::reader::Reader;
use crate::panel::subagents::Subagents;
use crate::panel::{About, Says, Tab};
use crate::theme::{HEIGHT, SIDEBAR};
use crate::transcript::{Named, Wish};
use crate::widgets::beside_menu;
use bc_proto::{Call, FileKind, ItemId, Reply};
use gpui::{DragMoveEvent, EmptyView, Pixels, SharedString, Stateful, canvas};
use gpui_component::tooltip::Tooltip;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

/// With less room than this the panel takes the place of the conversation.
const ROOM: f32 = 960.;
/// What the conversation keeps, and the least and the first width of the panel.
const CONVERSATION: f32 = 480.;
const LEAST: f32 = 400.;
pub(super) const FIRST: f32 = 540.;
/// In a narrower one only the tab in sight has its name. In one that is narrower than the first, no tab says a count,
/// which the button above it does.
const NAMES: f32 = 800.;
/// The height of the row of tabs.
const TABS: f32 = HEIGHT + 8.;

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

fn file_url(path: &str) -> String {
    const ENCODE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~')
        .remove(b'/');
    if has_drive(path) {
        let (drive, path) = path.split_at(2);
        return format!("file:///{drive}{}", utf8_percent_encode(path, ENCODE));
    }
    format!("file://{}", utf8_percent_encode(path, ENCODE))
}

#[cfg(not(test))]
fn reveal(path: String, cx: &mut App) {
    // With the slashes of the system, because Explorer knows no others.
    let path: std::path::PathBuf = std::path::Path::new(&path).components().collect();
    cx.reveal_path(&path);
}

#[cfg(test)]
pub(super) struct Revealed(pub String);
#[cfg(test)]
impl gpui::Global for Revealed {}
#[cfg(test)]
fn reveal(path: String, cx: &mut App) {
    cx.set_global(Revealed(path));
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

    fn changes(&self) -> Option<Entity<Changes>> {
        self.panel.made_for(Tab::Changes)?.view().downcast().ok()
    }

    pub(super) fn removal(
        &self,
        thread: ThreadId,
        from_tab: bool,
        why: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let here = self.pane.read(cx).showing() == Some(Showing::Thread(thread));
        let seen = from_tab && here && self.panel.tab() == Some(Tab::Changes);
        if here && let Some(changes) = self.changes() {
            changes.update(cx, |view, cx| view.removal(why.filter(|_| seen), cx));
        }
        self.pane.update(cx, |pane, cx| {
            pane.removal(thread, why.filter(|_| !seen), cx)
        });
    }

    pub(super) fn open_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.has(tab) || self.pane.read(cx).thread().is_none() {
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

    pub(super) fn open_subagent(
        &mut self,
        id: ItemId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.store.read(cx).has(Feature::Subagents) {
            let known = self
                .panel
                .thread()
                .and_then(|thread| thread.read(cx).transcript())
                .and_then(|t| bc_proto::Subagent::find(&t.subagents, id));
            if known.is_none() {
                return;
            }
            self.panel.guest = Some(Tab::Subagents);
        }
        let open = |s: &Self, window: &mut Window, cx: &mut Context<Self>| {
            let made = s.panel.made_for(Tab::Subagents);
            if let Some(Ok(view)) = made.map(|made| made.view().downcast()) {
                view.update(cx, |view: &mut Subagents, cx| view.open(id, window, cx));
            }
        };
        // In sight again, the tab would ask for the one that was open.
        if self.panel.tab() != Some(Tab::Subagents) {
            open(self, window, cx);
        }
        self.open_tab(Tab::Subagents, window, cx);
        open(self, window, cx);
    }

    fn beside_file(&self, from: gpui::EntityId, cx: &App) -> Option<String> {
        let view = self.panel.made()?.view().downcast::<Reader>().ok()?;
        view.read(cx).beside(from)
    }

    pub(super) fn open_file(
        &mut self,
        action: &keys::OpenFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.store.read(cx).has(Feature::File) {
            return;
        }
        self.finding_file = None;
        let keys::OpenFile(named, wish, from) = action.clone();
        let Some(thread) = self.pane.read(cx).thread() else {
            return;
        };
        let beside = match from {
            Some(id) => {
                let Some(path) = self.beside_file(id, cx) else {
                    return;
                };
                Some(path)
            }
            None => None,
        };
        if wish == Wish::Open && named.reads() {
            self.show_file(named, beside, window, cx);
            return;
        }
        let call = Call::Find {
            thread: thread.read(cx).thread(),
            path: named.path.to_string(),
            beside: beside.clone(),
        };
        let answer = self.store.update(cx, |store, _| store.call(call));
        self.finding_file = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.pane.read(cx).thread().as_ref() != Some(&thread)
                    || from.and_then(|id| this.beside_file(id, cx)) != beside
                {
                    return;
                }
                if wish == Wish::Path {
                    let path = match answer {
                        Ok(Reply::Found { path, .. }) => path,
                        _ => named.path.to_string(),
                    };
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(path));
                    return;
                }
                match answer {
                    Ok(Reply::Found { path, kind }) => match (wish, kind) {
                        // Elsewhere a folder can be a program, such as `X.app` on a Mac, and to open it runs that.
                        (_, FileKind::Folder) if !cfg!(target_os = "linux") => reveal(path, cx),
                        (_, FileKind::Folder) | (Wish::Open, FileKind::Media) => {
                            cx.open_url(&file_url(&path))
                        }
                        (Wish::Open, FileKind::Text) => {
                            let found = Named {
                                path: path.into(),
                                ..named
                            };
                            this.show_file(found, beside, window, cx);
                        }
                        _ => reveal(path, cx),
                    },
                    Err(_) => this.show_file(named, beside, window, cx),
                    Ok(_) => {}
                }
            });
        }));
    }

    fn show_file(
        &mut self,
        named: Named,
        beside: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reader = |s: &Self| {
            s.panel
                .made_for(Tab::File)?
                .view()
                .downcast::<Reader>()
                .ok()
        };
        // In sight again, the tab would ask for the one that was open.
        let existing = reader(self);
        if existing.is_none() {
            self.open_tab(Tab::File, window, cx);
        }
        if let Some(view) = existing.or_else(|| reader(self)) {
            view.update(cx, |view, cx| view.open(named, beside, window, cx));
        }
        if self.panel.tab() != Some(Tab::File) {
            self.open_tab(Tab::File, window, cx);
        }
    }

    /// This call in the conversation of a subagent.
    pub(super) fn reveal_inside(
        &mut self,
        subagent: ItemId,
        item: ItemId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_subagent(subagent, window, cx);
        let made = self.panel.made_for(Tab::Subagents);
        if let Some(Ok(view)) = made.map(|made| made.view().downcast()) {
            view.update(cx, |view: &mut Subagents, cx| {
                view.reveal(subagent, item, cx)
            });
        }
    }

    /// Opens the tab, goes to it, or closes it from inside.
    pub(super) fn tab_key(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.has(tab) {
            cx.propagate();
        } else if self.panel.tab() == Some(tab) && in_part(window, context::PANEL) {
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

    /// For what shows in the conversation, and for another thread: whoever chooses one wants to see it.
    pub(super) fn uncover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.beside(window).is_none()
            && let Some(tab) = self.panel.tab()
        {
            self.panel.back = Some(tab);
            self.close_panel(window, cx);
        }
    }

    /// And remembers from where.
    fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !in_part(window, context::PANEL) {
            // The composer has more to do than to take the focus.
            let from = self.keyboard(window, cx);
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
            Some(from) => self.go_back(from, window, cx),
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
                self.panel.back = self.panel.tab().or(self.panel.back);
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

    fn tab_button(
        &self,
        id: &str,
        about: &'static About,
        says: Option<SharedString>,
        named: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.palette();
        let shown = self.panel.tab() == Some(about.tab);
        let ink = if shown { p.text } else { p.text_2 };
        let id = format!("{id} {}", about.name);
        action(SharedString::from(id.clone()), Look::Ghost, cx)
            .debug_selector(|| id)
            .when_some(
                about.feature.filter(|_| self.panel.on(about.tab)),
                crate::features::menu,
            )
            .px(px(8.))
            .text_color(ink)
            .when(shown, |d| d.bg(p.selected))
            .tooltip(beside_menu(move |window, cx| {
                Tooltip::new(format!("{} ({})", about.name, keys::called(about.key)))
                    .build(window, cx)
            }))
            .child(icon(about.icon, 16., ink))
            .when(named, |d| {
                let name = div().cut().child(about.name);
                // With no room for its name it keeps its icon.
                d.flex_shrink_1().min_w(px(32.)).gap(px(6.)).child(name)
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
        let tabs = self.panel.tabs();
        let tabs = tabs.filter(|(_, says)| *says != Says::Nothing);
        tabs.map(move |(about, says)| {
            self.tab_button("show", about, says.text(), false, cx)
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
    pub(super) fn tab_row(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let shown = self.panel.about()?;
        let room = self.beside(window).unwrap_or(window.viewport_size().width);
        let names = room >= px(NAMES);
        let p = cx.palette();
        let tabs = self.panel.row().map(|(about, says)| {
            let named = names || about.tab == shown.tab;
            let says = says.text().filter(|_| room >= px(FIRST));
            self.tab_button("tab", about, says, named, cx)
                .on_click(cx.listener(move |s, _, window, cx| s.open_tab(about.tab, window, cx)))
        });
        let tabs = div().flex_1().min_w_0().flex().gap(px(4.)).children(tabs);
        // A terminal takes every other key, so the one that leads out has to be in sight.
        let way = div()
            .debug_selector(|| "way out".into())
            .flex_none()
            .t12()
            .text_color(p.text_3)
            .child(keys::called(shown.key));
        let close = action("close-panel", Look::Ghost, cx)
            .debug_selector(|| "close panel".into())
            .px(px(8.))
            .child(icon("icons/close.svg", 16., p.text_2))
            .tooltip(|window, cx| {
                Tooltip::new(format!("Close ({})", keys::called(shown.key))).build(window, cx)
            })
            .on_click(cx.listener(|s, _, window, cx| s.close_panel(window, cx)));
        let row = div()
            .h(px(TABS))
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
            .child(close);
        Some(row)
    }

    pub(super) fn side(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let made = self.panel.made()?;
        let focus = made.focus_handle(cx);
        // The window knows only after the first frame of a tab in what part its focus is.
        let known = in_part(window, context::PANEL);
        let inside = known || focus.is_focused(window);
        let beside = self.beside(window);
        // It covers a question too.
        let question = match beside {
            Some(_) => None,
            None => self.pane.read(cx).waiting(cx),
        };
        if question.is_some() && inside && !known {
            // The question names a key, unless the tab takes it.
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        let p = cx.palette();
        let panel = div()
            .debug_selector(|| "panel".into())
            .key_context(context::PANEL)
            .relative()
            .h_full()
            .flex()
            .flex_col()
            .child(kept(&self.bars.tabs, TABS, cx))
            .child(place(focus))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(made.view()),
            )
            .children(question.map(|line| div().border_t_1().border_color(p.line).child(line)))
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
