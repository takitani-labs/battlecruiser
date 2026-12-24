mod blocks;
mod call;
mod text;

use super::body::Content;
use super::rows::{Key, Kind, Row};
use super::{Transcript, TranscriptEvent, now};
use crate::format::{clock, count};
use crate::previews::View;
use crate::theme::{CARD, COLUMN, CONTROL, Palette, Themed as _};
use crate::widgets::{self, Type as _, icon};
use bc_proto::{AccountId, PendingState};
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

struct Draw<'a, 'b> {
    view: &'a Transcript,
    cx: &'a Context<'b, Transcript>,
    p: &'a Palette,
    ix: usize,
    row: &'a Row,
}

impl Transcript {
    pub(super) fn row(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let p = cx.palette();
        let draw = Draw {
            view: self,
            cx,
            p,
            ix,
            row,
        };
        let focus = self.cursor == Some(row.key)
            && self.focus.is_focused(window)
            && window.last_input_was_keyboard();
        let row = div()
            .id(("transcript", ix))
            .relative()
            .w_full()
            .max_w(px(COLUMN))
            .child(draw.content())
            .when(focus, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(CONTROL))
                        .border_2()
                        .border_color(p.focus),
                )
            });
        div()
            .w_full()
            .px(px(16.))
            .flex()
            .justify_center()
            .child(row)
            .into_any_element()
    }
}

impl Draw<'_, '_> {
    fn content(&self) -> Div {
        let p = self.p;
        let cx = self.cx;
        let key = self.row.key;
        match &self.row.kind {
            Kind::Message {
                pictures,
                account,
                pending,
                last,
                lines,
                ..
            } => self.message(pictures, *account, *pending, *last, *lines),
            Kind::Markdown {
                segment,
                thinking,
                last,
            } => self.markdown(segment, *thinking, *last),
            Kind::Fold { .. } | Kind::Call { .. } => self.call(),
            Kind::Part {
                content,
                first,
                last,
                columns,
            } => match content.as_ref() {
                Content::Markdown(segment) => div()
                    .bg(p.well)
                    .px(px(8.))
                    .when(*first, |d| d.pt(px(4.)).rounded_t(px(CONTROL)))
                    .when(*last, |d| d.pb(px(8.)).rounded_b(px(CONTROL)))
                    .child(self.markdown(segment, false, *last)),
                Content::Text(line) => self.part(line, *first, *last, *columns),
            },
            Kind::More(lines) => {
                let Key::More(id, _) = key else { return div() };
                let all = self.view.model.open.contains(&Key::More(id, false));
                let diff = self
                    .view
                    .model
                    .bodies
                    .get(&id)
                    .is_some_and(|(part, _)| part.format == bc_proto::Format::Diff);
                let text = if all {
                    "Show 40 lines".to_string()
                } else {
                    format!("Show all {} lines", count(*lines as u64))
                };
                div().pl(px(8.)).child(
                    div()
                        .id("more")
                        .bg(p.well)
                        .pl(px(if diff { 98. } else { 12. }))
                        .pr(px(12.))
                        .flex()
                        .items_center()
                        .h(px(22.))
                        .t12()
                        .text_color(p.text_2)
                        .hover(|s| s.underline())
                        .child(text)
                        .on_click(cx.listener(move |this, _, _, cx| this.activate(key, cx))),
                )
            }
            Kind::Hint(_) => div()
                .pl(px(8.))
                .py(px(4.))
                .t12()
                .text_color(p.text_2)
                .child(self.plain()),
            Kind::Footer {
                at,
                account,
                answer,
            } => div()
                .pl(px(8.))
                .h(px(32.))
                .flex()
                .items_center()
                .gap(px(12.))
                .t12()
                .text_color(p.text_3)
                .child(clock(*at, now()))
                .when(answer.is_some(), |d| {
                    d.child(
                        div()
                            .id("copy")
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon("icons/copy.svg", 14., p.text_3))
                            .hover(|s| s.underline())
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_key(key, cx))),
                    )
                })
                .when(self.view.model.multiple, |d| {
                    d.child(self.view.model.name(*account).to_owned())
                }),
            Kind::Divider { switched, at, .. } => {
                let divider = !matches!(key, Key::Agent(_));
                div().pt(px(16.)).pb(px(4.)).child(
                    div()
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .pr(px(12.))
                        .t12()
                        .text_color(p.text_2)
                        .child(icon(
                            if *switched {
                                "icons/circle-user.svg"
                            } else {
                                "icons/gallery-vertical-end.svg"
                            },
                            16.,
                            p.text_2,
                        ))
                        .child(self.plain().cut())
                        .when(divider, |d| d.child(div().h(px(1.)).flex_1().bg(p.line)))
                        .child(
                            div()
                                .flex_none()
                                .text_color(p.text_3)
                                .child(clock(*at, now())),
                        ),
                )
            }
            Kind::Said { warning, .. } => div()
                .pl(px(8.))
                .pr(px(12.))
                .py(px(3.))
                .t12()
                .text_color(p.text_2)
                .when(*warning, |d| d.text_color(p.ask))
                .child(self.plain()),
            Kind::Failure {
                title,
                mono,
                limit,
                choose,
                command,
                ..
            } => {
                let mut body = div().w_full().min_w_0();
                if *title > 0 {
                    body = body.child(self.range(0..*title).bold());
                }
                let start = if *title > 0 {
                    (*title + 1).min(*mono)
                } else {
                    0
                };
                let end = if *mono < self.row.text().len() {
                    mono.saturating_sub(1)
                } else {
                    *mono
                };
                if start < end {
                    body = body.child(self.range(start..end).text_color(p.text_2));
                }
                if *mono < self.row.text().len() {
                    body = body.child(
                        self.range(*mono..self.row.text().len())
                            .mono()
                            .rounded(px(CONTROL))
                            .bg(p.panel)
                            .mt(px(4.))
                            .px(px(8.))
                            .py(px(4.)),
                    );
                }
                if *choose {
                    let buttons = div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .mt(px(8.))
                        .when(command.is_some(), |d| {
                            d.child(
                                widgets::button(
                                    "command",
                                    "Copy command",
                                    widgets::Look::Secondary,
                                    cx,
                                )
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.activate(key, cx)),
                                ),
                            )
                        })
                        .child(
                            widgets::button(
                                "choose",
                                "Choose another account",
                                widgets::Look::Secondary,
                                cx,
                            )
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(TranscriptEvent::PickAccount)),
                            ),
                        );
                    body = body.child(buttons);
                }
                if matches!(key, Key::Failure(_, 0)) {
                    let kind = if *limit {
                        widgets::Notice::Limit
                    } else {
                        widgets::Notice::Error
                    };
                    div().pt(px(8.)).child(widgets::notice(kind, body, cx))
                } else {
                    div()
                        .pl(px(8.))
                        .pr(px(12.))
                        .pb(px(10.))
                        .bg(p.well)
                        .child(body)
                }
            }
        }
    }

    fn message(
        &self,
        pictures: &[bc_proto::Picture],
        account: AccountId,
        pending: Option<PendingState>,
        last: bool,
        lines: usize,
    ) -> Div {
        let p = self.p;
        let cx = self.cx;
        let (key, first) = match self.row.key {
            Key::Message(id, n) => (Key::Message(id, 0), n == 0),
            Key::Pending(id, n) => (Key::Pending(id, 0), n == 0),
            _ => return div(),
        };
        let expanded = self.view.model.open.contains(&key);
        let bubble = pending.is_none() && first && last;
        let mut text = div()
            .when(!bubble, |d| d.flex_1())
            .min_w_0()
            .px(px(16.))
            .when(first, |d| d.pt(px(12.)))
            .when(last, |d| d.pb(px(12.)))
            .prose()
            .when(first && self.view.model.multiple, |d| {
                d.child(
                    div()
                        .t12()
                        .pb(px(4.))
                        .text_color(p.text_2)
                        .child(self.view.model.name(account).to_owned()),
                )
            })
            .when(!pictures.is_empty(), |d| {
                let photos = pictures.iter().enumerate().map(|(index, picture)| {
                    let (width, height) = crate::picture::small_size(picture.width, picture.height);
                    div()
                        .id(("picture", index))
                        .debug_selector(move || format!("picture-{index}"))
                        .w(px(width as f32 * 0.8))
                        .h(px(height as f32 * 0.8))
                        .max_w_full()
                        .flex_none()
                        .rounded(px(CONTROL))
                        .overflow_hidden()
                        .cursor_pointer()
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_picture(key, index, cx)),
                        )
                        .child(self.view.previews.read(cx).show(
                            View::Transcript,
                            (*picture).into(),
                            gpui::ObjectFit::Contain,
                            cx,
                        ))
                });
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .children(photos)
                        .when(!self.row.text().is_empty(), |d| d.pb(px(6.))),
                )
            })
            .when(pictures.is_empty() || !self.row.text().is_empty(), |d| {
                d.child(self.plain())
            });
        if lines > 8 && last {
            let label = if expanded {
                "Show 8 lines".into()
            } else {
                format!("Show all {} lines", count(lines as u64))
            };
            text = text.child(
                div()
                    .id("expand")
                    .t12()
                    .text_color(p.text_2)
                    .hover(|s| s.underline())
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(key, cx))),
            );
        }
        let mut block = div()
            .when(!bubble, |d| d.w_full())
            .when(bubble, |d| d.max_w(gpui::relative(0.9)))
            .flex()
            .when(first, |d| d.rounded_t(px(CARD)))
            .when(last, |d| d.rounded_b(px(CARD)))
            .child(text);
        if let Some(state) = pending {
            block = block
                .text_color(p.text_2)
                .border_color(p.line)
                .border_x_1()
                .when(first, |d| d.border_t_1())
                .when(last, |d| d.border_b_1());
            if first && let Key::Pending(request, _) = key {
                let label = match state {
                    PendingState::Waiting => "Waiting to be read",
                    PendingState::NotSent => "Not sent",
                    PendingState::Unsure => "May not have been sent",
                };
                block = block.child(
                    div()
                        .debug_selector(|| "pending".into())
                        .pr(px(12.))
                        .pt(px(12.))
                        .max_w(px(240.))
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(px(12.))
                        .t12()
                        .child(label)
                        .child(
                            div()
                                .id("take-back")
                                .text_color(p.text)
                                .underline()
                                .hover(|s| s.bg(p.text.opacity(0.08)))
                                .child("Take back")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(TranscriptEvent::TakeBack(request))
                                })),
                        ),
                );
            }
        } else {
            block = block.bg(p.panel);
        }
        div()
            .flex()
            .justify_end()
            .when(first, |d| d.pt(px(16.)))
            .when(last, |d| d.pb(px(8.)))
            .child(block)
    }
}
