mod blocks;
mod call;
mod pictures;
mod subagent;
mod text;

pub(super) use blocks::aside;
pub(crate) use blocks::{DIGITS, SIGN, colours, visible_line};
pub(super) use call::line;
pub(super) use pictures::room;
pub(crate) use text::{Text, command};

use super::body::Content;
use super::find::{ABOVE, Marks};
use super::rows::{Key, Kind, Row};
use super::{Transcript, TranscriptEvent, now};
use crate::format::{clock, count};
use crate::marks::Mark;
use crate::theme::{CARD, CONTROL, Messages, Palette, Themed as _, column, tall};
use crate::widgets::{self, Type as _, icon};
use bc_proto::PendingState;
use gpui::{
    AnyElement, ClipboardItem, Context, Div, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

/// How far the title of an agent stands in, and all that belongs to it.
const AGENT: f32 = 40.;

struct Draw<'a, 'b> {
    view: &'a Transcript,
    cx: &'a Context<'b, Transcript>,
    p: &'a Palette,
    width: gpui::Pixels,
    ix: usize,
    row: &'a Row,
    marks: Marks,
}

impl Transcript {
    pub(super) fn row(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let p = cx.palette();
        let draw = Draw {
            view: self,
            width: window.viewport_size().width.min(px(column(cx))),
            cx,
            p,
            ix,
            row,
            marks: self.marks(ix),
        };
        let focus = self.cursor == Some(row.key)
            && self.focus.is_focused(window)
            && window.last_input_was_keyboard();
        let row = div()
            .id(("transcript", ix))
            .relative()
            .w_full()
            .max_w(px(column(cx)))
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
        let above = match ix {
            0 if self.find.is_some() => ABOVE,
            0 if self.begins_without_words(cx) => 16.,
            _ => 0.,
        };
        div()
            .w_full()
            .px(px(16.))
            .pt(px(above))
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
                pending,
                last,
                lines,
                ..
            } => self.message(pictures, *pending, *last, *lines),
            Kind::Markdown {
                segment,
                thinking,
                last,
            } => self.markdown(segment, *thinking, *last),
            Kind::Call {
                inside: Some(s), ..
            } => self.subagent(s),
            Kind::Fold { .. } | Kind::Call { .. } => self.call(),
            Kind::Part {
                content,
                first,
                last,
                columns,
                numbers,
            } => match content.as_ref() {
                Content::Markdown(segment) => self.markdown(segment, false, *last),
                Content::Text(line) => self.part(line, *first, *last, *columns, *numbers),
            },
            Kind::More(lines) => {
                let Key::More(id, _) = key else { return div() };
                let all = self.view.model.open.contains(&Key::More(id, false));
                let bodies = &self.view.model.bodies;
                let known = bodies.get(&id);
                let format = known.map(|(part, _)| part.format);
                let body = known.and_then(|(_, body)| body.as_ref()?.as_ref().ok());
                // It begins where the text of its lines does.
                let (indent, ground) = match format {
                    Some(bc_proto::Format::Diff) => (2. * blocks::number() + SIGN, p.well),
                    Some(bc_proto::Format::Markdown) => (AGENT, gpui::transparent_black()),
                    _ => (12., p.well),
                };
                let text = match body.filter(|_| all) {
                    Some(body) => format!("Show {} lines", body.shown),
                    None => format!("Show all {} lines", count(*lines as u64)),
                };
                div().px(px(8.)).child(
                    div()
                        .id("more")
                        .bg(ground)
                        .pl(px(indent))
                        .pr(px(12.))
                        .flex()
                        .items_center()
                        .h(px(tall(22.)))
                        .read12()
                        .text_color(p.text_2)
                        .hover(|s| s.underline())
                        .debug_selector(|| text.clone())
                        .child(text)
                        .on_click(cx.listener(move |this, _, _, cx| this.activate(key, cx))),
                )
            }
            Kind::Pictures(pictures, _) => self.seen(pictures),
            Kind::Hint(_) => div()
                .pl(px(8.))
                .py(px(4.))
                .read12()
                .text_color(p.text_2)
                .child(self.plain()),
            Kind::Footer {
                at,
                account,
                answer,
            } => div()
                .pl(px(8.))
                .h(px(tall(32.)))
                .flex()
                .items_center()
                .gap(px(12.))
                .read12()
                .text_color(p.text_3)
                .when(*at != 0, |d| {
                    d.child(div().figures().child(clock(*at, now())))
                })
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
                .when_some(
                    account.filter(|_| self.view.model.multiple),
                    |d, account| d.child(self.view.model.name(account).to_owned()),
                ),
            Kind::Divider { switched, at, .. } => {
                let divider = !matches!(key, Key::Agent(_));
                div().pt(px(16.)).pb(px(4.)).child(
                    div()
                        .h(px(tall(24.)))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(8.))
                        .pr(px(12.))
                        .read12()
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
                        .when(*at != 0, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .figures()
                                    .text_color(p.text_3)
                                    .child(clock(*at, now())),
                            )
                        }),
                )
            }
            Kind::Said { warning, .. } => {
                let sign = matches!(key, Key::Notice(_, 0)).then(|| {
                    div().debug_selector(|| "warning".into()).child(icon(
                        "icons/triangle-alert.svg",
                        16.,
                        p.text,
                    ))
                });
                div()
                    .pl(px(8.))
                    .pr(px(12.))
                    .py(px(3.))
                    .flex()
                    .gap(px(8.))
                    .read12()
                    .text_color(if *warning { p.text } else { p.text_2 })
                    .when(*warning, |d| {
                        d.child(div().w(px(16.)).flex_none().children(sign))
                    })
                    .child(self.plain().flex_1().min_w_0())
            }
            Kind::Failure {
                title,
                mono,
                limit,
                last,
                choose,
                command,
                sign_in,
                ..
            } => {
                let mut body = div().w_full().min_w_0().read14();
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
                            .code()
                            .rounded(px(CONTROL))
                            .bg(p.well)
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
                        .children(sign_in.map(|(_, waiting)| {
                            let (label, look) = match waiting {
                                true => ("Open the page again", widgets::Look::Secondary),
                                false => ("Sign in", widgets::Look::Primary),
                            };
                            widgets::button("sign-in", label, look, cx)
                                .debug_selector(|| "sign-in".into())
                                .on_click(cx.listener(move |this, _, _, cx| this.activate(key, cx)))
                        }))
                        .children(command.clone().map(|command| {
                            let look = widgets::Look::Secondary;
                            widgets::button("command", "Copy command", look, cx)
                                .debug_selector(|| "command".into())
                                .on_click(move |_, _, cx| {
                                    let command = ClipboardItem::new_string(command.to_string());
                                    cx.write_to_clipboard(command);
                                })
                        }))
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
                let first = matches!(key, Key::Failure(_, 0));
                let sign = if *limit { Mark::Limit } else { Mark::Failed };
                let card = if first {
                    widgets::notice(sign, body, cx)
                } else {
                    div().pl(px(48.)).pr(px(16.)).child(body)
                };
                let card = card
                    .bg(p.panel)
                    .when(first, |d| d.rounded_t(px(CARD)))
                    .pb(px(if *last { 12. } else { 0. }))
                    .when(*last, |d| d.rounded_b(px(CARD)));
                div().when(first, |d| d.pt(px(8.))).child(card)
            }
        }
    }

    fn message(
        &self,
        pictures: &[bc_proto::Picture],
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
        let bubble = pending.is_none() && first && last && Messages::now(cx) == Messages::Bubble;
        let mut text = div()
            .when(!bubble, |d| d.flex_1())
            .min_w_0()
            .px(px(16.))
            .when(first, |d| d.pt(px(12.)))
            .when(last, |d| d.pb(px(12.)))
            .prose()
            .when(!pictures.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .children(self.sent(key, pictures))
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
                    .read12()
                    .text_color(p.text_2)
                    .hover(|s| s.underline())
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(key, cx))),
            );
        }
        let mut block = div()
            .debug_selector(|| "mine".into())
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
                let interactive = self
                    .view
                    .conversation()
                    .and_then(|t| t.read(cx).transcript())
                    .is_some_and(|t| t.live.interactive.is_some());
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
                        .read12()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(label)
                                .when(interactive && state == PendingState::Unsure, |d| {
                                    d.child("Check Terminal first.")
                                }),
                        )
                        .when(!interactive || state != PendingState::Waiting, |d| {
                            d.child(
                                div()
                                    .id("take-back")
                                    .debug_selector(|| "take-back".into())
                                    .text_color(p.text)
                                    .underline()
                                    .hover(|s| s.text_color(p.text_2))
                                    .child("Take back")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(TranscriptEvent::TakeBack(request))
                                    })),
                            )
                        }),
                );
            }
        } else {
            block = block.bg(p.mine);
        }
        div()
            .flex()
            .justify_end()
            .when(first, |d| d.pt(px(16.)))
            .when(last, |d| d.pb(px(8.)))
            .child(block)
    }
}
