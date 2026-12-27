use crate::{
    Codex,
    protocol::{Start, Wire},
};
use bc_engine::{
    Engine, Found, Launch, Protocol, Session, Spec, clean, find_program, rows::Paths, sign_in, var,
};
use bc_proto::Failure;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

impl Engine for Codex {
    fn name(&self) -> &'static str {
        "codex"
    }

    fn title(&self) -> &'static str {
        "Codex"
    }

    /// The service may refuse the reasoning, which is encrypted. The turn fails then.
    fn shares(&self) -> bool {
        true
    }

    fn accounts(&self, person: &Path) -> Vec<Found> {
        let mut homes = homes(person);
        homes.retain(|(_, home)| home.join("auth.json").is_file());
        let own = person.join(".codex");
        if let Some((_, default)) = homes.pop_if(|(_, home)| *home == own) {
            let same = |home: &Path| home.canonicalize().ok() == default.canonicalize().ok();
            if !homes.iter().any(|(_, home)| same(home)) {
                homes.push(("default".into(), default));
            }
        }
        homes
            .into_iter()
            .map(|(name, home)| Found {
                name,
                home,
                models: vec![],
            })
            .collect()
    }

    fn settings(&self, home: &Path) -> (Option<String>, Option<String>) {
        let settings = settings(home);
        (text(settings.model), text(settings.model_reasoning_effort))
    }

    fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>> {
        Ok(Box::new(serde_json::from_value::<Wire>(saved)?))
    }

    fn sign_in(&self) -> Option<Vec<&'static str>> {
        Some(vec!["login"])
    }

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        let person = var(&spec.env, "HOME").map(Path::new);
        let program = find_program("codex", "BATTLECRUISER_CODEX", &[], &spec.env)?;
        let settings = settings(&spec.home);
        let mut config = Map::new();
        if let Some(effort) = spec.effort {
            config.insert("model_reasoning_effort".into(), effort.into());
        }
        if settings.model_reasoning_summary.is_none() {
            config.insert("model_reasoning_summary".into(), "auto".into());
        }
        let elsewhere = spec
            .resume
            .as_ref()
            .and_then(|id| elsewhere(id, &spec.home, person?));
        let protocol = Wire::new(
            Paths {
                cwd: spec.cwd.clone(),
                person: person.map(Path::to_owned),
            },
            sign_in("CODEX_HOME", &spec.home, person, "codex login"),
            Start {
                resume: spec.resume,
                path: elsewhere.map(|path| path.to_string_lossy().into_owned()),
                model: spec.model,
                provider: text(settings.model_provider).unwrap_or("openai".into()),
                config: Value::Object(config),
            },
        );
        // Codex takes keys and tokens from its variables, and those would pay instead of the account.
        let mut env = clean(spec.env, &["CODEX_", "OPENAI_"]);
        env.push(("CODEX_HOME".into(), spec.home.into_os_string()));
        Ok(Session {
            launch: Launch {
                program,
                args: ["app-server", "-c", "analytics.enabled=false"]
                    .map(Into::into)
                    .into(),
                cwd: spec.cwd,
                env,
            },
            protocol: Box::new(protocol),
        })
    }
}

/// Every home there is, signed in or not. The default one is last.
fn homes(person: &Path) -> Vec<(String, PathBuf)> {
    let profiles = fs::read_dir(person.join(".codex-profiles"));
    let profiles = profiles.into_iter().flatten().flatten();
    let mut homes: Vec<_> = profiles
        .map(|entry| (entry.file_name().to_string_lossy().into(), entry.path()))
        .collect();
    homes.sort();
    homes.push(("default".into(), person.join(".codex")));
    homes
}

/// The rest of the file can hold tokens.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Settings {
    model: Option<toml::Value>,
    model_provider: Option<toml::Value>,
    model_reasoning_effort: Option<toml::Value>,
    model_reasoning_summary: Option<toml::Value>,
}

fn settings(home: &Path) -> Settings {
    let path = home.join("config.toml");
    if !path.is_file() {
        return Settings::default();
    }
    let text = fs::read_to_string(path).unwrap_or_default();
    toml::from_str(&text).unwrap_or_default()
}

fn text(value: Option<toml::Value>) -> Option<String> {
    value?.as_str().map(str::to_owned)
}

/// The file of a conversation that is not in `home` but with another account. Codex finds a conversation by its id only
/// in the home it runs with, but goes on with any file that it is given.
fn elsewhere(id: &str, home: &Path, person: &Path) -> Option<PathBuf> {
    if conversation(home, id).is_some() {
        return None;
    }
    let homes = homes(person).into_iter();
    homes
        .filter(|(_, other)| other != home)
        .find_map(|(_, other)| conversation(&other, id))
}

/// Codex keeps them by year, month and day, so the newest is found first. It can pack one that was not used for a week,
/// and unpacks it when it goes on.
fn conversation(home: &Path, id: &str) -> Option<PathBuf> {
    let ending = format!("-{id}.jsonl");
    let mut folders = vec![(home.join("sessions"), 3)];
    while let Some((folder, below)) = folders.pop() {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut paths: Vec<_> = entries.map(|entry| entry.path()).collect();
        if below > 0 {
            paths.sort();
            folders.extend(paths.into_iter().map(|path| (path, below - 1)));
            continue;
        }
        paths.retain(|path| {
            let name = path.to_string_lossy();
            name.trim_end_matches(".zst").ends_with(&ending)
        });
        // Both are there while Codex packs or unpacks it, and then the packed one can be in the middle of that.
        if let Some(file) = paths.into_iter().min() {
            return Some(file);
        }
    }
    None
}
