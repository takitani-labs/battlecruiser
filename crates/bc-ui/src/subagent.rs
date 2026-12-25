//! How a subagent shows, in the conversation and in the panel.

use crate::format::{counted, running, took};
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

/// What sort it is, and what it does now or did last. For a line of 12 px.
///
/// The parts stand side by side in the row itself. A box around them would have their text measured once more.
pub fn doing(s: &Subagent, cx: &App) -> [Div; 2] {
    let p = cx.palette();
    let sort = div().cut().flex_none().max_w(px(160.)).mr(px(8.));
    let line = div().cut().flex_1().text_color(p.text_3);
    [
        sort.text_color(p.text_2).child(s.sort.clone()),
        line.child(s.line.clone()),
    ]
}

/// Its state in a word, and its time.
pub fn state(s: &Subagent, now: Millis, cx: &App) -> impl Iterator<Item = Div> + use<> {
    let p = cx.palette();
    let sign = Mark::of(s.status);
    let word = match s.status {
        Status::Running => "Working",
        Status::Done => "Done",
        Status::Failed => "Failed",
        Status::Stopped => "Stopped",
    };
    let word = div()
        .flex_none()
        .ml(px(if sign.is_some() { 4. } else { 12. }))
        .t12()
        .medium()
        .text_color(sign.map_or(p.text_3, |sign| sign.color(p)))
        .child(word);
    let sign = sign.map(|sign| div().flex_none().ml(px(12.)).child(mark(sign, cx)));
    let time = time(s, now).map(|time| {
        div()
            .flex_none()
            .ml(px(8.))
            .min_w(px(AGE))
            .t12()
            .medium()
            .figures()
            .text_right()
            .text_color(p.text_3)
            .child(time)
    });
    sign.into_iter().chain([word]).chain(time)
}

/// How many calls it has made, once there are any.
pub fn calls(s: &Subagent, cx: &App) -> Option<Div> {
    let calls = (s.calls > 0).then(|| counted(s.calls.into(), "call"))?;
    let color = cx.palette().text_3;
    Some(
        div()
            .flex_none()
            .ml(px(12.))
            .t12()
            .figures()
            .text_color(color)
            .child(calls),
    )
}
