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
    /// The daemon sends what was said while another agent was here.
    History,
    /// The account with this label had the conversation, and another one can be refused it.
    Elsewhere(String),
}

impl Knows {
    pub fn of(t: &Transcript, account: &Account, store: &Store) -> Self {
        let same = |id: AccountId| store.account(id).filter(|a| a.engine == account.engine);
        let last = last(t).and_then(same);
        match t.live.sessions.iter().find_map(|id| same(*id)) {
            Some(had) if had.id != account.id && !account.shares => {
                Self::Elsewhere(store.label(had))
            }
            Some(had) if last.is_some() => {
                let seen = had.id == account.id || account.engine == "claude";
                if seen { Self::All } else { Self::Perhaps }
            }
            None if last.is_some() && t.live.sessions.is_empty() => Self::Nothing,
            None if t.page.turns.is_empty() => Self::Nothing,
            _ => Self::History,
        }
    }

    fn text(&self, label: &str, fallback: Option<&str>) -> String {
        let runs = format!("The next message runs on {label}.");
        let runs = fallback.unwrap_or(&runs);
        match self {
            Self::All if fallback.is_none() => format!("{runs} The conversation goes with it."),
            Self::Nothing | Self::All | Self::Perhaps => runs.into(),
            Self::History if fallback.is_none() => {
                format!("{label} will receive recent messages from this thread when you send.")
            }
            Self::History => {
                format!("{runs} It will also receive recent messages from this thread.")
            }
            Self::Elsewhere(had) => elsewhere(had),
        }
    }
}

/// The account that had the conversation last. A turn from before the thread names none: until there is a newer one, it is
/// the account that the session is for.
fn last(t: &Transcript) -> Option<AccountId> {
    let turn = t.page.turns.last()?;
    turn.account.or_else(|| t.live.sessions.first().copied())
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
        let moved = t.and_then(self::last).is_some_and(|id| id != account.id);
        (moved || fallback.is_some() || matches!(knows, Knows::Elsewhere(_)))
            .then(|| knows.text(&store.label(account), fallback))
    }
}
