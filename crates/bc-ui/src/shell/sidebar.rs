use super::*;
use crate::format::{count, counted};
use crate::theme::{BAR, HEIGHT, SIDEBAR, SMALL};
use crate::widgets::{
    Focusable as _, Look, Move, action, button, field, icon, input, keycap, small_ship,
    unless_covered, waiting,
};
use gpui::{AnyView, StatefulInteractiveElement as _, StyleRefinement};
use gpui_component::tooltip::Tooltip;

pub(super) fn notice(cx: &App) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(px(16.))
        .pr(px(12.))
        .py(px(6.))
        .mr(px(1.))
        .border_t_1()
        .border_color(cx.palette().line)
}

impl Shell {
    pub(super) fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value();
        self.threads.update(cx, |list, cx| list.filter(&query, cx));
        cx.notify();
    }

    pub(super) fn set_filter_closed(&mut self, show: bool, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value();
        self.threads
            .update(cx, |list, cx| list.set_filter_closed(&query, show, cx));
        cx.notify();
    }

    pub(super) fn toggle_filter_closed(&mut self, cx: &mut Context<Self>) {
        let show = !self.threads.read(cx).filter_closed;
        self.set_filter_closed(show, cx);
    }

    pub(super) fn pick_row(
        &mut self,
        row: Row,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = self.threads.read(cx);
        if let Some(id) = list.opening(row) {
            self.show(Some(Showing::Thread(id)), keyboard, window, cx);
        } else if let Row::Project(project) = row
            && (!keyboard || !keys::held(cx))
        {
            let fold = !list.layout.folded.contains(&project);
            self.threads
                .update(cx, |list, cx| list.fold(Some(project), fold, cx));
            cx.notify();
        }
    }

    fn move_cursor(&self, direction: Move, cx: &mut Context<Self>) {
        self.threads
            .update(cx, |list, cx| list.move_cursor(direction, cx));
    }

    pub(super) fn heading(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        div()
            .h(px(BAR))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.))
            .child(small_ship(28.))
            .child(
                div()
                    .flex()
                    .when(self.store.read(cx).has(Feature::Continue), |d| {
                        d.child(
                            action("continue", Look::Ghost, cx)
                                .map(|d| crate::features::menu(d, Feature::Continue))
                                .debug_selector(|| "continue".into())
                                .px(px(8.))
                                .child("Continue")
                                .tooltip(unless_covered(|window, cx| {
                                    let text = keys::called("Continue a session, Ctrl+Shift+O");
                                    Tooltip::new(text).build(window, cx)
                                }))
                                .on_click(cx.listener(|s, _, w, cx| s.sessions(w, cx))),
                        )
                    })
                    .child(
                        action("new-thread", Look::Ghost, cx)
                            .debug_selector(|| "new thread".into())
                            .px(px(8.))
                            .child(icon("bc/compose.svg", 16., p.text_2))
                            .child("New thread")
                            .on_click(cx.listener(|s, _, w, cx| s.new_button(w, cx))),
                    ),
            )
    }

    fn search(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let query = self.filter.read(cx).value();
        let list = self.threads.read(cx);
        let filtering = !query.is_empty();
        let closed = list.closed_count();
        let focused =
            self.filter.focus_handle(cx).is_focused(window) || self.show_closed.is_focused(window);
        let show_closed = closed > 0 && (filtering || focused || list.filter_closed);
        let total = if list.filter_closed {
            list.order.len()
        } else {
            list.active_count()
        };
        let fill = p.fill;
        div()
            .flex_none()
            .pl(px(12.))
            .pr(px(12.))
            .pb(px(if filtering || show_closed { 4. } else { 8. }))
            .child(
                field(self.filter.focus_handle(cx).is_focused(window), cx)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(HEIGHT))
                    .px(px(8.))
                    .bg(p.display)
                    .child(icon("icons/search.svg", 16., p.text_3))
                    .child(
                        div()
                            .debug_selector(|| "filter".into())
                            .flex_1()
                            .min_w_0()
                            .child(input(&self.filter, false, cx).t13()),
                    )
                    .child(keycap("Ctrl+K", cx)),
            )
            .when(filtering || show_closed, |d| {
                let on = list.filter_closed;
                d.child(
                    div()
                        .pt(px(4.))
                        .pl(px(8.))
                        .pr(px(2.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .t12()
                        .child(div().figures().text_color(p.text_2).when(filtering, |d| {
                            let label = format!(
                                "{} of {}",
                                count(list.rows.len() as u64),
                                count(total as u64)
                            );
                            d.debug_selector({
                                let label = label.clone();
                                move || format!("filter count {label}")
                            })
                            .child(label)
                        }))
                        .when(show_closed, |d| {
                            d.child(
                                div()
                                    .id("show-closed")
                                    .debug_selector(move || format!("show closed {on}"))
                                    .focus_stop(cx)
                                    .track_focus(&self.show_closed)
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(6.))
                                    .py(px(4.))
                                    .rounded(px(SMALL))
                                    .text_color(if on { p.text } else { p.text_2 })
                                    .hover(move |s| s.bg(fill))
                                    .child(accounts::check(usize::from(on), 1, cx))
                                    .child("Show closed")
                                    .on_click(
                                        cx.listener(|s, _, _, cx| s.toggle_filter_closed(cx)),
                                    ),
                            )
                        }),
                )
            })
    }

    /// Without a project there is one thing to do, and it stands in the middle of the window.
    fn centered(&self, cx: &Context<Self>) -> bool {
        let store = self.store.read(cx);
        let bare = store.projects().next().is_none();
        bare && store.is_known() && store.accounts().any(|a| a.present)
    }

    pub(super) fn footer(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let centered = self.centered(cx);
        let list = self.threads.read(cx);
        let closed = list.closed_count();
        let filtering = !self.filter.read(cx).value().is_empty();
        let closed_active = if filtering {
            list.filter_closed
        } else {
            list.all
        };
        let add = action("add-project", Look::Ghost, cx)
            .debug_selector(|| "add project".into())
            .px(px(8.))
            .child(icon("bc/folder-plus.svg", 16., p.text_2))
            .when(centered, |d| d.tab_index(1))
            .child("Add project")
            .tooltip(unless_covered(|w, cx| {
                Tooltip::new(keys::called("Add project, Ctrl+O")).build(w, cx)
            }))
            .on_click(cx.listener(|s, _, w, cx| s.add_project(w, cx)));
        let trash = (closed > 0).then(|| {
            let label = counted(closed as u64, "closed thread");
            action(
                "closed",
                if closed_active {
                    Look::Secondary
                } else {
                    Look::Ghost
                },
                cx,
            )
            .debug_selector(|| "closed threads".into())
            .px(px(6.))
            .child(icon(
                "bc/trash.svg",
                16.,
                if closed_active { p.text } else { p.text_2 },
            ))
            .when(centered, |d| d.tab_index(1))
            .tooltip(unless_covered(move |w, cx| {
                Tooltip::new(label.clone()).build(w, cx)
            }))
            .on_click(cx.listener(|s, _, _, cx| {
                if !s.filter.read(cx).value().is_empty() {
                    s.toggle_filter_closed(cx);
                } else {
                    let all = s.threads.read(cx).all;
                    s.threads.update(cx, |list, cx| list.show_closed(!all, cx));
                    cx.notify();
                }
            }))
        });
        let help = action("keys", Look::Ghost, cx)
            .px(px(6.))
            .child(icon("bc/keyboard.svg", 16., p.text_2))
            .when(centered, |d| d.tab_index(1))
            .tooltip(unless_covered(|w, cx| Tooltip::new("Keys").build(w, cx)))
            .child(keycap("Ctrl+/", cx))
            .on_click(cx.listener(|s, _, w, cx| s.keys(w, cx)));
        let phone = self
            .store
            .read(cx)
            .has(Feature::Phone)
            .then(|| self.phone_button(cx).when(centered, |d| d.tab_index(1)));
        let settings = action("settings", Look::Ghost, cx)
            .debug_selector(|| "settings".into())
            .px(px(6.))
            .child(icon("icons/settings.svg", 16., p.text_2))
            .when(centered, |d| d.tab_index(1))
            .tooltip(unless_covered(|w, cx| {
                Tooltip::new(keys::called("Settings, Ctrl+,")).build(w, cx)
            }))
            .on_click(cx.listener(|s, _, w, cx| s.choose_accounts(w, cx)));
        div()
            .h(px(BAR))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.))
            .mr(px(1.))
            .border_t_1()
            .border_color(p.line)
            .child(add)
            .child(
                div()
                    .flex()
                    .children(trash)
                    .children(phone)
                    .child(settings)
                    .child(help),
            )
    }

    pub(super) fn sidebar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let store = self.store.read(cx);
        let bare = store.projects().next().is_none();
        let new = store
            .accounts()
            .filter(|a| store.search().is_some() && a.present && a.used.is_none())
            .count();
        let list = self.threads.read(cx);
        let snoozed = list.snoozed;
        let closed = list.closed_count();
        let filters = !self.filter.read(cx).value().is_empty();
        #[cfg(unix)]
        let others = self.other_machines(cx);
        #[cfg(windows)]
        let others = None::<Div>;
        let body = div().flex_1().min_h_0().map(|d| {
            let empty = div().px(px(20.)).pt(px(16.)).text_color(p.text_2);
            if !store.is_known() {
                d.when(
                    self.starting && !matches!(store.link(), crate::store::Link::Down(_)),
                    |d| {
                        let state = super::start::connection(store);
                        d.child(empty.debug_selector(|| state.clone()).child(waiting(state)))
                    },
                )
            } else if list.order.is_empty() || (list.rows.is_empty() && !filters) {
                let (title, label) = if bare {
                    ("No projects yet", "Add project")
                } else if snoozed > 0 || closed > 0 {
                    ("No open threads", "New thread")
                } else {
                    ("No threads yet", "New thread")
                };
                d.child(empty.child(title).when(!self.centered(cx), |d| {
                    d.child(
                        div()
                            .mt(px(12.))
                            .flex()
                            .gap(px(8.))
                            .items_center()
                            .child(button("start", label, Look::Secondary, cx).on_click(
                                cx.listener(move |s, _, w, cx| {
                                    if bare {
                                        s.add_project(w, cx)
                                    } else {
                                        s.new_button(w, cx)
                                    }
                                }),
                            ))
                            .child(keycap(if bare { "Ctrl+O" } else { "Ctrl+N" }, cx)),
                    )
                }))
            } else if list.rows.is_empty() {
                let query = self.filter.read(cx).value();
                let hidden = list.hidden_matches;
                if hidden > 0 {
                    d.child(
                        empty
                            .child(format!("No open thread matches \"{query}\"."))
                            .child(
                                div().mt(px(12.)).flex().child(
                                    button(
                                        "show-closed-matches",
                                        format!("Show {}", counted(hidden as u64, "closed thread")),
                                        Look::Secondary,
                                        cx,
                                    )
                                    .debug_selector(|| "show closed matches".into())
                                    .on_click(
                                        cx.listener(|s, _, _, cx| s.set_filter_closed(true, cx)),
                                    ),
                                ),
                            ),
                    )
                } else {
                    d.child(empty.child(format!("No thread matches \"{query}\".")))
                }
            } else {
                d.child(
                    AnyView::from(self.threads.clone())
                        .cached(StyleRefinement::default().size_full()),
                )
            }
        });
        div()
            .relative()
            .w(px(SIDEBAR))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(p.sidebar)
            .key_context(context::SIDEBAR)
            .track_focus(&self.sidebar)
            .on_action(cx.listener(|s, _: &keys::Up, _, cx| s.move_cursor(Move::Up, cx)))
            .on_action(cx.listener(|s, _: &keys::Down, _, cx| s.move_cursor(Move::Down, cx)))
            .on_action(cx.listener(|s, _: &keys::PageUp, _, cx| s.move_cursor(Move::PageUp, cx)))
            .on_action(
                cx.listener(|s, _: &keys::PageDown, _, cx| s.move_cursor(Move::PageDown, cx)),
            )
            .on_action(cx.listener(|s, _: &keys::First, _, cx| s.move_cursor(Move::First, cx)))
            .on_action(cx.listener(|s, _: &keys::Last, _, cx| s.move_cursor(Move::Last, cx)))
            .on_action(cx.listener(|s, _: &keys::Pick, w, cx| {
                if let Some(row) = s.threads.read(cx).cursor {
                    s.pick_row(row, true, w, cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(1.))
                    .h_full()
                    .bg(p.line),
            )
            .child(kept(&self.bars.heading, BAR, cx))
            .child(self.search(window, cx))
            .children(others)
            .child(body)
            .when(
                (snoozed > 0 && !filters) || new > 0 || store.has(Feature::Links),
                |d| {
                    d.child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .pt(px(4.))
                            .mr(px(1.))
                            .border_t_1()
                            .border_color(p.line)
                            .when(snoozed > 0 && !filters, |d| {
                                let expanded = list.show_snoozed;
                                let arrow = if expanded {
                                    "icons/chevron-down.svg"
                                } else {
                                    "icons/chevron-right.svg"
                                };
                                d.child(
                                    action(
                                        "snoozed",
                                        if expanded {
                                            Look::Secondary
                                        } else {
                                            Look::Ghost
                                        },
                                        cx,
                                    )
                                    .debug_selector(|| "snoozed threads".into())
                                    .mx(px(8.))
                                    .mb(px(4.))
                                    .px(px(8.))
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(icon("bc/snooze.svg", 16., p.text_2))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child("Snoozed")
                                                    .child(icon(arrow, 14., p.text_3)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.))
                                            .py(px(1.))
                                            .rounded(px(crate::theme::SMALL))
                                            .bg(if expanded { p.display } else { p.fill })
                                            .t12()
                                            .figures()
                                            .text_color(p.text_2)
                                            .child(count(snoozed as u64)),
                                    )
                                    .on_click(cx.listener(
                                        move |s, _, _, cx| {
                                            s.threads.update(cx, |list, cx| {
                                                list.toggle_snoozed(!expanded, cx)
                                            });
                                            cx.notify();
                                        },
                                    )),
                                )
                            })
                            .when(new > 0, |d| {
                                d.child(
                                    action("new-accounts", Look::Ghost, cx)
                                        .debug_selector(|| "new accounts".into())
                                        .mx(px(8.))
                                        .mb(px(4.))
                                        .justify_start()
                                        .child(icon("icons/circle-user.svg", 16., p.text_2))
                                        .child(counted(new as u64, "new account"))
                                        .on_click(
                                            cx.listener(|s, _, w, cx| s.choose_accounts(w, cx)),
                                        ),
                                )
                            })
                            .when(store.has(Feature::Links), |d| {
                                let active = self.showing_links;
                                let inbox = store.links_inbox();
                                d.child(
                                    action(
                                        "links-inbox",
                                        if active { Look::Secondary } else { Look::Ghost },
                                        cx,
                                    )
                                    .map(|d| crate::features::menu(d, Feature::Links))
                                    .debug_selector(|| "links inbox".into())
                                    .mx(px(8.))
                                    .mb(px(4.))
                                    .px(px(8.))
                                    .justify_between()
                                    .tooltip(unless_covered(|w, cx| {
                                        Tooltip::new(keys::called("Inbox, Ctrl+L")).build(w, cx)
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(icon("bc/inbox.svg", 16., p.text_2))
                                            .child("Inbox"),
                                    )
                                    .when(inbox > 0, |d| {
                                        d.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(crate::theme::SMALL))
                                                .bg(if active { p.display } else { p.fill })
                                                .t12()
                                                .figures()
                                                .text_color(p.text_2)
                                                .child(count(inbox)),
                                        )
                                    })
                                    .on_click(cx.listener(|s, _, w, cx| s.toggle_links(w, cx))),
                                )
                            }),
                    )
                },
            )
            .children(self.stopped_row(cx))
            .children(self.reload_row(cx).or_else(|| self.release_row(cx)))
            .child(kept(&self.bars.footer, BAR, cx))
    }
}
