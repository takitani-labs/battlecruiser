use crate::{Account, Config, Mode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read};
use std::path::Path;

const MAX_BYTES: usize = 1024 * 1024;

pub const CHECK_HINT: &str = r#"Battlecruiser Auto is on for builds and tests. For heavy checks that can run on a mapped machine, use "${BATTLECRUISERD:-battlecruiserd}" run --auto -- COMMAND from the Git root. It compares local and remote load. Add --docker after --auto when a script or test uses Docker. Direct docker and docker-compose commands are detected automatically. Remote copies include nonignored new files. Keep checks local if they need secrets, Git metadata, local services or local build output. Never send private data."#;

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machines {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_checks: bool,
    #[serde(default)]
    pub local: Preference,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub local_overrides: BTreeMap<String, Preference>,
    pub hosts: Vec<Host>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub name: String,
    pub ssh: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
    #[serde(default)]
    pub preference: Preference,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, Preference>,
    // Existing machines already accept Docker checks through Auto.
    #[serde(default = "enabled")]
    pub docker: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub docker_overrides: BTreeMap<String, bool>,
    #[serde(default)]
    pub projects: BTreeMap<String, String>,
}

impl Host {
    pub fn docker_for(&self, path: &str) -> bool {
        self.docker_overrides
            .get(path)
            .copied()
            .unwrap_or(self.docker)
    }

    pub fn auto_connect(&self) -> bool {
        self.enabled
            && (self.preference != Preference::Manual
                || self.overrides.values().any(|p| *p != Preference::Manual))
    }
}

/// Pin the SSH destination and project so editing a machine cannot silently move a thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Teleport {
    pub machine: String,
    pub ssh: String,
    pub project: String,
    pub workspace: crate::RequestId,
}

impl Teleport {
    pub fn directory(&self) -> String {
        format!("{}--worktrees/teleport-{}", self.project, self.workspace)
    }

    pub fn matches(&self, host: &Host, local: &str) -> bool {
        host.enabled
            && host.name == self.machine
            && host.ssh == self.ssh
            && host.projects.get(local) == Some(&self.project)
    }
}

fn enabled() -> bool {
    true
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preference {
    Prefer,
    #[default]
    Normal,
    Less,
    Manual,
}

impl Preference {
    pub fn weight(self) -> Option<f64> {
        match self {
            Self::Prefer => Some(2.),
            Self::Normal => Some(1.),
            Self::Less => Some(0.5),
            Self::Manual => None,
        }
    }
}

impl Machines {
    pub fn read(home: &Path) -> io::Result<Self> {
        let file = match std::fs::File::open(home.join("machines.json")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut bytes = vec![];
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        check_size(&bytes)?;
        let list: Self = serde_json::from_slice(&bytes)?;
        list.validate()?;
        Ok(list)
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        check_size(&bytes)?;
        Ok(bytes)
    }

    fn validate(&self) -> io::Result<()> {
        if self.local_overrides.keys().any(|p| !p.starts_with('/')) {
            return Err(io::Error::other(
                "Use absolute local paths for repository preferences.",
            ));
        }
        let mut names = HashSet::from(["local", "auto"]);
        let mut targets = HashSet::new();
        for host in &self.hosts {
            if !valid_name(&host.name) {
                return Err(io::Error::other(
                    "Use a machine name like build-box, without spaces or a leading dash.",
                ));
            }
            if !names.insert(&host.name) {
                return Err(io::Error::other("That name is already used or reserved."));
            }
            check_target(&host.ssh, host.socket.as_deref())?;
            if !targets.insert((&host.ssh, &host.socket)) {
                return Err(io::Error::other(
                    "That SSH target and socket are already in use.",
                ));
            }
            let mut paths = HashSet::new();
            for (here, there) in &host.projects {
                if !here.starts_with('/') || !there.starts_with('/') || !paths.insert(there) {
                    return Err(io::Error::other(
                        "Use distinct absolute paths for each project on both machines.",
                    ));
                }
            }
            if host
                .overrides
                .keys()
                .chain(host.docker_overrides.keys())
                .any(|p| !host.projects.contains_key(p))
            {
                return Err(io::Error::other(
                    "Map the repository before setting its preference.",
                ));
            }
        }
        Ok(())
    }

    pub fn preference(&self, index: usize, local: Option<&str>) -> Preference {
        let (global, overrides) = if index == 0 {
            (self.local, &self.local_overrides)
        } else if let Some(host) = self.hosts.get(index - 1) {
            (host.preference, &host.overrides)
        } else {
            return Preference::Manual;
        };
        local
            .and_then(|path| overrides.get(path))
            .copied()
            .unwrap_or(global)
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

fn check_size(bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err(io::Error::other("machines.json exceeds 1 MiB"));
    }
    Ok(())
}

pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-@".contains(&c))
}

pub fn check_target(ssh: &str, socket: Option<&str>) -> io::Result<()> {
    if !valid_name(ssh) {
        return Err(io::Error::other(
            "Enter an SSH alias or user@host. Put options in your SSH config.",
        ));
    }
    if socket
        .is_some_and(|s| !s.starts_with('/') || s.contains(['\0', '\n', '\r', ':', '%', '$', '\\']))
    {
        return Err(io::Error::other(
            "Enter an absolute remote socket path or leave it blank.",
        ));
    }
    Ok(())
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
        let weight = preference.weight()?;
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
            mode: config.mode.as_deref().map(str::to_owned),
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
    fn the_editor_writes_only_configurations_the_cli_can_read() {
        let mut list: Machines =
            serde_json::from_str(r#"{"hosts":[{"name":"build","ssh":"dev@build-box"}]}"#).unwrap();
        let bytes = list.encode().unwrap();
        assert_eq!(serde_json::from_slice::<Machines>(&bytes).unwrap(), list);
        for value in ["", "-p22", "dev@box -p 22", "user:password@box"] {
            assert!(check_target(value, None).is_err());
        }
        for socket in ["socket", "/tmp/socket:other", "/tmp/%h", "/tmp/$USER"] {
            assert!(check_target("build-box", Some(socket)).is_err());
        }
        let mut other = list.hosts[0].clone();
        other.name = "lab".into();
        list.hosts.push(other);
        assert!(list.encode().is_err());
        list.hosts[1].ssh = "lab".into();
        for name in ["local", "auto", "build"] {
            list.hosts[1].name = name.into();
            assert!(list.encode().is_err());
        }
        list.hosts[1].name = "lab".into();
        list.hosts[1].projects = BTreeMap::from([
            ("/one".into(), "/dst".into()),
            ("/two".into(), "/dst".into()),
        ]);
        assert!(list.encode().is_err());
        list.hosts[1]
            .projects
            .insert("/two".into(), "/".repeat(MAX_BYTES));
        assert!(list.encode().is_err());
    }

    #[test]
    fn preferences_inherit_by_local_path_and_require_an_existing_remote_mapping() {
        use Preference::*;
        let mut list: Machines = serde_json::from_str(
            r#"{
            "local":"less", "local_overrides":{"/one":"normal"},
            "hosts":[{"name":"build","ssh":"box","preference":"manual",
                "projects":{"/one":"/work/one","/two":"/work/two"},
                "overrides":{"/one":"prefer"}}]
        }"#,
        )
        .unwrap();
        assert_eq!(list.preference(0, Some("/one")), Normal);
        assert_eq!(list.preference(0, Some("/two")), Less);
        let local = list.mapped(1, "/work/one", 0);
        assert_eq!(list.preference(1, local), Prefer);
        assert_eq!(list.preference(1, Some("/two")), Manual);
        assert_eq!(list.preference(1, None), Manual);
        assert!(list.hosts[0].auto_connect());
        assert_eq!(
            serde_json::from_slice::<Machines>(&list.encode().unwrap()).unwrap(),
            list
        );
        list.hosts[0].projects.remove("/one");
        assert!(list.encode().is_err());
        list.hosts[0].overrides.clear();
        assert!(!list.hosts[0].auto_connect());
        list.local_overrides.insert("relative".into(), Less);
        assert!(list.encode().is_err());
    }

    #[test]
    fn docker_preferences_inherit_and_only_apply_to_mapped_paths() {
        let mut list: Machines = serde_json::from_str(
            r#"{"hosts":[{"name":"lab","ssh":"box","projects":{"/one":"/repo"}}]}"#,
        )
        .unwrap();
        assert!(list.hosts[0].docker_for("/one"));
        list.hosts[0].docker = false;
        list.hosts[0].docker_overrides.insert("/one".into(), true);
        assert!(list.hosts[0].docker_for("/one"));
        assert!(!list.hosts[0].docker_for("/two"));
        assert_eq!(
            serde_json::from_slice::<Machines>(&list.encode().unwrap()).unwrap(),
            list
        );
        list.hosts[0].projects.clear();
        assert!(list.encode().is_err());
    }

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
