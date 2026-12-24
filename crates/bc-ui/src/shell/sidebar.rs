use super::threads::Move;
use super::*;
use crate::format::count;
use crate::widgets::{Look, action, button, icon, input, keycap};
use gpui::{AnyView, StatefulInteractiveElement as _, StyleRefinement};

impl Shell {
    pub(super) fn refilter(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value();
        self.threads.update(cx, |list, cx| list.filter(&query, cx));
        cx.notify();
    }

    fn move_cursor(&self, direction: Move, cx: &mut Context<Self>) {
        self.threads
            .update(cx, |list, cx| list.move_cursor(direction, cx));
    }

    pub(super) fn sidebar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let header = div()
            .h(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(20.))
            .pr(px(12.))
            .child(div().t16().child("Threads"))
            .child(
                action("new-thread", Look::Ghost, cx)
                    .px(px(8.))
                    .child(icon("bc/compose.svg", 16., p.text_2))
                    .child("New thread")
                    .on_click(cx.listener(|s, _, w, cx| s.new_button(w, cx))),
            );
        let query = self.filter.read(cx).value();
        let list = self.threads.read(cx);
        let filter = div()
            .flex_none()
            .pl(px(12.))
            .pr(px(12.))
            .pb(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(36.))
                    .px(px(8.))
                    .bg(p.display)
                    .rounded(px(crate::theme::CONTROL))
                    .border_1()
                    .border_color(p.line_strong)
                    .when(self.filter.focus_handle(cx).is_focused(window), |d| {
                        d.border_color(p.focus)
                    })
                    .child(icon("icons/search.svg", 16., p.text_3))
                    .child(
                        div()
                            .debug_selector(|| "filter".into())
                            .flex_1()
                            .min_w_0()
                            .child(
                                input(&self.filter, false, cx)
                                    .text_size(px(13.))
                                    .line_height(px(20.)),
                            ),
                    )
                    .child(keycap("Ctrl+K", cx)),
            )
            .when(!query.is_empty(), |d| {
                d.child(div().pt(px(4.)).t12().text_color(p.text_2).child(format!(
                    "{} of {}",
                    count(list.shown.len() as u64),
                    count(list.order.len() as u64)
                )))
            });
        let store = self.store.read(cx);
        let bare = store.projects().next().is_none();
        let centered = bare && store.is_known() && store.accounts().any(|a| a.present);
        let add = action("add-project", Look::Ghost, cx)
            .px(px(8.))
            .child(icon("bc/folder-plus.svg", 16., p.text_2))
            .when(centered, |d| d.tab_index(1))
            .child("Add project")
            .child(keycap("Ctrl+O", cx))
            .on_click(cx.listener(|s, _, w, cx| s.add_project(w, cx)));
        let help = action("keys", Look::Ghost, cx)
            .px(px(8.))
            .child(icon("bc/keyboard.svg", 16., p.text_2))
            .when(centered, |d| d.tab_index(1))
            .child("Keys")
            .child(keycap("Ctrl+/", cx))
            .on_click(cx.listener(|s, _, w, cx| s.keys(w, cx)));
        let footer = div()
            .h(px(52.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.))
            .mr(px(1.))
            .border_t_1()
            .border_color(p.line)
            .child(add)
            .child(help);
        let body = div().flex_1().min_h_0().map(|d| {
            let empty = div().px(px(20.)).pt(px(16.)).text_color(p.text_2);
            if !store.is_known() {
                d.when(
                    self.starting && !matches!(store.link(), crate::store::Link::Down(_)),
                    |d| d.child(empty.child("Starting the daemon")),
                )
            } else if list.order.is_empty() {
                let (title, label) = if bare {
                    ("No projects yet", "Add project")
                } else {
                    ("No threads yet", "New thread")
                };
                d.child(empty.child(title).when(!centered, |d| {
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
            } else if list.shown.is_empty() {
                d.child(empty.child(format!("No thread matches \"{query}\".")))
            } else {
                d.child(
                    AnyView::from(self.threads.clone())
                        .cached(StyleRefinement::default().size_full()),
                )
            }
        });
        div()
            .relative()
            .w(px(304.))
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
            .on_action(
                cx.listener(|s, _: &keys::Pick, w, cx| {
                    s.open_row(s.threads.read(cx).cursor, w, cx)
                }),
            )
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(1.))
                    .h_full()
                    .bg(p.line),
            )
            .child(header)
            .child(filter)
            .child(body)
            .child(footer)
    }
}
