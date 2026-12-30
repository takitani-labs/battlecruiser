use super::*;
use crate::format::counted;
use crate::link::Down;
use crate::marks::{Mark, mark};
use crate::store::Link;
use crate::widgets::{Look, action, icon, keycap_on_primary, ship};
use gpui::StatefulInteractiveElement as _;

const UNREACHABLE: &str = "Can't reach the daemon";

pub(super) fn connection(store: &Store) -> String {
    match (store.link(), store.remote_label()) {
        (Link::Connecting, Some(label)) => format!("Connecting to {label}"),
        (Link::Online, Some(label)) => format!("Connected to {label}"),
        (Link::Down(_), Some(label)) => format!("Disconnected from {label}"),
        (Link::Connecting, None) => "Starting the daemon".into(),
        (Link::Online, None) => "Daemon connected".into(),
        (Link::Down(_), None) => "Daemon disconnected".into(),
    }
}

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
    Choose,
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
    } else if !store.accounts().any(|a| a.in_use()) {
        Start::Choose
    } else if store.projects().next().is_none() {
        Start::NoProjects
    } else {
        Start::NoThread
    }
}

impl Shell {
    fn failure<'a>(&'a self, cx: &'a App) -> Option<(&'static str, &'a str, Option<&'a str>)> {
        if let Step::Failed(why) = &self.reload.at {
            return Some(("Could not reload", why, None));
        }
        let store = self.store.read(cx);
        let stayed = store.why_it_stayed().map(|log| {
            let what = "What runs goes on in the one before. Reload to try again.";
            ("The new daemon could not take over", what, Some(log))
        });
        warning(store).or(stayed)
    }

    pub(super) fn banner(&self, cx: &App) -> Option<Div> {
        let (title, reason, log) = self.failure(cx)?;
        let store = self.store.read(cx);
        let title = if store.is_remote() {
            connection(store)
        } else {
            title.to_owned()
        };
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
                        .child(icon("bc/cross.svg", 16., p.fault)),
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

    pub(super) fn start(&self, window: &Window, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let accounts = store.accounts().filter(|a| a.present).count();
        let used = store.accounts().filter(|a| a.in_use()).count();
        let found = counted(accounts as u64, "account");
        let none = if accounts == 1 {
            "Battlecruiser found 1 account and does not use it.".into()
        } else {
            format!("Battlecruiser found {found} and uses none of them.")
        };
        let screen = screen(store, accounts);
        let (title, body) = match screen {
            Start::Waiting if store.is_remote() && !self.visible(window) && self.starting => {
                let state = connection(store);
                return div()
                    .debug_selector(|| state.clone())
                    .size_full()
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(crate::widgets::waiting(state));
            }
            Start::Waiting => return div(),
            Start::Unreachable(why, _) => (UNREACHABLE, why),
            Start::NoAccounts => (
                "No account found",
                "Sign in to your agent in a terminal, for example with claude or codex. Then open this window again.",
            ),
            Start::Choose => ("Choose the accounts to use", none.as_str()),
            Start::NoProjects => (
                "Add a project to start",
                "Pick a folder and your agents run there. Threads from every project share the list on the left.",
            ),
            Start::NoThread => ("No thread open", ""),
        };
        let p = cx.palette();
        let symbol = match screen {
            Start::Unreachable(..) => {
                icon("icons/triangle-alert.svg", 48., p.fault).into_any_element()
            }
            _ => ship(128.).into_any_element(),
        };
        let state = connection(store);
        let info = div()
            .w(px(420.))
            .max_w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(div().mb(px(16.)).child(symbol))
            .child(div().heading().child(title))
            .when(!body.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(8.))
                        .t14()
                        .text_color(p.text_2)
                        .debug_selector(|| body.to_owned())
                        .child(body.to_owned()),
                )
            })
            .when(screen == Start::Choose, |d| {
                d.child(
                    action("choose-here", Look::Primary, cx)
                        .debug_selector(|| "choose here".into())
                        .mt(px(24.))
                        .h(px(40.))
                        .px(px(16.))
                        .child("Choose accounts")
                        .child(keycap_on_primary("Ctrl+,", true, cx))
                        .on_click(cx.listener(|s, _, w, cx| s.choose_accounts(w, cx))),
                )
            })
            .when(matches!(screen, Start::NoThread | Start::NoProjects), |d| {
                let bare = screen == Start::NoProjects;
                let (id, label, shortcut) = if bare {
                    ("add-here", "Add project", "Ctrl+O")
                } else {
                    ("new-here", "New thread", "Ctrl+N")
                };
                d.child(
                    action(id, Look::Primary, cx)
                        .mt(px(24.))
                        .h(px(40.))
                        .px(px(16.))
                        .child(icon("icons/plus.svg", 16., p.on_primary))
                        .child(label)
                        .child(keycap_on_primary(shortcut, true, cx))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if bare {
                                s.add_project(w, cx)
                            } else {
                                s.new_button(w, cx)
                            }
                        })),
                )
            })
            .child(
                div()
                    .mt(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .t12()
                    .text_color(p.text_2)
                    .map(|d| {
                        if let Start::Unreachable(_, log) = screen {
                            d.when(store.is_remote(), |d| {
                                d.debug_selector(|| state.clone()).child(state)
                            })
                            .children(log.map(its_log))
                        } else {
                            let online = *store.link() == Link::Online;
                            let sign = if online { Mark::Done } else { Mark::Background };
                            d.child(mark(sign, cx))
                                .debug_selector(|| state.clone())
                                .child(state)
                                .child(div().mx(px(4.)).w(px(1.)).h(px(12.)).bg(p.line))
                                .map(|d| {
                                    if used == 0 {
                                        d.child(format!("{found} found"))
                                    } else {
                                        d.child(
                                            action("in-use", Look::Ghost, cx)
                                                .debug_selector(|| "in use".into())
                                                .t12()
                                                .h(px(20.))
                                                .px(px(4.))
                                                .child(format!(
                                                    "{} in use",
                                                    counted(used as u64, "account")
                                                ))
                                                .on_click(cx.listener(|s, _, w, cx| {
                                                    s.choose_accounts(w, cx)
                                                })),
                                        )
                                    }
                                })
                        }
                    }),
            );
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(24.))
            .pb(px(48.))
            .child(info)
    }
}

#[cfg(test)]
mod tests;
