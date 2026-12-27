//! How an entry of a thread's list shows, in the conversation and in the panel.

use crate::format::{counted, running, took};
use crate::marks::{Mark, mark};
use crate::names::logo_of;
use crate::theme::{AGE, Themed as _};
use crate::widgets::Type as _;
use bc_proto::{Account, Millis, Sort, Status, Subagent};
use gpui::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div, px,
};

/// How long it took, or takes so far.
pub fn time(s: &Subagent, now: Millis) -> Option<String> {
    if s.at == 0 || s.ended == Some(0) {
        return None;
    }
    match (s.status, s.ended) {
        (Status::Running, _) => Some(running(now.saturating_sub(s.at))),
        (_, ended) => ended.map(|at| took(at.saturating_sub(s.at))),
    }
}

/// Tests find it by its words.
fn text(s: &Subagent, words: impl Into<String>) -> Div {
    let words = SharedString::from(words.into());
    div()
        .debug_selector(|| format!("{} says {words}", s.id.0))
        .child(words)
}

/// Whether there is nothing to say about it below its title. No row has a line without words.
pub fn is_bare(s: &Subagent) -> bool {
    s.sort.is_empty() && s.line.is_empty()
}

/// `account` is the one of the subagent.
pub fn picture(s: &Subagent, account: Option<&Account>) -> &'static str {
    match s.work.as_ref().map(|work| &work.sort) {
        None => {
            let engine = s.engine.as_ref().or(account.map(|a| &a.engine));
            engine.and_then(|e| logo_of(e)).unwrap_or("bc/branches.svg")
        }
        Some(Sort::Command) => "icons/square-terminal.svg",
        Some(Sort::Monitor) => "icons/eye.svg",
        Some(Sort::Other(_)) => "icons/settings-2.svg",
    }
}

/// The command, unless the title says it already.
pub fn typed(s: &Subagent) -> Option<&str> {
    let command = s.work.as_ref().map(|work| work.command.as_str());
    command.filter(|command| *command != s.title && !command.is_empty())
}

/// What sort it is, and in `line` what it does now or did last. For a line of 12 px.
///
/// The parts stand side by side in the row itself. A box around them would have their text measured once more.
pub fn doing(s: &Subagent, line: &str, cx: &App) -> impl Iterator<Item = Div> + use<> {
    let p = cx.palette();
    let sort = (!s.sort.is_empty()).then(|| {
        let sort = text(s, &s.sort).cut().flex_none().max_w(px(160.));
        sort.mr(px(8.)).text_color(p.text_2)
    });
    let line = text(s, line).cut().flex_1().text_color(p.text_3);
    sort.into_iter().chain([line])
}

/// Its state in a word, and its time.
pub fn state(s: &Subagent, now: Millis, cx: &App) -> impl Iterator<Item = Div> + use<> {
    let p = cx.palette();
    let sign = Mark::of(s.status);
    let word = match (s.status, &s.work) {
        (Status::Running, None) => "Working".into(),
        (Status::Running, Some(_)) => "Running".into(),
        (Status::Done, _) => "Done".into(),
        (Status::Failed, Some(work)) if !matches!(&*work.note, "" | "failed") => {
            format!("Failed, {}", work.note)
        }
        (Status::Failed, _) => "Failed".into(),
        (Status::Stopped, _) => "Stopped".into(),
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

#[test]
fn unknown_times_have_no_duration() {
    let mut s = Subagent {
        id: bc_proto::ItemId(1),
        work: None,
        parent: None,
        account: None,
        engine: None,
        title: String::new(),
        sort: String::new(),
        status: Status::Done,
        at: 0,
        ended: Some(5000),
        calls: 0,
        line: String::new(),
    };
    assert_eq!(time(&s, 6000), None);
    s.at = 5000;
    s.ended = Some(0);
    assert_eq!(time(&s, 6000), None);
}
