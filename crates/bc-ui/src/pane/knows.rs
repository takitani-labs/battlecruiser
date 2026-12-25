use super::Pane;
use crate::store::Store;
use crate::transcript::elsewhere;
use bc_proto::{Account, AccountId, Transcript};
use gpui::App;

/// What an account has of a thread when the next message goes to it.
#[derive(PartialEq)]
pub(super) enum Knows {
    /// No agent has a conversation here.
    Nothing,
    All,
    /// Its agent goes on with what another account had, but nobody has seen that with two real accounts yet.
    Perhaps,
    /// Another agent was at work here since, or its own never was.
    Part,
    /// The account with this label had the conversation, and another one can be refused it.
    Elsewhere(String),
}

impl Knows {
    pub fn of(t: &Transcript, account: &Account, store: &Store) -> Self {
        let same = |id: AccountId| store.account(id).filter(|a| a.engine == account.engine);
        let last = t.page.turns.last().and_then(|turn| same(turn.account));
        match t.live.sessions.iter().find_map(|id| same(*id)) {
            Some(had) if had.id != account.id && !account.shares => {
                Self::Elsewhere(store.label(had))
            }
            Some(had) if last.is_some() => match had.id == account.id || account.engine == "claude"
            {
                true => Self::All,
                false => Self::Perhaps,
            },
            None if t.live.sessions.is_empty() => Self::Nothing,
            _ => Self::Part,
        }
    }

    fn text(&self, agent: &str, label: &str, fallback: Option<&str>) -> String {
        let runs = format!("The next message runs on {label}.");
        let runs = fallback.unwrap_or(&runs);
        match self {
            Self::All if fallback.is_none() => format!("{runs} The conversation goes with it."),
            Self::Nothing | Self::All | Self::Perhaps => runs.into(),
            Self::Part => format!("{agent} knows only its own part of this thread. {runs}"),
            Self::Elsewhere(had) => elsewhere(had),
        }
    }
}

impl Pane {
    /// What to know before the next message is sent.
    pub(super) fn next_message(&self, cx: &App) -> Option<String> {
        let store = self.store.read(cx);
        let config = self.config(cx)?;
        let account = store.account(config.account)?;
        let t = self.conversation(cx);
        let last = t.and_then(|t| t.page.turns.last());
        let fallback = (self.current()?.fallback.as_ref())
            .filter(|(chosen, turn, _)| *chosen == config && *turn == last.map(|t| t.id))
            .map(|(.., text)| text.as_str());
        let knows = t.map_or(Knows::Nothing, |t| Knows::of(t, account, store));
        let moved = last.is_some_and(|turn| turn.account != account.id);
        (moved || fallback.is_some() || matches!(knows, Knows::Elsewhere(_)))
            .then(|| knows.text(&account.agent, &store.label(account), fallback))
    }
}
