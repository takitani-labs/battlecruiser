use crate::{Account, Config, Mode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::path::Path;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machines {
    #[serde(default)]
    pub local: Preference,
    pub hosts: Vec<Host>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub name: String,
    pub ssh: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub socket: Option<String>,
    #[serde(default)]
    pub preference: Preference,
    #[serde(default)]
    pub projects: BTreeMap<String, String>,
}

fn enabled() -> bool {
    true
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    Prefer,
    #[default]
    Normal,
    Less,
    Manual,
}

impl Machines {
    pub fn read(home: &Path) -> io::Result<Self> {
        let file = match std::fs::File::open(home.join("machines.json")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut bytes = vec![];
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 1024 * 1024 {
            return Err(io::Error::other("machines.json exceeds 1 MiB"));
        }
        let list: Self = serde_json::from_slice(&bytes)?;
        let mut names = HashSet::from(["local", "auto"]);
        let mut targets = HashSet::new();
        for host in &list.hosts {
            let valid = |s: &str| {
                !s.is_empty()
                    && !s.starts_with('-')
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-@".contains(&c))
            };
            if !valid(&host.name)
                || !valid(&host.ssh)
                || !names.insert(&host.name)
                || !targets.insert((&host.ssh, &host.socket))
                || host.socket.as_ref().is_some_and(|s| {
                    !s.starts_with('/') || s.contains(['\0', '\n', '\r', ':', '%', '$', '\\'])
                })
            {
                return Err(io::Error::other(
                    "Invalid or duplicate machine name, SSH target or socket",
                ));
            }
            let mut paths = HashSet::new();
            for (here, there) in &host.projects {
                if !here.starts_with('/') || !there.starts_with('/') || !paths.insert(there) {
                    return Err(io::Error::other(
                        "Map distinct absolute project paths in machines.json",
                    ));
                }
            }
        }
        Ok(list)
    }

    /// Index zero is the local daemon. The local path is the common key, even between two remotes.
    pub fn mapped<'a>(&'a self, from: usize, path: &'a str, to: usize) -> Option<&'a str> {
        let key = if from == 0 {
            path
        } else {
            self.hosts
                .get(from - 1)?
                .projects
                .iter()
                .find(|(_, p)| *p == path)?
                .0
        };
        if to == 0 {
            Some(key)
        } else {
            self.hosts
                .get(to - 1)?
                .projects
                .get(key)
                .map(String::as_str)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub cpus: u32,
    pub busy: f64,
    pub available: u64,
    pub total: u64,
}

impl Load {
    pub fn score(self, preference: Preference) -> Option<f64> {
        let weight = match preference {
            Preference::Manual => return None,
            Preference::Less => 0.5,
            Preference::Normal => 1.,
            Preference::Prefer => 2.,
        };
        if self.cpus == 0
            || !(0.0..95.).contains(&self.busy)
            || self.available > self.total
            || self.available as f64 <= self.total as f64 * 0.05
        {
            return None;
        }
        let free = f64::from(self.cpus) * (1. - self.busy / 100.);
        Some(weight * (free * self.available as f64).sqrt())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub engine: String,
    pub default_mode: Option<Mode>,
    pub mode: Option<String>,
}

impl Agent {
    pub fn of(account: &Account, config: &Config) -> Self {
        Self {
            engine: account.engine.clone(),
            default_mode: account.mode.clone(),
            mode: config.mode.clone(),
        }
    }

    pub fn accepts(&self, account: &Account, now: i64) -> bool {
        account.in_use()
            && account.engine == self.engine
            && account.limited_until.is_none_or(|until| until <= now)
            && match &self.mode {
                Some(id) => account.modes.iter().any(|m| m.id == *id),
                None => self.default_mode == account.mode,
            }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub agent: Agent,
    pub title: String,
    pub messages: Vec<Message>,
    pub base: String,
    pub changes: BTreeMap<String, Option<Edit>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub user: bool,
    pub text: String,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub data: String,
    pub executable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn load_requires_both_resources_and_applies_preference() {
        use Preference::*;
        let a = Load {
            cpus: 4,
            busy: 50.,
            available: 50,
            total: 100,
        };
        assert!(a.score(Prefer) > a.score(Normal));
        assert!(a.score(Less) < a.score(Normal));
        assert!(Load { cpus: 8, ..a }.score(Normal) > a.score(Normal));
        assert!(Load { available: 75, ..a }.score(Normal) > a.score(Normal));
        assert_eq!(a.score(Manual), None);
        for load in [
            Load { busy: 95., ..a },
            Load { available: 5, ..a },
            Load { cpus: 0, ..a },
            Load {
                busy: f64::NAN,
                ..a
            },
        ] {
            assert_eq!(load.score(Prefer), None);
        }
    }

    #[test]
    fn a_project_has_to_be_mapped_in_both_directions() {
        let list: Machines = serde_json::from_str(
            r#"{"hosts":[
            {"name":"build","ssh":"work","projects":{"/here/app":"/work/checkout"}},
            {"name":"mac","ssh":"mac","projects":{"/here/app":"/Users/dev/app"}}
        ]}"#,
        )
        .unwrap();
        assert_eq!(list.mapped(1, "/work/checkout", 2), Some("/Users/dev/app"));
        assert_eq!(list.mapped(2, "/Users/dev/app", 0), Some("/here/app"));
        assert_eq!(list.mapped(0, "/other/app", 1), None);
        assert_eq!(list.mapped(1, "/here/app", 2), None);
    }
}
