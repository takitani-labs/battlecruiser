use super::*;
use crate::format::now;
use crate::marks::mark;
use crate::names::logo;
use crate::shortcuts::{Command, key_of};
use crate::theme::SIDEBAR;
use crate::widgets::{Clock, open_menu};
use gpui::{MouseDownEvent, Pixels, ScrollHandle, Stateful, point};
use gpui_component::tooltip::Tooltip;
use std::cell::Cell;

pub(super) const HEIGHT: f32 = 36.;
const WIDTH: f32 = 176.;

#[derive(Default)]
pub(super) struct Strip {
    pub clock: Clock,
    scroll: ScrollHandle,
    revealed: Cell<Option<(Showing, usize, Pixels)>>,
}

impl Shell {
    fn thread_tab(
        &self,
        id: ThreadId,
        selected: bool,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let store = self.store.read(cx);
        let thread = store.thread(id)?;
        let p = cx.palette();
        let sign = threads::state(thread, now())
            .map(|m| mark(m, cx))
            .or_else(|| {
                let logo = logo(store.account(thread.config.account)?)?;
                let ink = if thread.closed.is_some() {
                    p.text_3
                } else {
                    p.agent(logo).unwrap_or(p.text_2)
                };
                Some(icon(logo, 14., ink).into_any_element())
            });
        let closed = thread.closed.is_some();
        Some(
            tab(id.0, selected, cx)
                .debug_selector(|| format!("thread tab {}", id.0))
                .children(sign)
                .child(
                    div()
                        .flex_1()
                        .cut()
                        .when(threads::unread(thread), |d| d.bold())
                        .when(closed, |d| d.text_color(p.text_3).italic())
                        .child(thread.title.clone()),
                )
                .when(!closed, |d| {
                    d.child(
                        action("close", Look::Ghost, cx)
                            .debug_selector(|| format!("close tab {}", id.0))
                            .size(px(20.))
                            .px(px(0.))
                            .when(!selected, |d| {
                                d.invisible().group_hover("thread tab", |s| s.visible())
                            })
                            .child(icon("icons/close.svg", 14., p.text_2))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.close(Some(id), w, cx);
                            })),
                    )
                })
                .tooltip(threads::row_tooltip(self.store.clone(), id))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, event: &MouseDownEvent, w, cx| {
                        if let Some(menu) = s.threads.read(cx).thread_menu(id, cx) {
                            let focus = w.focused(cx).unwrap_or_else(|| s.focus.clone());
                            open_menu(menu, &focus, event.position, w, cx);
                        }
                    }),
                )
                .on_click(cx.listener(move |s, _, w, cx| s.open_row(Some(id), w, cx))),
        )
    }

    pub(super) fn thread_tabs(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let showing = self.pane.read(cx).showing()?;
        let ids = &self.threads.read(cx).tabs;
        let selected = match showing {
            Showing::Thread(id) => ids.binary_search(&id).ok()?,
            Showing::New(_) => ids.len(),
        };
        let count = ids.len() + usize::from(matches!(showing, Showing::New(_)));
        let side = if self.visible(window) && !self.overlay {
            SIDEBAR
        } else {
            0.
        };
        let width = (window.viewport_size().width - px(side + HEIGHT)).max(px(0.));
        let total = px(WIDTH * count as f32);
        let end = (total - width).max(px(0.));
        let scroll = &self.strip.scroll;
        let mut left = -scroll.offset().x;
        let here = Some((showing, selected, width));
        if self.strip.revealed.replace(here) != here {
            let start = px(WIDTH * selected as f32);
            left = left.max(start + px(WIDTH) - width).min(start);
        }
        left = left.clamp(px(0.), end);
        scroll.set_offset(point(-left, px(0.)));
        let first = (left / px(WIDTH)) as usize;
        let last = ((left + width) / px(WIDTH)).ceil() as usize;
        let p = cx.palette();
        let tabs = (first..last.min(count)).filter_map(|i| {
            if let Some(&id) = ids.get(i) {
                self.thread_tab(id, i == selected, cx)
            } else {
                Some(
                    tab(0, true, cx)
                        .debug_selector(|| "new thread tab".into())
                        .child(icon("bc/compose.svg", 14., p.text_2))
                        .child("New thread"),
                )
            }
        });
        let row = div()
            .flex()
            .flex_none()
            .w(total)
            .h_full()
            .pl(px(first as f32 * WIDTH))
            .children(tabs);
        let list = div()
            .id("thread tabs")
            .size_full()
            .overflow_x_scroll()
            .track_scroll(scroll)
            .child(row);
        let plus = action("add tab", Look::Ghost, cx)
            .debug_selector(|| "add tab".into())
            .size(px(HEIGHT))
            .px(px(0.))
            .child(icon("icons/plus.svg", 16., p.text_2))
            .tooltip(|w, cx| {
                let hint = format!("New thread, {}", key_of(Command::NewThread, cx));
                let text = move |_: &mut Window, _: &mut App| {
                    let hint = hint.clone();
                    div().debug_selector(|| hint.clone()).child(hint)
                };
                Tooltip::element(text).build(w, cx)
            })
            .on_click(cx.listener(|s, _, w, cx| s.new_thread(false, w, cx)));
        Some(
            div()
                .debug_selector(|| "thread tabs".into())
                .size_full()
                .flex()
                .items_center()
                .bg(p.sidebar)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .child(list)
                        .when(end > px(0.), |d| {
                            let thumb = (width * (width / total)).max(px(24.)).min(width);
                            d.child(
                                div()
                                    .debug_selector(|| "tab scroll".into())
                                    .absolute()
                                    .bottom_0()
                                    .left((width - thumb) * (left / end))
                                    .w(thumb)
                                    .h(px(3.))
                                    .bg(p.thumb),
                            )
                        }),
                )
                .child(plus),
        )
    }
}

fn tab(id: i64, selected: bool, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    div()
        .id(("thread tab", id as u64))
        .group("thread tab")
        .flex_none()
        .w(px(WIDTH))
        .h_full()
        .flex()
        .items_center()
        .pl(px(10.))
        .pr(px(6.))
        .gap(px(6.))
        .border_r_1()
        .border_color(p.line)
        .text_color(p.text_2)
        .when(selected, |d| {
            d.bg(p.selected)
                .text_color(p.text)
                .border_t_2()
                .border_color(p.link)
        })
        .when(!selected, |d| d.hover(|s| s.bg(p.panel)))
}
