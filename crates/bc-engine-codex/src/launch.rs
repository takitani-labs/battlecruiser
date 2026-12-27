use crate::{
    Codex, list, nonempty,
    outside::Rollout,
    protocol::{Start, Wire, shown},
};
use bc_engine::{
    Engine, Found, Launch, Program, Protocol, Reader, Session, Spec, clean, entries, find_program,
    rows::Paths, sign_in, small_json, var,
};
use bc_proto::{Failure, Model};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The plugin for Claude Code. One server, which nobody waits for, does the work of all that it is asked.
const PLUGIN: &str = "codex-companion.mjs";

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
            .map(|(name, home)| Found { name, home })
            .collect()
    }

    fn settings(&self, home: &Path) -> (Option<String>, Option<String>) {
        let settings = settings(home);
        (text(settings.model), text(settings.model_reasoning_effort))
    }

    /// The list that Codex got last, which it keeps. It sends the same one, but only once a conversation is open.
    fn models(&self, home: &Path) -> Vec<Model> {
        let kept = small_json(&home.join("models_cache.json")).unwrap_or_default();
        let listed = |model: &&Value| model["visibility"] == "list";
        let mut models: Vec<_> = list(&kept["models"]).iter().filter(listed).collect();
        models.sort_by_key(|model| model["priority"].as_i64().unwrap_or(i64::MAX));
        let models = models.into_iter().filter_map(|model| {
            let efforts = list(&model["supported_reasoning_levels"]).iter();
            let efforts = efforts.map(|level| &level["effort"]);
            shown(&model["slug"], &model["display_name"], efforts)
        });
        models.collect()
    }

    fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>> {
        Ok(Box::new(serde_json::from_value::<Wire>(saved)?))
    }

    fn sign_in(&self) -> Option<Vec<&'static str>> {
        Some(vec!["login"])
    }

    fn outside(&self, program: &Program) -> Option<PathBuf> {
        let mut words = program.args().iter().map(String::as_str);
        let works = match program.name() {
            "codex" => words
                .take_while(|word| *word != "--")
                .any(|word| matches!(word, "exec" | "e" | "review")),
            PLUGIN => matches!(words.next(), Some("task" | "review" | "adversarial-review")),
            _ => false,
        };
        let home = program.var("CODEX_HOME").filter(|_| works);
        let default = || Some(program.var("HOME").filter(|_| works)?.join(".codex"));
        home.or_else(default)
    }

    fn session_of(&self, program: &Program, homes: &[PathBuf]) -> Option<PathBuf> {
        if program.name() == PLUGIN {
            let id = asked_for(program)?;
            return homes.iter().find_map(|home| conversation(home, &id));
        }
        let folders = homes.iter().map(|home| home.join("sessions"));
        let folders: Vec<_> = folders.flat_map(|folder| folder.canonicalize()).collect();
        let is_session = |path: &PathBuf| {
            let name = path.file_name().and_then(|name| name.to_str());
            name.is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
                && folders.iter().any(|folder| path.starts_with(folder))
        };
        // Those of its own agents are newer, and the time is in the name.
        program.files().into_iter().filter(is_session).min()
    }

    fn reader(&self, paths: Paths) -> Option<Box<dyn Reader>> {
        Some(Box::new(Rollout::new(paths)))
    }

    fn read_on(&self, saved: Value) -> Option<Box<dyn Reader>> {
        let reader: Rollout = serde_json::from_value(saved).ok()?;
        Some(Box::new(reader))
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

/// The conversation that the plugin has with Codex for this program, as it noted it.
fn asked_for(program: &Program) -> Option<String> {
    const RECENT: Duration = Duration::from_secs(3600);
    let state = match program.var("CLAUDE_PLUGIN_DATA") {
        Some(data) => data.join("state"),
        None => {
            let folder = program.var("TMPDIR").unwrap_or_else(|| "/tmp".into());
            folder.join("codex-companion")
        }
    };
    let jobs = entries(&state).flat_map(|project| entries(&project.join("jobs")));
    let mut jobs = jobs.filter(|job| {
        let written = job.metadata().and_then(|file| file.modified()).ok();
        let age = written.map(|at| at.elapsed().unwrap_or_default());
        age.is_some_and(|age| age < RECENT)
    });
    jobs.find_map(|job| {
        let job = small_json(&job).ok()?;
        let id = nonempty(&job["threadId"])?;
        (job["pid"] == program.pid).then(|| id.into())
    })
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
