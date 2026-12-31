use super::{Pane, PaneEvent, Setting, Showing, knows::Knows, now};
use crate::format::{clock, counted};
use crate::names::logo;
use crate::picker::{Choice, ChoiceAction, DefaultsBar, Picker, PickerEvent, Symbol};
use crate::store::Store;
use crate::transcript::SignIn;
use bc_proto::{
    Account, AccountId, Call, Config, Content, DefaultChoice, Failure, Mode, ModeChoice, Model,
    Outcome, PendingState, Place, Reply, State, ThreadId,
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
        teleport: None,
        ultracode: false,
        mode: None,
    }
}

fn chosen_mode<'a>(account: &'a Account, config: &Config) -> Option<&'a ModeChoice> {
    let id = config.mode.as_deref()?;
    account.modes.iter().find(|m| m.id == id)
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
    account.effective_model(config.model.as_deref())
}

fn default_model(account: &Account) -> Option<&str> {
    account.default_model_name()
}

fn default_effort<'a>(account: &'a Account, config: &Config) -> Option<&'a str> {
    account.effective_default_effort(config.model.as_deref())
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
        Some(model) if model.efforts.is_empty() => {
            let target = account.default_effort_model_id(config.model.as_deref());
            if target.is_some_and(|id| account.defaults.efforts.contains_key(id)) {
                Efforts::Offered
            } else {
                Efforts::None
            }
        }
        None if account.models.is_empty() => Efforts::Later,
        _ => Efforts::Offered,
    }
}

/// What runs when nobody chose, by its name where that is known.
fn default_label(name: Option<&str>, what: &str) -> String {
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
    let chosen = config.and_then(|c| c.effort.as_deref());
    let default = set.and_then(|(a, c)| default_effort(a, c));
    if set.is_some_and(|(a, c)| ultracode(a, c)) {
        // There is no room for more words in a small window.
        let effort = chosen.or(default).unwrap_or("Default effort");
        return format!("{effort}, ultracode");
    }
    match (chosen, default) {
        (Some(effort), _) => effort.to_owned(),
        (None, Some(effort)) => default_label(Some(effort), "effort"),
        (None, None) if set.is_some_and(|(a, c)| efforts(a, c) == Efforts::Later) => {
            "Default effort for now".into()
        }
        (None, None) => default_label(None, "effort"),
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
) -> (Vec<Choice<Config>>, Option<DefaultsBar>) {
    let mut choices = Vec::new();
    let mut defaults = None;
    let choice = |value: Config, symbol: Symbol, label: &str, detail: &str| Choice {
        symbol,
        current: Some(&value) == config,
        value,
        label: label.to_owned().into(),
        detail: detail.to_owned().into(),
        note: "".into(),
        action: None,
        off: busy,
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
            if config.is_some_and(|c| c.teleport.is_some()) && account.engine != "codex" {
                continue;
            }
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
            choices.push(choice(value, symbol, &store.label(account), &detail));
        }
    } else if let Some(config) = config
        && let Some(account) = store.account(config.account)
    {
        let in_use = account.in_use();
        let bar = |name: &str, reset| DefaultsBar {
            label: if reset {
                format!("Custom default for {name}")
            } else {
                format!("Default for {name}")
            }
            .into(),
            reset,
        };
        let first = |value, detail, custom: bool| Choice {
            action: (in_use && custom).then_some(ChoiceAction::Reset),
            ..choice(value, Symbol::None, "Default", detail)
        };
        let option = |value, label, is_default: bool, can_set: bool| Choice {
            note: if is_default { "default" } else { "" }.into(),
            action: (can_set && !is_default).then(|| ChoiceAction::Set("Set default".into())),
            ..choice(value, Symbol::None, label, "")
        };
        let mut value = config.clone();
        if what == Setting::Model {
            let effective = account.default_model_id();
            let custom = account.defaults.model.is_some();
            value.model = None;
            choices.push(first(
                value.clone(),
                default_model(account).unwrap_or_default(),
                custom,
            ));
            for m in &account.models {
                value.model = Some(m.id.clone());
                choices.push(option(
                    value.clone(),
                    &m.name,
                    Some(m.id.as_str()) == effective,
                    in_use,
                ));
            }
            if in_use && (!account.models.is_empty() || custom) {
                defaults = Some(bar(&store.label(account), custom));
            }
        } else if what == Setting::Mode {
            value.mode = None;
            let (usual, does) = match &account.mode {
                Some(mode) if mode.full => (&*mode.name, "never asks"),
                _ => ("Full access", "request full access"),
            };
            choices.push(choice(value.clone(), Symbol::None, usual, does));
            for mode in &account.modes {
                value.mode = Some(mode.id.as_str().into());
                choices.push(choice(value.clone(), Symbol::None, &mode.name, &mode.does));
            }
        } else {
            let active = model(account, config);
            let effective = default_effort(account, config);
            let target_id = account.default_effort_model_id(config.model.as_deref());
            let target = active.filter(|m| Some(m.id.as_str()) == target_id);
            let custom = target_id.is_some_and(|id| account.defaults.efforts.contains_key(id));
            value.effort = None;
            choices.push(first(value.clone(), effective.unwrap_or_default(), custom));
            if let Some(m) = active {
                for effort in &m.efforts {
                    value.effort = Some(effort.clone());
                    choices.push(option(
                        value.clone(),
                        effort,
                        Some(effort.as_str()) == effective,
                        in_use && target.is_some(),
                    ));
                }
            }
            if in_use
                && let Some(id) = target_id
                && (custom || target.is_some_and(|m| !m.efforts.is_empty()))
            {
                defaults = Some(bar(target.map_or(id, |m| m.name.as_str()), custom));
            }
            if active.is_some_and(|m| m.ultracode) {
                let (label, detail) = match config.ultracode {
                    true => ("Turn off ultracode", ""),
                    false => ("Turn on ultracode", "many agents, at any effort"),
                };
                value = Config {
                    ultracode: !config.ultracode,
                    ..config.clone()
                };
                choices.push(choice(value, Symbol::None, label, detail));
            }
        }
    }
    (choices, defaults)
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
    pub(crate) fn config(&self, cx: &App) -> Option<Config> {
        let store = self.store.read(cx);
        let local = self.current()?;
        let saved = match self.showing? {
            Showing::Thread(id) => {
                let thread = store.thread(id)?;
                let running = self.conversation(cx).map_or(in_turn(thread.state), |t| {
                    t.page.turns.last().is_some_and(|turn| turn.end.is_none())
                });
                if (running || self.owner(cx).is_some())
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
        if let Some(first) = saved[0].filter(|c| c.teleport.is_some()) {
            return Some(first.clone());
        }
        let mut saved = saved.into_iter().flatten().peekable();
        let first = saved.peek().copied();
        let in_use = |c: &&Config| store.account(c.account).is_some_and(|a| a.in_use());
        if let Some(config) = saved.find(in_use) {
            let mut config = config.clone();
            config.teleport = None;
            return Some(config);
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
    fn settings_locked(&self, cx: &App) -> bool {
        self.running(cx)
            || self.current().is_none_or(|s| {
                s.configuring || s.draft.locked() || s.submitting || s.returning.is_some()
            })
            || self.hybrid(cx)
                && (self.terminal.is_none()
                    || self.agent_working(cx)
                    || self.translates_here()
                    || self.dictates_here())
    }

    fn needs_native(&self, what: Setting, cx: &App) -> bool {
        what == Setting::Account
            && self.hybrid(cx)
            && self.conversation(cx).is_some_and(|t| {
                !t.live.sessions.is_empty()
                    || !t.page.turns.is_empty()
                    || t.live.interactive.is_some_and(|o| o.recorded)
            })
    }

    fn note(&self, what: Setting, cx: &App) -> String {
        if self.hybrid(cx) {
            if self.needs_native(what, cx) {
                return "Right-click the agent view icon and choose Native to change accounts."
                    .into();
            }
            if self.settings_locked(cx) {
                return "Wait for the current task to finish before changing settings.".into();
            }
            return "Changing this setting reopens the terminal with the same session.".into();
        }
        let live = self.conversation(cx).map(|t| &t.live);
        let asks = live.is_some_and(|live| !live.asks.is_empty());
        let background = live.map_or(0, |live| live.background.len());
        let busy = self.running(cx);
        let store = self.store.read(cx);
        let config = self
            .config(cx)
            .filter(|c| store.account(c.account).is_some_and(Account::in_use));
        let mut note = if busy && what != Setting::Account && config.is_some() {
            format!(
                "{} is working. You can still change the default.",
                self.agent(cx)
            )
        } else {
            note(&self.agent(cx), busy, asks, background)
        };
        if let Some(missing) = config.and_then(|c| missing(store, what, &c)) {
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
                || menu.disabled != (self.settings_locked(cx) || self.needs_native(menu.what, cx))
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
        if !self.can_compose(cx) || !self.store.read(cx).foreground {
            return;
        }
        let config = self.config(cx);
        let what = if config.is_none() {
            Setting::Account
        } else {
            what
        };
        let disabled = self.settings_locked(cx) || self.needs_native(what, cx);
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
        let (choices, defaults) = choices(store, what, base, disabled, now());
        if let Some(menu) = &mut self.menu
            && what != Setting::Account
            && menu.what == what
            && menu.config == config
        {
            menu.disabled = disabled;
            menu.note = note.clone();
            menu.picker.update(cx, |p, cx| {
                p.refresh_choices(choices, note.into(), defaults, cx)
            });
            return;
        }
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
            Setting::Model => ("Model", 380.),
            Setting::Effort => ("Effort", 380.),
            Setting::Mode => ("Mode", 440.),
        };
        let picker = cx.new(|cx| {
            Picker::new(title, width, choices, current, window, cx)
                .note(note.clone())
                .accounts(unused)
                .defaults(defaults)
        });
        let events = cx.subscribe_in(&picker, window, move |this, _, event, window, cx| {
            match event {
                PickerEvent::Picked(value) => {
                    this.focus_composer(window, cx);
                    this.configure(value.clone(), false, window, cx);
                }
                PickerEvent::SetDefault(value) => this.set_default(what, value.clone(), window, cx),
                PickerEvent::ResetDefault => this.reset_default(what, window, cx),
                PickerEvent::ChooseAccounts => {
                    this.focus_composer(window, cx);
                    cx.emit(PaneEvent::ChooseAccounts);
                }
                PickerEvent::Closed => this.focus_composer(window, cx),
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

    fn set_default(
        &mut self,
        what: Setting,
        value: Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = match what {
            Setting::Account | Setting::Mode => return,
            Setting::Model => value.model,
            Setting::Effort => value.effort,
        };
        self.save_default(what, value, window, cx);
    }

    fn reset_default(&mut self, what: Setting, window: &mut Window, cx: &mut Context<Self>) {
        self.save_default(what, None, window, cx);
    }

    fn save_default(
        &mut self,
        what: Setting,
        value: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(place), Some(config)) = (self.place(), self.config(cx)) else {
            return;
        };
        let store = self.store.read(cx);
        let Some(account) = store.account(config.account).filter(|a| a.in_use()) else {
            return;
        };
        let choice = match what {
            Setting::Account | Setting::Mode => return,
            Setting::Model => DefaultChoice::Model(value),
            Setting::Effort => {
                let Some(model) = account.default_effort_model_id(config.model.as_deref()) else {
                    return;
                };
                if value.is_some()
                    && !account.models.is_empty()
                    && !account.models.iter().any(|m| m.id == model)
                {
                    return;
                }
                DefaultChoice::Effort {
                    model: model.to_owned(),
                    effort: value,
                }
            }
        };
        let reply = self.call(
            Call::SetDefault {
                account: account.id,
                choice,
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            const PREFIX: &str = "Could not save default.";
            let result = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let here = this.place() == Some(place);
                let error = &mut this.local.entry(place).or_default().draft.error;
                match result {
                    Ok(Reply::Done) if error.as_deref().is_some_and(|e| e.starts_with(PREFIX)) => {
                        *error = None;
                    }
                    Err(why) => {
                        *error = Some(format!("{PREFIX} {why}"));
                        if here && this.menu.as_ref().is_some_and(|m| m.what == what) {
                            this.focus_composer(window, cx);
                        }
                    }
                    _ => return,
                }
                if here {
                    this.refresh(window, cx);
                }
            });
        })
        .detach();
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
        if self.settings_locked(cx) || !self.can_compose(cx) {
            return;
        }
        let previous = match place {
            Place::Thread(id) => store
                .thread(id)
                .and_then(|row| store.account(row.config.account)),
            Place::NewIn(_) => self.config(cx).and_then(|c| store.account(c.account)),
        };
        if previous.is_none_or(|a| a.id != account.id) {
            self.slash.reset();
        }
        let turn = self.conversation(cx).and_then(|t| t.page.turns.last());
        let told = self.told(cx);
        let had_mode = config.mode.is_some();
        let fallback = normalize(&mut config, account, &store.label(account), previous)
            .map(|text| (config.clone(), turn.map(|t| t.id), text));
        // Let the person read the warning and send again if the replacement drops their mode.
        let send = send && (!had_mode || config.mode.is_some());
        let outcome = turn.and_then(|t| t.end.as_ref()).map(|end| &end.outcome);
        let failed = match outcome {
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
        let take_unsent = !told
            && matches!(
                outcome,
                Some(Outcome::Failed(
                    Failure::SignedOut { .. } | Failure::NoSession | Failure::Limit { .. }
                ))
            );
        let owner = self.owner(cx);
        let local = self.local.entry(place).or_default();
        let Place::Thread(thread) = place else {
            local.fallback = fallback;
            #[cfg(unix)]
            {
                local.placement = None;
            }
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
        let changed = owner.is_none() && row.config.account != config.account;
        let resume = changed && goes_on;
        let take_unsent = changed && take_unsent;
        let revision = local.draft.revision;
        let account = config.account;
        local.configuring = true;
        let call = match owner {
            Some(owner) => Call::AgentTerminal {
                instance: owner.instance,
                call: bc_proto::terminal::Call::Restart(Box::new(config)),
            },
            None => Call::Configure { thread, config },
        };
        local.draft.error = None;
        let reply = self.call(call, cx);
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
                        } else if take_unsent {
                            this.offer_unsent(thread, window, cx);
                        }
                        if send
                            && owner.is_none()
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
            let Some(turn) = t.page.turns.last() else {
                return false;
            };
            t.page
                .items
                .iter()
                .rev()
                .take_while(|i| i.id.0 > turn.id.0)
                .any(|i| !matches!(i.content, Content::Notice(_)))
        })
    }

    /// Unless the person wrote something else.
    fn offer_to_continue(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &self.local.entry(place).or_default().draft;
        if draft.loaded && draft.text.len() == 0 && draft.tiles.is_empty() && !draft.locked() {
            self.return_text(place, "Continue.", window, cx);
        }
    }

    /// Unless the person wrote something else.
    fn offer_unsent(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let place = Place::Thread(thread);
        let draft = &self.local.entry(place).or_default().draft;
        if !(draft.loaded && draft.is_empty() && !draft.locked()) {
            return;
        }
        let unread: Vec<_> = self
            .conversation(cx)
            .filter(|_| self.showing == Some(Showing::Thread(thread)))
            .into_iter()
            .flat_map(|t| &t.live.pending)
            .filter(|p| p.state == PendingState::NotSent)
            .map(|p| (p.request, p.prompt.clone()))
            .collect();
        self.take_back(thread, unread, window, cx);
    }

    pub(super) fn drop_failed_sign_ins(&mut self, cx: &App) {
        let store = self.store.read(cx);
        self.signing_in.retain(|id, _| {
            store
                .account(*id)
                .is_some_and(|a| matches!(store.sign_in(a), SignIn::Waiting | SignIn::Done(_)))
        });
    }

    pub(super) fn signed_in(
        &mut self,
        account: AccountId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(threads) = self.signing_in.remove(&account) {
            for thread in threads {
                self.after_sign_in.insert(thread, account);
            }
        }
        if let Some(Showing::Thread(thread)) = self.showing
            && self
                .store
                .read(cx)
                .thread(thread)
                .is_some_and(|row| row.config.account == account)
        {
            self.after_sign_in.insert(thread, account);
        }
        self.recover_signed_in(window, cx);
    }

    pub(super) fn recover_signed_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Showing::Thread(thread)) = self.showing else {
            return;
        };
        let Some(&account) = self.after_sign_in.get(&thread) else {
            return;
        };
        let place = Place::Thread(thread);
        if self.conversation(cx).is_none()
            || !self
                .local
                .get(&place)
                .is_some_and(|local| local.draft.loaded)
        {
            return;
        }
        self.after_sign_in.remove(&thread);
        let store = self.store.read(cx);
        let waits = self
            .conversation(cx)
            .and_then(|t| t.page.turns.last())
            .is_some_and(|turn| {
                let Some(end) = &turn.end else {
                    return false;
                };
                let signed = store
                    .account(account)
                    .is_some_and(|a| matches!(store.sign_in(a), SignIn::Done(at) if at >= end.at));
                signed
                    && turn.account == Some(account)
                    && matches!(end.outcome, Outcome::Failed(Failure::SignedOut { .. }))
            });
        if !waits || !self.config(cx).is_some_and(|c| c.account == account) {
            return;
        }
        if self.told(cx) {
            self.offer_to_continue(place, window, cx);
        } else {
            self.offer_unsent(thread, window, cx);
        }
    }
}

#[cfg(test)]
mod tests;
