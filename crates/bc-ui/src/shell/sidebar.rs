use super::threads::Move;
use super::*;
use crate::format::count;
use crate::widgets::{Focusable as _, Look, button};
use gpui::{AnyView, StatefulInteractiveElement as _, StyleRefinement, svg};
use gpui_component::input::Input;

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

    pub(super) fn sidebar(&self, cx: &Context<Self>) -> Div {
        let p = cx.palette();
        let hover = p.panel_hover;
        let header = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(12.))
            .pr(px(5.))
            .child(div().bold().child("Threads"))
            .child(
                div()
                    .id("new-thread")
                    .focus_stop(cx)
                    .flex()
                    .h(px(28.))
                    .px(px(8.))
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(2.))
                    .text_color(p.text_2)
                    .hover(move |s| s.bg(hover))
                    .child(svg().path("bc/plus.svg").size(px(12.)).text_color(p.text_2))
                    .child("New thread")
                    .on_click(cx.listener(|s, _, w, cx| s.new_button(w, cx))),
            );
        let query = self.filter.read(cx).value();
        let list = self.threads.read(cx);
        let filter = div()
            .flex_none()
            .pl(px(12.))
            .pr(px(13.))
            .pb(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(28.))
                    .px(px(8.))
                    .bg(p.display)
                    .rounded(px(2.))
                    .child(
                        div()
                            .debug_selector(|| "filter".into())
                            .flex_1()
                            .min_w_0()
                            .child(
                                Input::new(&self.filter)
                                    .appearance(false)
                                    .p_0()
                                    .text_size(px(13.))
                                    .line_height(px(20.)),
                            ),
                    )
                    .child(div().t12().text_color(p.text_3).child("Ctrl+K")),
            )
            .when(!query.is_empty(), |d| {
                d.child(div().pt(px(4.)).t12().text_color(p.text_2).child(format!(
                    "{} of {}",
                    count(list.shown.len() as u64),
                    count(list.order.len() as u64)
                )))
            });
        let add = button("add-project", "Add project", Look::Ghost, cx)
            .px(px(6.))
            .gap(px(8.))
            .child(div().t12().text_color(p.text_3).child("Ctrl+O"))
            .on_click(cx.listener(|s, _, w, cx| s.add_project(w, cx)));
        let help = button("keys", "Keys", Look::Ghost, cx)
            .px(px(6.))
            .gap(px(8.))
            .child(div().t12().text_color(p.text_3).child("Ctrl+/"))
            .on_click(cx.listener(|s, _, w, cx| s.keys(w, cx)));
        let footer = div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px(px(5.))
            .mr(px(1.))
            .border_t_1()
            .border_color(p.line)
            .child(add)
            .child(help);
        let body =
            div().flex_1().min_h_0().map(|d| {
                let store = self.store.read(cx);
                let empty = div().px(px(12.)).pt(px(8.)).text_color(p.text_2);
                if !store.is_known() {
                    d.when(
                        self.starting && !matches!(store.link(), crate::store::Link::Down(_)),
                        |d| d.child(empty.child("Starting the daemon")),
                    )
                } else if list.order.is_empty() {
                    let bare = store.projects().next().is_none();
                    let (title, label) = if bare {
                        ("No projects yet", "Add project")
                    } else {
                        ("No threads yet", "New thread")
                    };
                    d.child(
                        empty.child(title).child(
                            div()
                                .mt(px(12.))
                                .flex()
                                .gap(px(8.))
                                .items_center()
                                .child(button("start", label, Look::Primary, cx).on_click(
                                    cx.listener(move |s, _, w, cx| {
                                        if bare {
                                            s.add_project(w, cx)
                                        } else {
                                            s.new_button(w, cx)
                                        }
                                    }),
                                ))
                                .child(div().t12().text_color(p.text_3).child(if bare {
                                    "Ctrl+O"
                                } else {
                                    "Ctrl+N"
                                })),
                        ),
                    )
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
            .w(px(273.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(p.panel)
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
                    .bg(p.seam),
            )
            .child(header)
            .child(filter)
            .child(body)
            .child(footer)
    }
}
