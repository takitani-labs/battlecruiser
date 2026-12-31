use super::*;
use crate::format::now;
use crate::marks::mark;
use crate::names::logo;
use crate::shortcuts::{Command, key_of};
use crate::theme::{CONTROL, SIDEBAR};
use crate::widgets::{Clock, open_menu, unless_covered};
use gpui::{
    Hsla, MouseDownEvent, Pixels, ScrollHandle, Stateful, linear_color_stop, linear_gradient, point,
};
use gpui_component::tooltip::Tooltip;
use std::cell::Cell;
use unicode_width::UnicodeWidthChar;

const INSET: f32 = 4.;
pub(super) const HEIGHT: f32 = crate::theme::HEIGHT + 2. * INSET;
const MAX_COLUMNS: usize = 21;
const NEW_TAB: f32 = 156.;

// Size a tab without shaping titles outside the viewport. Leave room for its
// status and close button regardless of which tab has the pointer.
fn tab_width(title: &str) -> Pixels {
    let columns: usize = title
        .chars()
        .take(MAX_COLUMNS)
        .filter_map(UnicodeWidthChar::width)
        .sum();
    px(71. + 7. * columns.clamp(6, MAX_COLUMNS) as f32)
}

pub(super) fn place_tabs(edges: &mut Vec<Pixels>, ids: &[ThreadId], store: &Store) {
    let mut edge = px(0.);
    edges.clear();
    edges.push(edge);
    for &id in ids {
        edge += tab_width(store.thread(id).map_or("", |t| t.title.as_str()));
        edges.push(edge);
    }
    edges.push(edge + px(NEW_TAB));
}

#[derive(Default)]
pub(super) struct Strip {
    pub clock: Clock,
    scroll: ScrollHandle,
    revealed: Cell<Option<(Showing, Pixels, Pixels, Pixels)>>,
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
        let closed = thread.closed.is_some();
        let snoozed = !closed && thread.snoozed.is_some();
        let sign = threads::state(thread, now())
            .map(|m| mark(m, cx))
            .or_else(|| {
                if snoozed {
                    return Some(icon("bc/snooze.svg", 14., p.text_3).into_any_element());
                }
                let logo = logo(store.account(thread.config.account)?)?;
                let ink = if closed {
                    p.text_3
                } else {
                    p.agent(logo).unwrap_or(p.text_2)
                };
                Some(icon(logo, 14., ink).into_any_element())
            });
        Some(
            tab(id.0, selected, store.tint(thread.project), cx)
                .debug_selector(|| format!("thread tab {}", id.0))
                .children(sign)
                .child(
                    div()
                        .debug_selector(|| format!("tab title {}", id.0))
                        .flex_1()
                        .cut()
                        .when(selected && !closed, |d| d.mr(px(20.)))
                        .when(threads::unread(thread), |d| d.bold())
                        .when(closed || snoozed, |d| d.text_color(p.text_3).italic())
                        .child(thread.title.clone()),
                )
                .when(!closed, |d| {
                    d.when(!selected, |d| {
                        d.child(
                            fade(90., p.panel, 0.45)
                                .right(px(8.))
                                .top(px(10.))
                                .h(px(20.))
                                .w(px(44.))
                                .invisible()
                                .group_hover("thread tab", |s| s.visible()),
                        )
                    })
                    .child(
                        action("close", Look::Ghost, cx)
                            .debug_selector(|| format!("close tab {}", id.0))
                            .absolute()
                            .right(px(8.))
                            .top(px((HEIGHT - 20.) / 2.))
                            .size(px(20.))
                            .rounded(px(5.))
                            .px(px(0.))
                            .when(!selected, |d| {
                                d.invisible().group_hover("thread tab", |s| s.visible())
                            })
                            .child(icon("icons/close.svg", 14., p.text_2))
                            // Else a press on it can begin to drag the tab.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                .on_click(cx.listener(move |s, _, w, cx| s.open_row(Some(id), w, cx)))
                .when(self.threads.read(cx).draggable(id), |d| {
                    d.on_drag(Row::Thread(id), threads::hold(self.threads.clone()))
                })
                .when(self.threads.read(cx).holds(Row::Thread(id)), |d| {
                    // A hand that shakes did click.
                    d.opacity(0.4)
                        .on_drop(cx.listener(move |s, _: &Row, w, cx| s.open_row(Some(id), w, cx)))
                }),
        )
    }

    fn new_thread_tab(&self, project: ProjectId, cx: &Context<Self>) -> Stateful<Div> {
        let p = cx.palette();
        tab(0, true, self.store.read(cx).tint(project), cx)
            .debug_selector(|| "new thread tab".into())
            .child(icon("bc/compose.svg", 14., p.text_2))
            .child(
                div()
                    .debug_selector(|| "new thread tab title".into())
                    .flex_1()
                    .cut()
                    .mr(px(20.))
                    .child("New thread"),
            )
            .child(
                action("close", Look::Ghost, cx)
                    .debug_selector(|| "close new thread tab".into())
                    .absolute()
                    .right(px(8.))
                    .top(px((HEIGHT - 20.) / 2.))
                    .size(px(20.))
                    .rounded(px(5.))
                    .px(px(0.))
                    .child(icon("icons/close.svg", 14., p.text_2))
                    .on_click(cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        s.close(None, w, cx);
                    })),
            )
    }

    pub(super) fn thread_tabs(&self, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let showing = self.pane.read(cx).showing()?;
        let threads = self.threads.read(cx);
        let ids = &threads.tabs;
        let selected = match showing {
            Showing::Thread(id) => ids.iter().position(|&one| one == id)?,
            Showing::New(_) => ids.len(),
        };
        let count = ids.len() + usize::from(matches!(showing, Showing::New(_)));
        let side = if self.visible(window) && !self.overlay {
            SIDEBAR
        } else {
            0.
        };
        let width = (window.viewport_size().width - px(side + HEIGHT + INSET)).max(px(0.));
        let edges = threads.tab_edges.get(..=count)?;
        // If a little less space per tab avoids scrolling, keep the whole project in view.
        let full = edges[count];
        let scale = if width < full && width >= full * 0.85 {
            width / full
        } else {
            1.
        };
        let edge = |i: usize| (edges[i] * scale).round();
        let total = edge(count);
        let end = (total - width).max(px(0.));
        let scroll = &self.strip.scroll;
        let mut left = -scroll.offset().x;
        let (start, finish) = (edge(selected), edge(selected + 1));
        let here = Some((showing, start, finish, width));
        if self.strip.revealed.replace(here) != here {
            left = left.max(finish - width).min(start);
        }
        let (bounds, at) = (scroll.bounds(), window.mouse_position());
        let over = threads.held.is_some() && bounds.contains(&at);
        if over {
            let before = left;
            left = (left + threads::pull(at.x - bounds.left(), width)).clamp(px(0.), end);
            if left != before {
                window.request_animation_frame();
            }
        }
        left = left.clamp(px(0.), end);
        scroll.set_offset(point(-left, px(0.)));
        let aim = over.then(|| {
            let x = at.x - bounds.left() + left;
            let passed = (0..ids.len()).filter(|&i| x > (edge(i) + edge(i + 1)) / 2.);
            let to = passed.count();
            Some((edge(to), threads.tab_order(to)?))
        });
        let aim = aim.flatten();
        let first = edges[1..].partition_point(|&x| (x * scale).round() <= left);
        let last = edges[..count].partition_point(|&x| (x * scale).round() < left + width);
        let p = cx.palette();
        let tabs = (first..last).filter_map(|i| {
            let item = if let Some(&id) = ids.get(i) {
                self.thread_tab(id, i == selected, cx)?
            } else {
                let Showing::New(project) = showing else {
                    return None;
                };
                self.new_thread_tab(project, cx)
            };
            Some(item.w(edge(i + 1) - edge(i)).when(
                i > 0 && i != selected && i != selected + 1,
                |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(12.))
                            .w(px(1.))
                            .h(px(16.))
                            .bg(p.line),
                    )
                },
            ))
        });
        let row = div()
            .flex()
            .flex_none()
            .w(total)
            .relative()
            .h_full()
            .pl(edge(first))
            .children(tabs)
            .children(aim.as_ref().map(|&(x, _)| {
                div()
                    .debug_selector(|| "tab drop line".into())
                    .absolute()
                    .left((x - px(1.)).clamp(px(0.), total - px(2.)))
                    .top(px(INSET))
                    .bottom(px(INSET))
                    .w(px(2.))
                    .rounded(px(1.))
                    .bg(p.focus)
            }));
        let list = div()
            .id("thread tabs")
            .size_full()
            .overflow_x_scroll()
            .track_scroll(scroll)
            .child(row);
        let plus = action("add tab", Look::Ghost, cx)
            .debug_selector(|| "add tab".into())
            .size(px(crate::theme::HEIGHT))
            .mx(px(INSET))
            .px(px(0.))
            .child(icon("icons/plus.svg", 18., p.text_2))
            .tooltip(unless_covered(|w, cx| {
                let hint = format!("New thread, {}", key_of(Command::NewThread, cx));
                let text = move |_: &mut Window, _: &mut App| {
                    let hint = hint.clone();
                    div().debug_selector(|| hint.clone()).child(hint)
                };
                Tooltip::element(text).build(w, cx)
            }))
            .on_click(cx.listener(|s, _, w, cx| s.new_thread(false, w, cx)));
        Some(
            div()
                .debug_selector(|| "thread tabs".into())
                .size_full()
                .flex()
                .items_center()
                .pl(px(INSET))
                .bg(p.sidebar)
                .child(
                    div()
                        .debug_selector(|| "tab viewport".into())
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .child(list)
                        .on_drop(cx.listener(move |s, _: &Row, _, cx| {
                            if let Some((_, order)) = &aim {
                                s.threads.update(cx, |list, cx| list.put(order.clone(), cx));
                                cx.notify();
                            }
                        }))
                        .when(left > edge(first), |d| {
                            d.child(fade(270., p.sidebar, 1.).left_0())
                        })
                        .when(left + width < edge(last), |d| {
                            d.child(fade(90., p.sidebar, 1.).right_0())
                        })
                        .when(end > px(0.), |d| {
                            let thumb = (width * (width / total)).max(px(24.)).min(width);
                            d.child(
                                div()
                                    .debug_selector(|| "tab scroll".into())
                                    .absolute()
                                    .bottom_0()
                                    .left((width - thumb) * (left / end))
                                    .w(thumb)
                                    .h(px(2.))
                                    .rounded(px(1.))
                                    .bg(p.thumb.opacity(0.55)),
                            )
                        }),
                )
                .child(plus),
        )
    }
}

fn fade(angle: f32, color: Hsla, solid: f32) -> Div {
    div()
        .absolute()
        .top(px(INSET))
        .h(px(crate::theme::HEIGHT))
        .w(px(24.))
        .bg(linear_gradient(
            angle,
            linear_color_stop(color.opacity(0.), 0.),
            linear_color_stop(color, solid),
        ))
}

fn tab(id: i64, selected: bool, tint: usize, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    let ground = div()
        .absolute()
        .top(px(INSET))
        .bottom(px(INSET))
        .left(px(3.))
        .right(px(3.))
        .rounded(px(CONTROL))
        .when(selected, |d| d.bg(p.project(tint).1))
        .when(!selected, |d| {
            d.group_hover("thread tab", |s| s.bg(p.panel))
        });
    div()
        .id(("thread tab", id as u64))
        .group("thread tab")
        .relative()
        .flex_none()
        .h_full()
        .flex()
        .items_center()
        .px(px(14.))
        .gap(px(8.))
        .t13()
        .text_color(p.text_2)
        .when(selected, |d| d.medium().text_color(p.text))
        .when(!selected, |d| d.hover(|s| s.text_color(p.text)))
        .child(ground)
}
