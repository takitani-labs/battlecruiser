use crate::format::{clock, short_path, took};
use bc_proto::{Failure, Millis};
use gpui::SharedString;

#[derive(Debug, PartialEq)]
pub struct Explanation {
    pub title: String,
    pub text: String,
    pub detail: String,
    pub limit: bool,
    pub choose: bool,
    pub command: Option<SharedString>,
}

pub fn explain(
    failure: &Failure,
    name: &str,
    elapsed: Millis,
    now: Millis,
    last: bool,
) -> Explanation {
    let mut detail = String::new();
    let mut copy = None;
    let (title, text) = match failure {
        Failure::NoProgram { path } => (
            "Claude Code was not found".into(),
            format!(
                "There is nothing to run at {}. Install Claude Code, then send your message again.",
                short_path(path)
            ),
        ),
        Failure::NoFolder { path } => (
            format!("The folder {} is gone", short_path(path)),
            "You can read this thread. Put the folder back to go on.".into(),
        ),
        Failure::SignedOut { command } => {
            detail.clone_from(command);
            if last {
                copy = Some(command.into());
            }
            (
                format!("{name} is not signed in"),
                "Run this in a terminal, then send Continue. Claude has your message already."
                    .into(),
            )
        }
        Failure::Limit { name: limit, until } => (
            format!("{name} reached its {limit}"),
            match until {
                Some(at) if *at > now => format!(
                    "It resets at {}, in {}.",
                    clock(*at, now),
                    took(at.saturating_sub(now))
                ),
                Some(at) => format!("It reset at {}.", clock(*at, now)),
                None => "Claude did not say when it resets.".into(),
            },
        ),
        Failure::SessionLost => (
            "Claude no longer has this conversation".into(),
            "Your next message starts a new one. It does not know what is above.".into(),
        ),
        Failure::NoSession => (
            format!("{name} can't open this conversation"),
            "Its profile does not share its projects folder with the account before it.".into(),
        ),
        Failure::Exited {
            code,
            signal,
            error,
        } => {
            let ended = match (code, signal) {
                (Some(code), _) => Some((
                    "Claude stopped unexpectedly",
                    format!("ended with code {code}"),
                )),
                (_, Some(signal)) => Some(("Claude was killed", format!("got signal {signal}"))),
                _ => None,
            };
            if let Some((title, why)) = ended {
                detail.clone_from(error);
                (
                    title.into(),
                    format!(
                        "The process {why} after {}. Your next message starts it again.",
                        took(elapsed)
                    ),
                )
            } else {
                ("Claude could not be started".into(), error.clone())
            }
        }
        Failure::DaemonStopped => (
            "The daemon stopped while Claude was working".into(),
            "Your next message continues the conversation.".into(),
        ),
        Failure::Agent { message } => ("Claude reported an error".into(), message.clone()),
    };
    Explanation {
        title,
        text,
        detail,
        command: copy,
        limit: matches!(failure, Failure::Limit { .. }),
        choose: last
            && matches!(
                failure,
                Failure::NoSession | Failure::SignedOut { .. } | Failure::Limit { .. }
            ),
    }
}
