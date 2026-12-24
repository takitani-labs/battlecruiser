use super::*;
use crate::format::counted;
use crate::link::Down;
use crate::marks::{Mark, mark};
use crate::store::Link;
use crate::widgets::{Look, button};
use gpui::StatefulInteractiveElement as _;

const UNREACHABLE: &str = "Can't reach the daemon";

fn warning(store: &Store) -> Option<(&'static str, &str, Option<&str>)> {
    match store.link() {
        Link::Down(Down::Lost(_)) => Some((
            "Lost the connection to the daemon",
            "Trying again. You can keep reading. Your text is kept.",
            None,
        )),
        Link::Down(Down::Unreachable { why, log }) if store.is_known() => {
            Some((UNREACHABLE, why, log.as_deref()))
        }
        _ => None,
    }
}

fn its_log(path: &str) -> String {
    format!("Its log: {path}")
}

#[derive(Debug, PartialEq)]
enum Start<'a> {
    Waiting,
    Unreachable(&'a str, Option<&'a str>),
    NoAccounts,
    NoProjects,
    NoThread,
}

fn screen(store: &Store, accounts: usize) -> Start<'_> {
    if !store.is_known() {
        return match store.link() {
            Link::Down(Down::Unreachable { why, log }) => Start::Unreachable(why, log.as_deref()),
            _ => Start::Waiting,
        };
    }
    if accounts == 0 {
        Start::NoAccounts
    } else if store.projects().next().is_none() {
        Start::NoProjects
    } else {
        Start::NoThread
    }
}

impl Shell {
    pub(super) fn banner(&self, cx: &App) -> Option<Div> {
        let (title, reason, log) = warning(self.store.read(cx))?;
        let p = cx.palette();
        Some(
            div()
                .w_full()
                .flex()
                .flex_none()
                .gap(px(12.))
                .bg(p.fault_ground)
                .child(
                    div()
                        .size(px(32.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(p.fault)
                        .child(mark(Mark::Cross, p.display)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(12.))
                        .py(px(6.))
                        .flex()
                        .flex_wrap()
                        .gap_x(px(12.))
                        .child(div().bold().child(title))
                        .child(div().text_color(p.text_2).child(reason.to_owned()))
                        .children(log.map(|log| div().text_color(p.text_2).child(its_log(log)))),
                ),
        )
    }

    pub(super) fn start(&self, sidebar: bool, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let accounts = store.accounts().filter(|a| a.present).count();
        let screen = screen(store, accounts);
        let (title, body) = match screen {
            Start::Waiting => return div(),
            Start::Unreachable(why, _) => (UNREACHABLE, why),
            Start::NoAccounts => (
                "No Claude account found",
                "Sign in with claude in a terminal, or put a profile folder in ~/.claude-profiles. Then open this window again.",
            ),
            Start::NoProjects => (
                "Add a project to start",
                "Pick a folder and Claude Code runs there. Threads from every project share the list on the left.",
            ),
            Start::NoThread => ("No thread open", ""),
        };
        let p = cx.palette();
        let status = |line: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .t12()
                .text_color(p.text_2)
                .child(mark(Mark::Disc, p.text_2))
                .child(line)
        };
        let info = div()
            .w(px(440.))
            .max_w_full()
            .child(div().t16().child(title))
            .when(!body.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(4.))
                        .when(screen == Start::NoAccounts, |d| d.max_w(px(400.)))
                        .t14()
                        .text_color(p.text_2)
                        .child(body.to_owned()),
                )
            })
            .when(screen == Start::NoThread, |d| {
                d.child(
                    div().mt(px(12.)).flex().child(
                        button("new-here", "New thread", Look::Primary, cx)
                            .on_click(cx.listener(|s, _, w, cx| s.new_button(w, cx))),
                    ),
                )
            })
            .when(screen == Start::NoProjects && !sidebar, |d| {
                d.child(
                    div().mt(px(12.)).flex().child(
                        button("add-here", "Add project", Look::Primary, cx)
                            .on_click(cx.listener(|s, _, w, cx| s.add_project(w, cx))),
                    ),
                )
            })
            .child(div().mt(px(20.)).flex().flex_col().gap(px(4.)).map(|d| {
                if let Start::Unreachable(_, log) = screen {
                    d.t12().text_color(p.text_2).children(log.map(its_log))
                } else {
                    let state = match store.link() {
                        Link::Connecting => "Starting the daemon",
                        Link::Online => "Daemon connected",
                        Link::Down(_) => "Daemon disconnected",
                    };
                    d.child(status(state.into())).child(status(format!(
                        "{} found",
                        counted(accounts as u64, "account")
                    )))
                }
            }));
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.))
            .child(info)
    }
}

#[cfg(test)]
mod tests;
