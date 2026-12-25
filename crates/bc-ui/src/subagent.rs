//! How a subagent shows, in the conversation and in the panel.

use crate::format::{counted, running, took};
use crate::marks::{Mark, mark};
use crate::theme::{AGE, Themed as _};
use crate::widgets::Type as _;
use bc_proto::{Millis, Status, Subagent};
use gpui::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};

/// How long it took, or takes so far.
pub fn time(s: &Subagent, now: Millis) -> Option<String> {
    match (s.status, s.ended) {
        (Status::Running, _) => Some(running(now.saturating_sub(s.at))),
        (_, ended) => ended.map(|at| took(at.saturating_sub(s.at))),
    }
}

/// Tests find it by its words.
fn text(s: &Subagent, words: impl Into<SharedString>) -> Div {
    let words = words.into();
    div()
        .debug_selector(|| format!("{} says {words}", s.id.0))
        .child(words)
}

/// Whether there is nothing to say about it below its title. No row has a line without words.
pub fn is_bare(s: &Subagent) -> bool {
    s.sort.is_empty() && s.line.is_empty()
}

/// What sort it is, and what it does now or did last. For a line of 12 px.
///
/// The parts stand side by side in the row itself. A box around them would have their text measured once more.
pub fn doing(s: &Subagent, cx: &App) -> impl Iterator<Item = Div> + use<> {
    let p = cx.palette();
    let sort = (!s.sort.is_empty()).then(|| {
        let sort = text(s, &s.sort).cut().flex_none().max_w(px(160.));
        sort.mr(px(8.)).text_color(p.text_2)
    });
    let line = text(s, &s.line).cut().flex_1().text_color(p.text_3);
    sort.into_iter().chain([line])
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
    let word = text(s, word)
        .flex_none()
        .ml(px(if sign.is_some() { 4. } else { 12. }))
        .t12()
        .medium()
        .text_color(sign.map_or(p.text_3, |sign| sign.color(p)));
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
        text(s, calls)
            .flex_none()
            .ml(px(12.))
            .t12()
            .figures()
            .text_color(color),
    )
}
