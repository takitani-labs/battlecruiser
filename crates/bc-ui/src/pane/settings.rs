use super::{Pane, Setting, Showing, now};
use crate::format::{clock, counted};
use crate::picker::{Choice, Picker, PickerEvent};
use crate::store::Store;
use bc_proto::{Account, Call, Config, Failure, Model, Outcome, Place, Reply, State};
use gpui::{App, AppContext as _, Context, Entity, Subscription, Window};
use std::time::Duration;

pub(super) struct Menu {
    pub what: Setting,
    pub picker: Entity<Picker<Config>>,
    config: Option<Config>,
    pub disabled: bool,
    background: usize,
    _events: Subscription,
}

fn default_config(account: &Account) -> Config {
    Config {
        account: account.id,
        model: None,
        effort: None,
    }
}

pub(super) fn model<'a>(account: &'a Account, config: &Config) -> Option<&'a Model> {
    let named = |id: &String| account.models.iter().find(|m| m.id == *id);
    match &config.model {
        Some(id) => named(id),
        // An account can name its model as the list does not. The first is the agent's own default.
        None => (account.model.as_ref().and_then(named)).or(account.models.first()),
    }
}

pub(super) fn limit(account: &Account, now: i64) -> Option<String> {
    let until = account.limited_until.filter(|at| *at > now)?;
    Some(format!("limit until {}", clock(until, now)))
}

fn normalize(config: &mut Config, account: &Account, previous: Option<&Account>) -> Option<String> {
    let mut fallback = None;
    if let Some(id) = &config.model
        && model(account, config).is_none()
    {
        let name = previous
            .and_then(|a| model(a, config))
            .map_or(id, |m| &m.name);
        fallback = Some(format!(
            "{} has no {name}. The next message runs on its default model.",
            account.name
        ));
        config.model = None;
    }
    if let Some(effort) = &config.effort {
        let model = model(account, config);
        if !model.is_some_and(|m| m.efforts.contains(effort)) {
            let name = model.map_or(&account.name, |m| &m.name);
            fallback.get_or_insert_with(|| {
                format!(
                    "{name} has no {effort} effort. The next message runs on its default effort."
                )
            });
            config.effort = None;
        }
    }
    fallback
}

fn choices(
    store: &Store,
    what: Setting,
    config: Option<&Config>,
    busy: bool,
    now: i64,
) -> Vec<Choice<Config>> {
    let mut choices = Vec::new();
    let mut add = |value: Config, label: &str, detail: String| {
        let current = Some(&value) == config;
        choices.push(Choice {
            symbol: if what == Setting::Account {
                crate::picker::Symbol::Account
            } else {
                crate::picker::Symbol::None
            },
            value,
            label: label.to_owned().into(),
            detail: detail.into(),
            note: if current { "current" } else { "" }.into(),
            off: busy,
        });
    };
    if what == Setting::Account {
        let mut working = std::collections::HashMap::new();
        for thread in store
            .threads()
            .filter(|t| matches!(t.state, State::Working | State::Question | State::Approval))
        {
            *working.entry(thread.config.account).or_insert(0_u64) += 1;
        }
        for account in store.accounts().filter(|a| a.present) {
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
            add(value, &account.name, detail);
        }
    } else if let Some(config) = config
        && let Some(account) = store.account(config.account)
    {
        let mut value = config.clone();
        if what == Setting::Model {
            value.model = None;
            add(
                value.clone(),
                "Default",
                account.model.clone().unwrap_or_default(),
            );
            for m in &account.models {
                value.model = Some(m.id.clone());
                add(value.clone(), &m.name, String::new());
            }
        } else {
            value.effort = None;
            add(
                value.clone(),
                "Default",
                account.effort.clone().unwrap_or_default(),
            );
            for effort in model(account, config).into_iter().flat_map(|m| &m.efforts) {
                value.effort = Some(effort.clone());
                add(value.clone(), effort, String::new());
            }
        }
    }
    choices
}

fn note(busy: bool, background: usize) -> String {
    if busy {
        "Claude is working. Stop the turn or wait for it to end.".into()
    } else if background > 0 {
        format!(
            "This ends {} that Claude left running.",
            counted(background as u64, "thing")
        )
    } else {
        String::new()
    }
}

impl Pane {
    pub(super) fn config(&self, cx: &App) -> Option<Config> {
        let store = self.store.read(cx);
        let local = self.current()?;
        let saved = match self.showing? {
            Showing::Thread(id) => Some(&store.thread(id)?.config),
            Showing::New(id) => local.chosen.as_ref().or(store.project(id)?.config.as_ref()),
        };
        if let Some(config) = saved
            && store.account(config.account).is_some_and(|a| a.present)
        {
            return Some(config.clone());
        }
        let mut accounts = store.accounts().filter(|a| a.present);
        let only = accounts.next()?;
        accounts
            .next()
            .is_none()
            .then(|| match (self.showing, saved) {
                (Some(Showing::Thread(_)), Some(config)) => Config {
                    account: only.id,
                    ..config.clone()
                },
                _ => default_config(only),
            })
    }

    pub(super) fn sync_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let config = self.config(cx);
        let account = config.as_ref().and_then(|c| store.account(c.account));
        let until = store
            .accounts()
            .filter_map(|a| a.limited_until)
            .filter(|at| *at > now())
            .min();
        let mut prompt = match self.showing {
            Some(Showing::New(id)) if let Some(project) = store.project(id) => {
                format!("Start a thread in {}", project.name)
            }
            _ => "Message Claude".into(),
        };
        if let Some(account) = account {
            prompt.push_str(" as ");
            prompt.push_str(&account.name);
        }
        if self.placeholder != prompt {
            self.placeholder = prompt.clone();
            self.field
                .update(cx, |input, cx| input.set_placeholder(prompt, window, cx));
        }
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
            && (menu.config != config
                || menu.disabled
                    != (self.running(cx)
                        || self
                            .current()
                            .is_some_and(|s| s.configuring || s.draft.locked()))
                || menu.background != self.conversation(cx).map_or(0, |t| t.live.background.len()))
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
        let busy = self.running(cx);
        let background = self.conversation(cx).map_or(0, |t| t.live.background.len());
        let disabled = busy || local.configuring || local.draft.locked();
        let store = self.store.read(cx);
        let base = config.as_ref().or_else(|| match self.showing {
            Some(Showing::Thread(id)) => Some(&store.thread(id)?.config),
            _ => None,
        });
        let choices = choices(store, what, base, disabled, now());
        let current = choices
            .iter()
            .position(|row| Some(&row.value) == config.as_ref())
            .unwrap_or_default();
        let (title, width) = match what {
            Setting::Account => ("Account for this thread", 440.),
            Setting::Model => ("Model", 320.),
            Setting::Effort => ("Effort", 320.),
        };
        let picker = cx.new(|cx| {
            Picker::new(title, width, choices, current, window, cx).note(note(busy, background))
        });
        let events = cx.subscribe_in(&picker, window, |this, _, event, window, cx| {
            this.focus_composer(window, cx);
            if let PickerEvent::Picked(value) = event {
                this.configure(value.clone(), false, window, cx);
            }
            cx.notify();
        });
        picker.update(cx, |p, cx| p.focus(window, cx));
        self.menu = Some(Menu {
            what,
            config,
            disabled,
            background,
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
        let Some(account) = store.account(config.account).filter(|a| a.present) else {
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
        let fallback = normalize(&mut config, account, previous)
            .map(|text| (config.clone(), turn.map(|t| t.id), text));
        let failed = matches!(
            turn.and_then(|t| t.end.as_ref()).map(|end| &end.outcome),
            Some(Outcome::Failed(
                Failure::Limit { .. } | Failure::SignedOut { .. }
            ))
        );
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
        let resume = row.config.account != config.account && failed;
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
                        if resume
                            && local.draft.loaded
                            && local.draft.text.len() == 0
                            && local.draft.tiles.is_empty()
                            && !local.draft.locked()
                        {
                            this.return_text(place, "Continue.", window, cx);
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
}

#[cfg(test)]
mod tests;
