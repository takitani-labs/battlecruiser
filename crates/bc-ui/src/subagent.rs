//! How an entry of a thread's list shows, in the conversation and in the panel.

use crate::format::{counted, running, took};
use crate::marks::{Mark, mark};
use crate::names::{initials, logo_of};
use crate::store::Store;
use crate::theme::{AGE, SMALL, Themed as _};
use crate::widgets::{Type as _, icon};
use bc_proto::{Account, ItemId, Millis, Sort, State, Status, Subagent, Thread, ThreadId};
use gpui::{
    App, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use std::borrow::Cow;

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

/// Subagents of `thread`, plus any delegated threads (`Thread::opened_by`) from older runs that have no item in `thread`.
pub fn merged<'a>(thread: ThreadId, list: &'a [Subagent], store: &Store) -> Cow<'a, [Subagent]> {
    let extra: Vec<Subagent> = store
        .threads()
        .filter(|t| t.opened_by == Some(thread))
        .filter(|t| !list.iter().any(|s| s.opened == Some(t.id)))
        .map(|t| from_thread(t, store))
        .collect();
    if extra.is_empty() {
        return Cow::Borrowed(list);
    }
    let mut all = list.to_vec();
    all.extend(extra);
    all.sort_unstable_by_key(|s| s.id);
    Cow::Owned(all)
}

fn from_thread(t: &Thread, store: &Store) -> Subagent {
    let account = store.account(t.config.account);
    let runs = t.closed.is_none()
        && matches!(
            t.state,
            State::Working | State::Approval | State::Question | State::Background
        );
    let status = if runs {
        Status::Running
    } else if matches!(t.state, State::Failed | State::Limited { .. }) {
        Status::Failed
    } else {
        Status::Done
    };
    let model = t
        .config
        .model
        .as_deref()
        .and_then(|id| {
            account
                .and_then(|a| a.models.iter().find(|m| m.id == id))
                .map(|m| m.name.as_str())
                .or(Some(id))
        })
        .or_else(|| account.and_then(|a| a.default_model_name()));
    let effort =
        t.config.effort.as_deref().or_else(|| {
            account.and_then(|a| a.effective_default_effort(t.config.model.as_deref()))
        });
    let sort = match (model, effort) {
        (Some(model), Some(effort)) if !effort.is_empty() => format!("{model} · {effort}"),
        (Some(model), _) => model.to_owned(),
        (None, _) => account
            .map(|a| {
                if a.agent.is_empty() {
                    a.engine.clone()
                } else {
                    a.agent.clone()
                }
            })
            .unwrap_or_default(),
    };
    Subagent {
        id: ItemId(t.id.0),
        work: None,
        parent: None,
        account: Some(t.config.account),
        engine: account.map(|a| a.engine.clone()),
        opened: Some(t.id),
        title: t.title.clone(),
        sort,
        status,
        at: t.since,
        ended: (!runs).then_some(t.returned),
        calls: 0,
        line: String::new(),
    }
}

/// A short two-letter badge for `account` when more than one account of the same engine is in use.
pub fn account_badge(account: &Account, store: &Store) -> Option<String> {
    if account.name.is_empty() || account.name == "default" {
        return None;
    }
    let same = store
        .accounts()
        .filter(|a| a.in_use() && a.engine == account.engine)
        .count();
    if same < 2 {
        return None;
    }
    let letters = initials(&account.name);
    (!letters.is_empty()).then_some(letters)
}

/// Provider mark with an optional horizontal corner monogram for outside/delegated agents when multiple accounts of
/// that engine are in use.
pub fn badge_icon(
    s: &Subagent,
    account: Option<&Account>,
    store: Option<&Store>,
    size: f32,
    cx: &App,
) -> Div {
    let p = cx.palette();
    let pic = picture(s, account);
    let ink = p.agent(pic).unwrap_or(p.text_2);
    let badge = s
        .engine
        .as_ref()
        .and(account)
        .zip(store)
        .and_then(|(a, store)| account_badge(a, store));
    div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(icon(pic, size, ink))
        .when_some(badge, |d, letters| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(-3.))
                    .right(px(-5.))
                    .px(px(2.5))
                    .rounded(px(SMALL))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.line)
                    .whitespace_nowrap()
                    .text_size(px(8.))
                    .line_height(px(10.))
                    .medium()
                    .text_color(p.text_2)
                    .child(letters),
            )
        })
}

/// What a delegated thread asks for when it needs the person right now.
pub fn attention(s: &Subagent, store: Option<&Store>) -> Option<(Mark, &'static str)> {
    let child = s.opened.and_then(|id| store?.thread(id))?;
    if child.closed.is_some() {
        return None;
    }
    match child.state {
        State::Approval => Some((Mark::Approval, "Approval")),
        State::Question => Some((Mark::Question, "Question")),
        _ => None,
    }
}

/// Its state in a word, and its time, surfacing approval or question for delegated threads.
pub fn state_of(
    s: &Subagent,
    store: Option<&Store>,
    now: Millis,
    cx: &App,
) -> impl Iterator<Item = Div> + use<> {
    let p = cx.palette();
    let (sign, word) = match attention(s, store) {
        Some((sign, word)) => (Some(sign), word.to_owned()),
        None => {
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
            (sign, word)
        }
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
        opened: None,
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
