mod blocks;
mod text;

use super::body::Content;
use super::rows::{Key, Kind, Row};
use super::{Transcript, TranscriptEvent, now};
use crate::format::{clock, count, running, took};
use crate::marks::{self, Mark};
use crate::previews::View;
use crate::theme::{Palette, Themed as _};
use crate::widgets::{self, Type as _};
use bc_proto::{AccountId, PendingState, Status};
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, svg,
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
            .max_w(px(860.))
            .child(draw.content())
            .when(focus, |d| {
                d.child(div().absolute().inset_0().border_2().border_color(p.text))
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
                Content::Markdown(segment) => self.markdown(segment, false, *last),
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
                div().pl(px(44.)).child(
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
                .pl(px(44.))
                .py(px(4.))
                .t12()
                .text_color(p.text_2)
                .child(self.plain()),
            Kind::Footer {
                at,
                account,
                answer,
            } => div()
                .pl(px(44.))
                .h(px(20.))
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
                            .hover(|s| s.underline())
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| this.copy_key(key, cx))),
                    )
                })
                .when(self.view.model.multiple, |d| {
                    d.child(self.view.model.name(*account).to_owned())
                }),
            Kind::Divider { flag, at, .. } => {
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
                        .child(
                            div()
                                .w(px(32.))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .children(flag.map(|id| marks::flag(id, px(16.), cx))),
                        )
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
                .pl(px(44.))
                .pr(px(12.))
                .py(px(3.))
                .t12()
                .text_color(p.text_2)
                .when(*warning, |d| d.bg(p.ask_ground).text_color(p.text))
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
                        .pl(px(44.))
                        .pr(px(12.))
                        .pb(px(10.))
                        .bg(if *limit { p.panel } else { p.fault_ground })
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
        let mut text = div()
            .flex_1()
            .min_w_0()
            .px(px(12.))
            .when(first, |d| d.pt(px(5.)))
            .when(last, |d| d.pb(px(6.)))
            .t14()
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
                d.child(self.plain().max_w(px(664.)))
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
            .w_full()
            .flex()
            .child(if first {
                widgets::hoist(account, cx)
            } else {
                div().w(px(32.)).flex_none().bg(p.tone(account).tint)
            })
            .child(text);
        if let Some(state) = pending {
            block = block
                .text_color(p.text_2)
                .border_color(p.line)
                .border_r_1()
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
                        .pt(px(6.))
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
            .when(first, |d| d.pt(px(12.)))
            .when(last, |d| d.pb(px(12.)))
            .child(block)
    }

    fn call(&self) -> Div {
        let p = self.p;
        let key = self.row.key;
        let open = self.view.model.open.contains(&key);
        let mut right = div()
            .flex()
            .flex_none()
            .ml(px(16.))
            .gap(px(12.))
            .t12()
            .text_color(p.text_3);
        let mut mark = None;
        let (label, detail, mono) = match &self.row.kind {
            Kind::Fold {
                label,
                detail,
                failed,
            } => {
                if *failed > 0 {
                    right = right.child(format!("{} failed", count(*failed as u64)));
                }
                (label.clone(), detail.clone(), false)
            }
            Kind::Call {
                tool,
                status,
                at,
                ended,
            } => {
                let failed = *status == Status::Failed;
                let running_call = *status == Status::Running;
                mark = if failed {
                    Some(marks::mark(Mark::Cross, p.fault))
                } else if running_call {
                    Some(marks::mark(Mark::Ring, p.text_2))
                } else {
                    None
                };
                if !tool.note.is_empty() {
                    right = right.child(
                        div()
                            .max_w(px(150.))
                            .cut()
                            .when(failed, |d| d.text_color(p.fault))
                            .child(short(&tool.note)),
                    );
                }
                if let Some(diff) = tool.changed {
                    right = right
                        .child(div().text_color(p.add).child(format!("+{}", diff.added)))
                        .child(div().text_color(p.del).child(format!("-{}", diff.removed)));
                }
                if running_call {
                    right = right.child(running(now().saturating_sub(*at)));
                } else if let Some(end) = ended
                    && end.saturating_sub(*at) >= 1000
                {
                    right = right.child(took(end.saturating_sub(*at)));
                }
                (short(&tool.label), short(&tool.detail), true)
            }
            _ => return div(),
        };
        let chevron = if open {
            "bc/chev-down.svg"
        } else {
            "bc/chev-right.svg"
        };
        div().child(
            div()
                .id("toggle")
                .relative()
                .w_full()
                .h(px(24.))
                .pr(px(12.))
                .t13()
                .text_color(p.text_2)
                .flex()
                .items_center()
                .hover(|s| s.bg(p.panel))
                .on_click(
                    self.cx
                        .listener(move |this, _, _, cx| this.activate(key, cx)),
                )
                .child(
                    div()
                        .w(px(32.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .children(mark),
                )
                .child(
                    svg()
                        .absolute()
                        .left(px(28.))
                        .size(px(12.))
                        .path(chevron)
                        .text_color(p.text_3),
                )
                .child(div().ml(px(12.)).cut().child(label))
                .child(
                    div()
                        .ml(px(12.))
                        .cut()
                        .when(mono, |d| d.flex_1().mono())
                        .when(!mono, |d| d.t12())
                        .text_color(p.text_3)
                        .child(detail),
                )
                .child(right),
        )
    }
}

fn short(s: &str) -> SharedString {
    let end = s.floor_char_boundary(1024);
    let first = s[..end].lines().next().unwrap_or_default();
    if first.len() < s.len() {
        format!("{first}...").into()
    } else {
        first.into()
    }
}
