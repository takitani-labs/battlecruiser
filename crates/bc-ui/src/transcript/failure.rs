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

/// Only the account with this name goes on with the conversation for sure.
pub fn elsewhere(had: &str) -> String {
    format!("{had} had this conversation last. Choose that one to go on, or start a new thread.")
}

/// `had` is the account that had the conversation, if it is not this one.
pub fn explain(
    failure: &Failure,
    [agent, name, had]: [&str; 3],
    elapsed: Millis,
    now: Millis,
    last: bool,
    told: bool,
) -> Explanation {
    let mut detail = String::new();
    let mut copy = None;
    let (title, text) = match failure {
        Failure::NoProgram { path } => (
            format!("{agent} was not found"),
            format!(
                "There is nothing to run at {}. Install {agent}, then send your message again.",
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
                if told {
                    format!(
                        "Run this in a terminal, then send Continue. {agent} has your message already."
                    )
                } else {
                    "If you are online, run this in a terminal, then send your message again."
                        .into()
                },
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
                None => format!("{agent} did not say when it resets."),
            },
        ),
        Failure::SessionLost => (
            format!("{agent} no longer has this conversation"),
            "Your next message starts a new one. It does not know what is above.".into(),
        ),
        Failure::NoSession => (
            format!("{name} can't open this conversation"),
            elsewhere(had),
        ),
        Failure::Exited {
            code,
            signal,
            error,
        } => {
            let ended = match (code, signal) {
                (Some(code), _) => Some((
                    format!("{agent} stopped unexpectedly"),
                    format!("ended with code {code}"),
                )),
                (_, Some(signal)) => Some((
                    format!("{agent} was killed"),
                    format!("got signal {signal}"),
                )),
                _ => None,
            };
            if let Some((title, why)) = ended {
                detail.clone_from(error);
                (
                    title,
                    format!(
                        "The process {why} after {}. Your next message starts it again.",
                        took(elapsed)
                    ),
                )
            } else {
                (format!("{agent} could not be started"), error.clone())
            }
        }
        Failure::DaemonStopped => (
            format!("The daemon stopped while {agent} was working"),
            "Your next message continues the conversation.".into(),
        ),
        Failure::Agent { message } => (format!("{agent} reported an error"), message.clone()),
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
