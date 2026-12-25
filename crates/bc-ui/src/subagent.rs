//! How a subagent shows, in the conversation and in the panel.

use crate::format::{running, took};
use crate::marks::{Mark, mark};
use crate::theme::{AGE, Themed as _};
use crate::widgets::Type as _;
use bc_proto::{Millis, Status, Subagent};
use gpui::{App, Div, ParentElement as _, Styled as _, div, px};

/// How long it took, or takes so far.
pub fn time(s: &Subagent, now: Millis) -> Option<String> {
    match (s.status, s.ended) {
        (Status::Running, _) => Some(running(now.saturating_sub(s.at))),
        (_, ended) => ended.map(|at| took(at.saturating_sub(s.at))),
    }
}

/// What sort it is, and what it does now or did last.
pub fn doing(s: &Subagent, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .flex()
        .gap(px(8.))
        .min_w_0()
        .t12()
        .child(
            div()
                .cut()
                .flex_none()
                .max_w(px(160.))
                .text_color(p.text_2)
                .child(s.sort.clone()),
        )
        .child(
            div()
                .cut()
                .flex_1()
                .text_color(p.text_3)
                .child(s.line.clone()),
        )
}

/// Its state in a word, and its time.
pub fn state(s: &Subagent, now: Millis, cx: &App) -> Div {
    let p = cx.palette();
    let sign = Mark::of(s.status);
    let word = match s.status {
        Status::Running => "Working",
        Status::Done => "Done",
        Status::Failed => "Failed",
        Status::Stopped => "Stopped",
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .t12()
        .medium()
        .text_color(sign.map_or(p.text_3, |sign| sign.color(p)))
        .children(sign.map(|sign| mark(sign, cx)))
        .child(word)
        .children(time(s, now).map(|time| {
            div()
                .ml(px(4.))
                .min_w(px(AGE))
                .text_right()
                .figures()
                .text_color(p.text_3)
                .child(time)
        }))
}
