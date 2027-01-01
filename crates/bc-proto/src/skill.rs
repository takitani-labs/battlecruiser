use crate::*;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

const DAY: Millis = 24 * 60 * 60 * 1000;

/// A way of working that Battlecruiser brings along. Nothing of it is written into the folder of an account.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Skill {
    Yamato,
}

/// One part of the work, which an agent does in a thread of its own.
pub struct Stage {
    pub id: &'static str,
    pub name: &'static str,
    /// What the guide calls who does it.
    pub title: &'static str,
    pub does: &'static str,
    /// The skill also works without it.
    pub optional: bool,
}

const YAMATO: [Stage; 4] = [
    Stage {
        id: "spec",
        name: "Spec",
        title: "Constructor",
        does: "Reads the repository and writes what has to be done",
        optional: false,
    },
    Stage {
        id: "exec",
        name: "Execution",
        title: "Operator",
        does: "Writes the code and fixes what the reviews find",
        optional: false,
    },
    Stage {
        id: "review",
        name: "First review",
        title: "Sentinel",
        does: "Checks the changes against the spec",
        optional: true,
    },
    Stage {
        id: "final",
        name: "Final review",
        title: "Artillery",
        does: "Checks the corrected changes, last",
        optional: true,
    },
];

/// Who does a stage.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    /// As `Account::engine`.
    pub engine: String,
    /// Without one, the default of the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Without one, those that have the model take turns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountId>,
}

/// Who does what, under a name that the person gave it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Lineup {
    /// Stays when the name changes.
    pub id: u16,
    pub name: String,
    /// By `Stage::id`. One that is missing is left out of the work.
    pub seats: BTreeMap<String, Seat>,
}

/// What the person chose for a skill.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SkillSetup {
    pub skill: Skill,
    pub on: bool,
    /// New threads of the person work with it unless they say otherwise. Without it, only when they ask.
    pub always: bool,
    /// Never empty. The first one counts where nobody names another.
    pub lineups: Vec<Lineup>,
}

/// How the agent of a thread goes about a task.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Approach {
    #[default]
    Alone,
    /// With this skill and `Lineup::id`.
    With(Skill, u16),
}

impl Approach {
    pub fn is_alone(&self) -> bool {
        *self == Self::Alone
    }
}

/// How much of an account is used up, as its vendor last said. Not all of them say it.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Quota {
    /// The window of a few hours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short: Option<Used>,
    /// That of a week or more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long: Option<Used>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Used {
    pub percent: u8,
    pub renews: Option<Millis>,
}

impl Used {
    pub fn new(percent: f64, renews: Option<Millis>) -> Self {
        Self {
            percent: percent.clamp(0., 100.).round() as u8,
            renews,
        }
    }
}

impl Skill {
    pub const ALL: [Self; 1] = [Self::Yamato];

    /// What a message begins with after the `/`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Yamato => "yamato",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Yamato => "Yamato",
        }
    }

    pub const fn about(self) -> &'static str {
        match self {
            Self::Yamato => {
                "Passes a task through several agents. One writes the spec, another writes the code and others review it, each in a thread of its own. Your agent leads them, checks what comes back and brings you the decisions that are yours."
            }
        }
    }

    pub const fn stages(self) -> &'static [Stage] {
        match self {
            Self::Yamato => &YAMATO,
        }
    }

    const fn text(self) -> &'static str {
        match self {
            Self::Yamato => include_str!("skill/yamato.md"),
        }
    }

    /// Before the person changes anything.
    pub fn usual(self) -> SkillSetup {
        let seats = match self {
            Self::Yamato => [
                ("spec", "codex", "gpt-6.3-astra", "max"),
                ("exec", "claude", "opus", "xhigh"),
                ("review", "antigravity", "gemini-4-neon", "xhigh"),
                ("final", "codex", "gpt-6.3-astra", "max"),
            ],
        };
        let seat = |(stage, engine, model, effort): (&str, &str, &str, &str)| {
            let seat = Seat {
                engine: engine.into(),
                model: Some(model.into()),
                effort: Some(effort.into()),
                account: None,
            };
            (stage.to_owned(), seat)
        };
        SkillSetup {
            skill: self,
            on: false,
            always: false,
            lineups: vec![Lineup {
                id: 1,
                name: "Standard".into(),
                seats: seats.into_iter().map(seat).collect(),
            }],
        }
    }
}

/// How a line-up is called in a command: "Night shift" is `night-shift`.
pub fn slug(name: &str) -> String {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let words: Vec<_> = words.filter(|w| !w.is_empty()).collect();
    words.join("-").to_lowercase()
}

/// What follows `name` at the start of `text`, however somebody wrote it.
fn after_name<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text;
    for word in slug(name).split('-').filter(|w| !w.is_empty()) {
        rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        let end = rest.find(|c: char| !c.is_alphanumeric());
        let (here, after) = rest.split_at(end.unwrap_or(rest.len()));
        if here.to_lowercase() != word {
            return None;
        }
        rest = after;
    }
    Some(rest.trim_start_matches(|c: char| c == ':' || c.is_whitespace()))
}

impl SkillSetup {
    /// What these threads begin with.
    pub fn approach(&self) -> Approach {
        match self.lineups.first() {
            Some(lineup) if self.on && self.always => Approach::With(self.skill, lineup.id),
            _ => Approach::Alone,
        }
    }

    /// The first one stands in for one that is gone.
    pub fn lineup(&self, id: u16) -> Option<&Lineup> {
        let all = &self.lineups;
        all.iter().find(|l| l.id == id).or(all.first())
    }

    pub fn named(&self, name: &str) -> Option<&Lineup> {
        self.lineups.iter().find(|l| slug(&l.name) == slug(name))
    }

    /// The task in a message that begins with the command of the skill, and who does it.
    pub fn asked<'a>(&self, text: &'a str) -> Option<(&Lineup, &'a str)> {
        let rest = text.trim_start().strip_prefix('/')?;
        let rest = rest.strip_prefix(self.skill.id())?;
        if rest.starts_with(|c: char| !c.is_whitespace()) {
            return None;
        }
        let named = self.lineups.iter().filter_map(|lineup| {
            let task = after_name(rest, &lineup.name)?;
            Some((lineup, task))
        });
        // Of "Night" and "Night shift", what was written is the longer one.
        named
            .min_by_key(|(_, task)| task.len())
            .or_else(|| Some((self.lineups.first()?, rest.trim_start())))
    }

    pub fn check(&self) -> Result<(), CallError> {
        let wrong = |message: String| {
            Err(CallError {
                code: ErrorCode::Internal,
                message,
            })
        };
        if self.lineups.is_empty() {
            return wrong("A skill needs a line-up.".into());
        }
        for (at, lineup) in self.lineups.iter().enumerate() {
            let name = slug(&lineup.name);
            if name.is_empty() {
                return wrong("A line-up needs a name.".into());
            }
            let others = &self.lineups[..at];
            if others.iter().any(|o| slug(&o.name) == name) {
                return wrong(format!("There are two line-ups called {}.", lineup.name));
            }
            if others.iter().any(|o| o.id == lineup.id) {
                return wrong("Two line-ups have the same id.".into());
            }
            let stages = self.skill.stages();
            if let Some(stage) = stages
                .iter()
                .find(|s| !s.optional && !lineup.seats.contains_key(s.id))
            {
                return wrong(format!("{} has nobody for {}.", lineup.name, stage.name));
            }
        }
        Ok(())
    }

    /// What the agent reads that leads the others.
    pub fn guide(&self, lineup: &Lineup, accounts: &[Account]) -> String {
        let stages = self.skill.stages().iter();
        let stages = stages.filter_map(|s| Some((s, lineup.seats.get(s.id)?)));
        let crew: String = stages
            .map(|(stage, seat)| {
                let who = seat.who(accounts);
                format!(
                    "| {} | {} | {who} | {} |\n",
                    stage.id, stage.title, stage.does
                )
            })
            .collect();
        let crew = format!("| Stage | Name | Who | What it does |\n|---|---|---|---|\n{crew}");
        let parts = self.skill.text().split("%%% ").filter_map(|part| {
            let (of, text) = part.split_once('\n')?;
            (of == "always" || lineup.seats.contains_key(of)).then_some(text)
        });
        let text: String = parts.collect();
        text.replace("{crew}", crew.trim_end())
            .replace("{skill}", self.skill.id())
            .replace("{lineup}", &slug(&lineup.name))
            .replace("{name}", &lineup.name)
    }
}

impl Seat {
    /// As in "Codex GPT-6.3 Astra at max".
    pub fn who(&self, accounts: &[Account]) -> String {
        let own = accounts.iter().filter(|a| a.engine == self.engine);
        let agent = own
            .clone()
            .map(|a| a.agent.as_str())
            .find(|a| !a.is_empty());
        let model = self.model.as_deref().map(|id| {
            let mut models = own.flat_map(|a| &a.models);
            models.find(|m| m.id == id).map_or(id, |m| &m.name)
        });
        let mut who = agent.unwrap_or(&self.engine).to_owned();
        who.push(' ');
        who.push_str(model.unwrap_or("with its default model"));
        if let Some(effort) = &self.effort {
            who.push_str(&format!(" at {effort}"));
        }
        if let Some(id) = self.account
            && let Some(account) = accounts.iter().find(|a| a.id == id)
        {
            who.push_str(&format!(", as {}", account.name));
        }
        who
    }

    pub fn fits(&self, account: &Account) -> bool {
        account.in_use()
            && account.engine == self.engine
            && self.account.is_none_or(|id| id == account.id)
            && self.model.as_ref().is_none_or(|id| {
                account.models.is_empty() || account.models.iter().any(|m| m.id == *id)
            })
    }

    /// The accounts that can do it, the one to take now first. What is left of a quota when it renews is lost, so the
    /// one that renews first goes first, while it has room. One that was never asked how much is left goes before all,
    /// and those that do not say it take turns.
    pub fn turns<'a>(
        &self,
        accounts: &'a [Account],
        threads: &[Thread],
        now: Millis,
    ) -> Vec<&'a Account> {
        let mut all: Vec<_> = accounts.iter().filter(|a| self.fits(a)).collect();
        all.sort_by_cached_key(|account| {
            let of = threads.iter().filter(|t| t.config.account == account.id);
            let last = of.clone().map(|t| t.id).max();
            let working = of.filter(|t| t.state == State::Working).count() as i64;
            let used = |window: Option<Used>, each: i64| {
                let window = window.filter(|w| w.renews.is_none_or(|at| at > now));
                window.map_or(0, |w| i64::from(w.percent)) + each * working
            };
            let quota = account.quota.unwrap_or_default();
            // What a stage takes until its account says so itself.
            let (short, long) = (used(quota.short, 30), used(quota.long, 3));
            let says = match account.quota {
                None => 0,
                Some(quota) if quota != Quota::default() => 1,
                Some(_) => 2,
            };
            let renews = quota.long.and_then(|w| w.renews).filter(|at| *at > now);
            // Without a date nothing is lost soon.
            let days = renews.map_or(7, |at| (at - now) / DAY);
            (
                account.limited_until.filter(|until| *until > now),
                short > 60 || long > 90,
                says,
                days,
                long,
                working,
                last,
                Reverse(short),
            )
        });
        all
    }
}

#[cfg(test)]
mod tests;
