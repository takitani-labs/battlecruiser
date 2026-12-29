use super::{Pane, PaneEvent, Setting, Showing, knows::Knows, now};
use crate::format::{clock, counted};
use crate::names::logo;
use crate::picker::{Choice, Picker, PickerEvent, Symbol};
use crate::store::Store;
use bc_proto::{
    Account, AccountId, Call, Config, Failure, Mode, ModeChoice, Model, Outcome, Place, Reply,
    State,
};
use gpui::{App, AppContext as _, Context, Entity, Subscription, Window};
use std::time::Duration;

pub(super) struct Menu {
    pub what: Setting,
    pub picker: Entity<Picker<Config>>,
    config: Option<Config>,
    pub disabled: bool,
    pub note: String,
    _events: Subscription,
}

fn default_config(account: &Account) -> Config {
    Config {
        account: account.id,
        model: None,
        effort: None,
        ultracode: false,
        mode: None,
    }
}

fn chosen_mode<'a>(account: &'a Account, config: &Config) -> Option<&'a ModeChoice> {
    let id = config.mode.as_ref()?;
    account.modes.iter().find(|m| m.id == *id)
}

/// What the agent may do in this thread.
pub(super) fn mode(account: &Account, config: &Config) -> Option<Mode> {
    match chosen_mode(account, config) {
        Some(chosen) => Some(Mode {
            name: chosen.name.clone(),
            full: false,
        }),
        None => account.mode.clone(),
    }
}

fn model<'a>(account: &'a Account, config: &Config) -> Option<&'a Model> {
    let named = |id: &String| account.models.iter().find(|m| m.id == *id);
    match &config.model {
        Some(id) => named(id),
        // An account can name its model as the list does not. The first is the agent's own default.
        None => (account.model.as_ref().and_then(named)).or(account.models.first()),
    }
}

/// What it runs on when nobody chooses. One that the list lacks has only its id.
fn default_model(account: &Account) -> Option<&String> {
    let first = account.models.first().map(|m| &m.name);
    let Some(id) = &account.model else {
        return first;
    };
    let named = account.models.iter().find(|m| m.id == *id);
    Some(named.map_or(id, |m| &m.name))
}

fn default_effort<'a>(account: &'a Account, config: &Config) -> Option<&'a String> {
    let model = model(account, config)?;
    // An agent takes another one when the model lacks what the account is set to, and does not say which.
    let has = |effort: &&String| model.efforts.contains(effort);
    model
        .effort
        .as_ref()
        .or(account.effort.as_ref())
        .filter(has)
}

/// It does nothing on the other models, also when it is on.
fn ultracode(account: &Account, config: &Config) -> bool {
    config.ultracode && model(account, config).is_some_and(|m| m.ultracode)
}

#[derive(PartialEq, Debug)]
pub(super) enum Efforts {
    /// One that was chosen earlier stays in sight when the model has none.
    Offered,
    /// Which ones there are is not known yet.
    Later,
    None,
}

pub(super) fn efforts(account: &Account, config: &Config) -> Efforts {
    match model(account, config) {
        _ if config.effort.is_some() => Efforts::Offered,
        Some(model) if model.efforts_later => Efforts::Later,
        Some(model) if model.efforts.is_empty() => Efforts::None,
        None if account.models.is_empty() => Efforts::Later,
        _ => Efforts::Offered,
    }
}

/// What runs when nobody chose, by its name where that is known.
fn default_label(name: Option<&String>, what: &str) -> String {
    match name {
        Some(name) => format!("{name} (default)"),
        None => format!("Default {what}"),
    }
}

/// An account can be gone, and its thread still names the model.
pub(super) fn model_label(account: Option<&Account>, config: Option<&Config>) -> String {
    let chosen = config.and_then(|config| {
        let id = config.model.as_ref()?;
        let known = account.and_then(|a| model(a, config));
        Some(known.map_or(id, |m| &m.name).clone())
    });
    chosen.unwrap_or_else(|| default_label(account.and_then(default_model), "model"))
}

pub(super) fn effort_label(account: Option<&Account>, config: Option<&Config>) -> String {
    let set = account.zip(config);
    let chosen = config.and_then(|c| c.effort.as_ref());
    let default = set.and_then(|(a, c)| default_effort(a, c));
    if set.is_some_and(|(a, c)| ultracode(a, c)) {
        // There is no room for more words in a small window.
        let effort = chosen.or(default).map_or("Default effort", |e| e);
        return format!("{effort}, ultracode");
    }
    match chosen {
        Some(effort) => effort.clone(),
        None if set.is_some_and(|(a, c)| efforts(a, c) == Efforts::Later) => {
            "Default effort for now".into()
        }
        None => default_label(default, "effort"),
    }
}

pub(super) fn limit(account: &Account, now: i64) -> Option<String> {
    let until = account.limited_until.filter(|at| *at > now)?;
    Some(format!("limit until {}", clock(until, now)))
}

fn normalize(
    config: &mut Config,
    account: &Account,
    label: &str,
    previous: Option<&Account>,
) -> Option<String> {
    let mut fallback = None;
    if let Some(id) = &config.model
        && model(account, config).is_none()
    {
        let name = previous
            .and_then(|a| model(a, config))
            .map_or(id, |m| &m.name);
        let why = if account.models.is_empty() {
            format!("The models of {label} are not known yet.")
        } else {
            format!("{label} has no {name}.")
        };
        fallback = Some(format!("{why} The next message runs on its default model."));
        config.model = None;
    }
    let model = model(account, config);
    if let Some(effort) = config
        .effort
        .take_if(|effort| !model.is_some_and(|m| m.efforts.contains(effort)))
    {
        let name = model.map_or(label, |m| &m.name);
        let why = if efforts(account, config) == Efforts::Later {
            format!("The efforts of {name} are not known yet.")
        } else {
            format!("{name} has no {effort} effort.")
        };
        fallback
            .get_or_insert_with(|| format!("{why} The next message runs on its default effort."));
    }
    if config.ultracode && !ultracode(account, config) {
        config.ultracode = false;
        let name = model.map_or(label, |m| &m.name);
        fallback.get_or_insert_with(|| {
            format!("{name} has no ultracode. The next message runs without it.")
        });
    }
    if config.mode.is_some() && chosen_mode(account, config).is_none() {
        let name = previous
            .and_then(|a| chosen_mode(a, config))
            .map_or("such", |m| &m.name);
        let mut told = format!("{label} has no {name} mode.");
        if let Some(mode) = &account.mode {
            told.push_str(&format!(" The next message runs in {}.", mode.name));
        }
        config.mode = None;
        // It can allow more than the person chose, so the others do not hide it.
        fallback = Some(match fallback {
            Some(other) => format!("{told} {other}"),
            None => told,
        });
    }
    fallback
}

fn in_turn(state: State) -> bool {
    matches!(state, State::Working | State::Question | State::Approval)
}

fn choices(
    store: &Store,
    what: Setting,
    config: Option<&Config>,
    busy: bool,
    now: i64,
) -> Vec<Choice<Config>> {
    let mut choices = Vec::new();
    let mut add = |value: Config, symbol: Symbol, label: &str, detail: String| {
        let current = Some(&value) == config;
        choices.push(Choice {
            symbol,
            value,
            label: label.to_owned().into(),
            detail: detail.into(),
            note: "".into(),
            current,
            off: busy,
        });
    };
    if what == Setting::Account {
        let mut working = std::collections::HashMap::new();
        for thread in store.threads().filter(|t| in_turn(t.state)) {
            *working.entry(thread.config.account).or_insert(0_u64) += 1;
        }
        let mut accounts: Vec<_> = store.accounts().filter(|a| a.in_use()).collect();
        // Those of one agent stand together.
        accounts.sort_by_cached_key(|a| store.accounts().position(|b| b.agent == a.agent));
        for account in accounts {
            let work = working
                .get(&account.id)
                .map(|n| format!("{} working", counted(*n, "thread")));
            let detail = work
                .into_iter()
                .chain(limit(account, now))
                .collect::<Vec<_>>()
                .join(", ");
            let mut value = config.cloned().unwrap_or_else(|| default_config(account));
            value.account = account.id;
            let symbol = logo(account).map_or(Symbol::None, Symbol::Icon);
            add(value, symbol, &store.label(account), detail);
        }
    } else if let Some(config) = config
        && let Some(account) = store.account(config.account)
    {
        let mut value = config.clone();
        if what == Setting::Model {
            value.model = None;
            add(
                value.clone(),
                Symbol::None,
                "Default",
                default_model(account).cloned().unwrap_or_default(),
            );
            for m in &account.models {
                value.model = Some(m.id.clone());
                add(value.clone(), Symbol::None, &m.name, String::new());
            }
        } else if what == Setting::Mode {
            value.mode = None;
            let (usual, does) = match &account.mode {
                Some(mode) if mode.full => (&*mode.name, "never asks"),
                Some(mode) => (&*mode.name, ""),
                None => ("Default", ""),
            };
            add(value.clone(), Symbol::None, usual, does.into());
            for mode in &account.modes {
                value.mode = Some(mode.id.clone());
                add(value.clone(), Symbol::None, &mode.name, mode.does.clone());
            }
        } else {
            value.effort = None;
            add(
                value.clone(),
                Symbol::None,
                "Default",
                default_effort(account, config).cloned().unwrap_or_default(),
            );
            let model = model(account, config);
            for effort in model.into_iter().flat_map(|m| &m.efforts) {
                value.effort = Some(effort.clone());
                add(value.clone(), Symbol::None, effort, String::new());
            }
            if model.is_some_and(|m| m.ultracode) {
                let (label, detail) = match config.ultracode {
                    true => ("Turn off ultracode", ""),
                    false => ("Turn on ultracode", "many agents, at any effort"),
                };
                value = Config {
                    ultracode: !config.ultracode,
                    ..config.clone()
                };
                add(value, Symbol::None, label, detail.into());
            }
        }
    }
    choices
}

fn note(agent: &str, busy: bool, asks: bool, background: usize) -> String {
    if busy {
        return format!("{agent} is working. Stop the turn or wait for it to end.");
    }
    let things = counted(background as u64, "thing");
    let drops = asks.then(|| format!("drops the question from {agent}"));
    let ends = (background > 0).then(|| format!("ends {things} that {agent} left running"));
    let all: Vec<_> = drops.into_iter().chain(ends).collect();
    if all.is_empty() {
        String::new()
    } else {
        format!("This {}.", all.join(" and "))
    }
}

/// Why the list is shorter than it will be. Some agents say what there is only once they run.
fn missing(store: &Store, what: Setting, config: &Config) -> Option<String> {
    let account = store.account(config.account)?;
    if matches!(what, Setting::Account | Setting::Mode) {
        return None;
    }
    if account.models.is_empty() {
        // Some agents have models and no efforts.
        let efforts = match what {
            Setting::Effort => "The efforts depend on the model. ",
            _ => "",
        };
        let label = store.label(account);
        return Some(format!(
            "{efforts}The models appear with the first new thread of {label}."
        ));
    }
    let later = what == Setting::Effort && efforts(account, config) == Efforts::Later;
    let model = model(account, config).filter(|_| later)?;
    Some(format!(
        "The efforts of {} appear with its first message.",
        model.name
    ))
}

impl Pane {
    pub(super) fn config(&self, cx: &App) -> Option<Config> {
        let store = self.store.read(cx);
        let local = self.current()?;
        let saved = match self.showing? {
            Showing::Thread(id) => {
                let thread = store.thread(id)?;
                let running = self.conversation(cx).map_or(in_turn(thread.state), |t| {
                    t.page.turns.last().is_some_and(|turn| turn.end.is_none())
                });
                if running
                    && store
                        .account(thread.config.account)
                        .is_some_and(|a| a.present)
                {
                    return Some(thread.config.clone());
                }
                [Some(&thread.config), None, None, None]
            }
            Showing::New(id) => [
                local.chosen.as_ref(),
                local.kept.as_ref(),
                store.project(id)?.config.as_ref(),
                self.last_used.as_ref(),
            ],
        };
        let mut saved = saved.into_iter().flatten().peekable();
        let first = saved.peek().copied();
        let in_use = |c: &&Config| store.account(c.account).is_some_and(|a| a.in_use());
        if let Some(config) = saved.find(in_use) {
            return Some(config.clone());
        }
        let mut accounts = store.accounts().filter(|a| a.in_use());
        let only = accounts.next()?;
        accounts
            .next()
            .is_none()
            .then(|| match (self.showing, first) {
                (Some(Showing::Thread(_)), Some(config)) => Config {
                    account: only.id,
                    ..config.clone()
                },
                _ => default_config(only),
            })
    }

    pub(super) fn keep_config(&mut self, cx: &App) {
        let Some(place @ Place::NewIn(_)) = self.place() else {
            return;
        };
        let config = self.config(cx);
        let Some(local) = self.local.get_mut(&place) else {
            return;
        };
        if !local.draft.is_blank() {
            local.kept = local.kept.take().or(config);
        } else if local.draft.loaded {
            local.kept = None;
        }
    }

    /// Who works in the thread, also when its account is gone and another one takes the next message.
    pub(super) fn agent(&self, cx: &App) -> String {
        let store = self.store.read(cx);
        let account = match self.showing {
            Some(Showing::Thread(id)) => store.thread(id).map(|t| t.config.account),
            _ => None,
        };
        let account = account.and_then(|id| store.account(id));
        account.map_or("The agent".into(), |a| a.agent.clone())
    }

    /// What a change of the settings costs, or why there can be none, and what is still to come.
    fn note(&self, what: Setting, cx: &App) -> String {
        let live = self.conversation(cx).map(|t| &t.live);
        let asks = live.is_some_and(|live| !live.asks.is_empty());
        let background = live.map_or(0, |live| live.background.len());
        let mut note = note(&self.agent(cx), self.running(cx), asks, background);
        let config = self.config(cx);
        if let Some(missing) = config.and_then(|c| missing(self.store.read(cx), what, &c)) {
            if !note.is_empty() {
                note.push(' ');
            }
            note.push_str(&missing);
        }
        note
    }

    pub(super) fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let config = self.config(cx);
        let account = config.as_ref().and_then(|c| store.account(c.account));
        let named = account.map(|a| (&a.agent, store.label(a)));
        let prompt = match (self.showing, named) {
            _ if self.can_restore_clear() => {
                crate::keys::called("Cleared. Up or Ctrl+Z brings it back.").into()
            }
            _ if let Some(s) = self.suggestion(cx) => s.text.clone(),
            (Some(Showing::New(id)), named) if let Some(project) = store.project(id) => {
                let who = named.map_or(String::new(), |(_, label)| format!(" as {label}"));
                format!("Start a thread in {}{who}", project.name)
            }
            // Among several agents, a label begins with its own.
            (_, Some((agent, label))) if label.starts_with(agent) => format!("Message {label}"),
            (_, Some((agent, label))) => format!("Message {agent} as {label}"),
            _ => "Message the agent".into(),
        };
        if self.placeholder != prompt {
            self.placeholder = prompt.clone();
            self.field
                .update(cx, |input, cx| input.set_placeholder(prompt, window, cx));
        }
    }

    pub(super) fn sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_config(cx);
        let store = self.store.read(cx);
        let until = store
            .accounts()
            .filter_map(|a| a.limited_until)
            .filter(|at| *at > now())
            .min();
        if self.expiry.as_ref().map(|(at, _)| *at) != until {
            self.expiry = until.map(|at| {
                let delay =
                    Duration::from_millis(at.saturating_sub(now()).clamp(1, 86_400_000) as u64);
                let task = cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.expiry = None;
                        this.sync_settings(window, cx);
                        this.refresh_picker(window, cx);
                        cx.notify();
                    });
                });
                (at, task)
            });
        }
        if let Some(menu) = &self.menu
            && (menu.config != self.config(cx)
                || menu.disabled
                    != (self.running(cx)
                        || self
                            .current()
                            .is_some_and(|s| s.configuring || s.draft.locked()))
                || menu.note != self.note(menu.what, cx))
        {
            self.refresh_picker(window, cx);
        }
    }

    pub(super) fn refresh_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &self.menu {
            self.pick(menu.what, window, cx);
        }
    }

    pub fn pick(&mut self, what: Setting, window: &mut Window, cx: &mut Context<Self>) {
        let Some(local) = self.current() else { return };
        let config = self.config(cx);
        let what = if config.is_none() {
            Setting::Account
        } else {
            what
        };
        let disabled = self.running(cx) || local.configuring || local.draft.locked();
        let note = self.note(what, cx);
        let store = self.store.read(cx);
        if what == Setting::Effort
            && let Some(config) = &config
            && let Some(account) = store.account(config.account)
            && efforts(account, config) == Efforts::None
        {
            if self.menu.is_some() {
                self.focus_composer(window, cx);
            }
            return;
        }
        let base = config.as_ref().or_else(|| match self.showing {
            Some(Showing::Thread(id)) => Some(&store.thread(id)?.config),
            _ => None,
        });
        let choices = choices(store, what, base, disabled, now());
        if what == Setting::Account && choices.is_empty() && store.accounts().any(|a| a.present) {
            self.close_picker(window, cx);
            cx.emit(PaneEvent::ChooseAccounts);
            return;
        }
        let unused = (what == Setting::Account).then(|| {
            store
                .accounts()
                .filter(|a| a.present && !a.in_use())
                .count()
        });
        let current = choices
            .iter()
            .position(|row| Some(&row.value) == config.as_ref())
            .unwrap_or_default();
        let (title, width) = match what {
            Setting::Account => ("Account for this thread", 440.),
            Setting::Model => ("Model", 320.),
            Setting::Effort => ("Effort", 320.),
            Setting::Mode => ("Mode", 440.),
        };
        let picker = cx.new(|cx| {
            Picker::new(title, width, choices, current, window, cx)
                .note(note.clone())
                .accounts(unused)
        });
        let events = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
            this.focus_composer(window, cx);
            match event {
                PickerEvent::Picked(value) => this.configure(value.clone(), false, window, cx),
                PickerEvent::ChooseAccounts => cx.emit(PaneEvent::ChooseAccounts),
                PickerEvent::Closed => {}
            }
            cx.notify();
        });
        picker.update(cx, |p, cx| p.focus(window, cx));
        self.menu = Some(Menu {
            what,
            config,
            disabled,
            note,
            picker,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn configure(
        &mut self,
        mut config: Config,
        send: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.place() else { return };
        let store = self.store.read(cx);
        let Some(account) = store.account(config.account).filter(|a| a.in_use()) else {
            return;
        };
        if self.running(cx)
            || self
                .current()
                .is_some_and(|s| s.configuring || s.draft.locked())
        {
            return;
        }
        let previous = self.config(cx).and_then(|c| store.account(c.account));
        let turn = self.conversation(cx).and_then(|t| t.page.turns.last());
        let told = self.told(cx);
        let fallback = normalize(&mut config, account, &store.label(account), previous)
            .map(|text| (config.clone(), turn.map(|t| t.id), text));
        let failed = match turn.and_then(|t| t.end.as_ref()).map(|end| &end.outcome) {
            Some(Outcome::Failed(Failure::Limit { .. })) => true,
            // A sign-in can fail before the agent has the message.
            Some(Outcome::Failed(Failure::SignedOut { .. })) => told,
            _ => false,
        };
        let knows = self.conversation(cx).map(|t| Knows::of(t, account, store));
        let goes_on = failed
            && match knows {
                Some(Knows::All | Knows::Perhaps) => true,
                Some(Knows::History) => told,
                _ => false,
            };
        let local = self.local.entry(place).or_default();
        let Place::Thread(thread) = place else {
            local.fallback = fallback;
            local.chosen = Some(config);
            self.refresh(window, cx);
            return;
        };
        let Some(row) = store.thread(thread) else {
            return;
        };
        if row.config == config {
            return;
        }
        let resume = row.config.account != config.account && goes_on;
        let revision = local.draft.revision;
        let account = config.account;
        local.configuring = true;
        let reply = self.call(Call::Configure { thread, config }, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let local = this.local.entry(place).or_default();
                local.configuring = false;
                match result {
                    Ok(Reply::Done) => {
                        local.fallback = fallback;
                        if resume {
                            this.offer_to_continue(place, window, cx);
                        }
                        if send
                            && this.place() == Some(place)
                            && this.current().is_some_and(|s| s.draft.revision == revision)
                            && this
                                .store
                                .read(cx)
                                .thread(thread)
                                .is_some_and(|row| row.config.account == account)
                        {
                            this.send(window, cx);
                        }
                    }
                    Err(error) => local.draft.error = Some(error.to_string()),
                    _ => {}
                }
                if this.place() == Some(place) {
                    this.refresh(window, cx);
                }
            });
        })
        .detach();
    }

    /// The agent has the message that began the last turn.
    fn told(&self, cx: &App) -> bool {
        self.conversation(cx).is_some_and(|t| {
            let turn = t.page.turns.last().map(|t| t.id.0);
            t.page.items.last().map(|i| i.id.0) > turn
        })
    }

    /// Unless the person wrote something else.
    fn offer_to_continue(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &self.local.entry(place).or_default().draft;
        if draft.loaded && draft.text.len() == 0 && draft.tiles.is_empty() && !draft.locked() {
            self.return_text(place, "Continue.", window, cx);
        }
    }

    pub(super) fn signed_in(
        &mut self,
        account: AccountId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let turn = self.conversation(cx).and_then(|t| t.page.turns.last());
        let waits = turn.is_some_and(|turn| {
            let outcome = turn.end.as_ref().map(|end| &end.outcome);
            turn.account == Some(account)
                && matches!(outcome, Some(Outcome::Failed(Failure::SignedOut { .. })))
        });
        if let Some(place) = self.place()
            && waits
            && self.told(cx)
            && self.config(cx).is_some_and(|c| c.account == account)
        {
            self.offer_to_continue(place, window, cx);
        }
    }
}

#[cfg(test)]
mod tests;
