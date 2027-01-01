use crate::{
    agents::{Agent, CopySession},
    catalog,
    options::{KnownEfforts, Setting},
    past::Store,
    protocol::{Replay, Wire},
};
use bc_engine::{
    BriefSpec, Engine, Found, Launch, Program, Protocol, Session, Spec, clean, find_program,
    rows::Paths, sign_in, var,
};
use bc_proto::{Failure, Mode, ModeChoice, Model};
use serde_json::Value;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::{ffi::OsString, fs, io};

pub(crate) struct Acp(pub &'static Agent);

/// No settings are longer than this.
const MOST: u64 = 1024 * 1024;

/// What a file says that anybody may have put there. To open a pipe would wait for its other end.
pub(crate) fn words(file: &Path) -> Option<String> {
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let file = fs::File::open(file).ok()?;
    file.take(MOST).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

impl Engine for Acp {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn title(&self) -> &'static str {
        self.0.title
    }

    fn shares(&self) -> bool {
        false
    }

    fn mode(&self) -> Mode {
        self.0.runs_in(true)
    }

    fn modes(&self) -> Vec<ModeChoice> {
        self.0
            .modes
            .iter()
            .map(|(id, name, does)| ModeChoice {
                id: format!("{}:{id}", self.name()),
                name: (*name).into(),
                does: (*does).into(),
            })
            .collect()
    }

    fn past(&self, homes: &[PathBuf]) -> Option<bc_engine::Listing> {
        Some(self.0.store.read(homes, None))
    }

    fn accounts(&self, person: &Path) -> Vec<Found> {
        let agent = self.0;
        let mut homes: Vec<(String, PathBuf)> = agent
            .homes
            .and_then(|(_, folder)| fs::read_dir(person.join(folder)).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                )
            })
            .collect();
        homes.sort();
        homes.push(("default".into(), person.join(agent.home)));
        homes
            .into_iter()
            .filter(|(_, home)| self.signed_in(home))
            .map(|(name, home)| Found { name, home })
            .collect()
    }

    fn settings(&self, home: &Path) -> (Option<String>, Option<String>) {
        catalog::settings(self.0.name, home)
    }

    fn models(&self, home: &Path) -> Vec<Model> {
        catalog::models(self.0.name, home)
    }

    fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>> {
        Ok(Box::new(serde_json::from_value::<Wire>(saved)?))
    }

    fn sign_in(&self) -> Option<Vec<&'static str>> {
        let words = self.0.login.split(' ').skip(1);
        self.0.browser.then(|| words.collect())
    }

    fn outside(&self, program: &Program) -> Option<PathBuf> {
        let agent = self.0;
        let once = |word: &String| {
            let flag = word.split_once('=').filter(|_| word.starts_with("--"));
            agent.once.contains(&flag.map_or(word, |(flag, _)| flag))
        };
        let (name, args) = (program.name(), program.args());
        let renamed = agent.renamed.is_some_and(|new| name.starts_with(new));
        let lost = renamed && args.iter().all(String::is_empty);
        if name != agent.program && !renamed || !lost && !args.iter().any(once) {
            return None;
        }
        let home = agent.homes.and_then(|(name, _)| program.var(name));
        home.or_else(|| Some(program.var("HOME")?.join(agent.home)))
    }

    fn copies(&self) -> bool {
        self.0.copy != CopySession::Never
    }

    fn relocates(&self) -> bool {
        self.0.relocates
    }

    fn tell(
        &self,
        homes: &[PathBuf],
        env: &[(OsString, OsString)],
        id: &str,
        folder: Option<&Path>,
    ) -> io::Result<Option<(bc_engine::Past, bc_engine::Telling)>> {
        let Some(past) = self.0.store.find(homes, id)? else {
            return Ok(None);
        };
        let Some(home) = past
            .homes
            .iter()
            .find(|home| self.signed_in(home))
            .or_else(|| past.homes.first())
        else {
            return Ok(None);
        };
        let spec = Spec {
            mode: None,
            home: home.clone(),
            cwd: match folder {
                Some(dir) if self.0.copy != CopySession::Grok => dir.to_path_buf(),
                _ => past.folder.clone().unwrap_or_default(),
            },
            resume: Some(past.id.clone()),
            copy_of: None,
            model: None,
            effort: None,
            ultracode: false,
            first_model: None,
            own_effort: None,
            env: env.to_vec(),
        };
        let (mut launch, wire) = self.prepare(spec).map_err(|error| {
            io::Error::other(match error {
                Failure::NoProgram { path } => format!("There is nothing to run at {path}."),
                _ => format!("{} could not start.", self.title()),
            })
        })?;
        if let Some(dir) = folder {
            launch.cwd = dir.to_path_buf();
        }
        let replay = Replay::new(wire, past.last);
        Ok(Some((
            past,
            bc_engine::Telling::Agent(launch, Box::new(replay)),
        )))
    }

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        let (launch, protocol) = self.prepare(spec)?;
        Ok(Session {
            launch,
            protocol: Box::new(protocol),
        })
    }

    fn commands(&self, spec: BriefSpec) -> Result<Option<bc_engine::Question>, Failure> {
        let Some(session) = self.brief(spec)? else {
            return Ok(None);
        };
        Ok(Some(crate::commands::question(session.launch)))
    }

    fn brief(&self, spec: BriefSpec) -> Result<Option<Session>, Failure> {
        let (launch, protocol) = self.prepare(Spec {
            mode: None,
            home: spec.home,
            cwd: spec.cwd,
            resume: None,
            copy_of: None,
            model: spec.model,
            effort: None,
            ultracode: false,
            first_model: None,
            own_effort: None,
            env: spec.env,
        })?;
        Ok(Some(Session {
            launch,
            protocol: Box::new(protocol),
        }))
    }
}

impl Acp {
    pub(crate) fn account(&self, spec: &Spec, person: &Path) -> bool {
        self.0.homes.is_some()
            || spec.home == person.join(self.0.home)
            || self
                .account_variable()
                .and_then(|key| var(&spec.env, key))
                .is_some_and(|dir| spec.home == Path::new(dir).join(self.0.name))
    }

    fn account_variable(&self) -> Option<&'static str> {
        match self.0.store {
            Store::Muse => Some("XDG_CONFIG_HOME"),
            Store::OpenCode => Some("XDG_DATA_HOME"),
            _ => None,
        }
    }

    fn signed_in(&self, home: &Path) -> bool {
        self.0.signed_in.iter().any(|at| holds(&home.join(at)))
    }

    fn chosen_mode(&self, mode: Option<&str>) -> Result<Option<&'static str>, Failure> {
        let agent = self.0;
        mode.map(|id| {
            id.split_once(':')
                .filter(|(vendor, _)| *vendor == agent.name)
                .and_then(|(_, mode)| agent.modes.iter().find(|(id, _, _)| *id == mode))
                .map(|(id, _, _)| *id)
                .ok_or_else(|| Failure::Agent {
                    message: format!("Unknown {} permission mode.", agent.title),
                })
        })
        .transpose()
    }

    pub(crate) fn launch(&self, spec: &mut Spec) -> Result<Launch, Failure> {
        let agent = self.0;
        let chosen = self.chosen_mode(spec.mode.as_deref())?;
        if let Some(account) = self.account_variable() {
            spec.env.retain(|(key, dir)| {
                if key == account {
                    return Path::new(dir).is_absolute()
                        && Path::new(dir).join(agent.name) == spec.home;
                }
                !matches!(
                    key.to_str(),
                    Some("XDG_DATA_HOME" | "XDG_CONFIG_HOME" | "XDG_STATE_HOME")
                ) || Path::new(dir).is_absolute()
            });
        }
        let person = var(&spec.env, "HOME").map(Path::new);
        let version = person
            .zip(agent.version)
            .and_then(|(person, file)| words(&person.join(file)))
            .unwrap_or_default();
        let first: Vec<_> = agent
            .first
            .iter()
            .map(|place| place.replace("{}", version.trim()))
            .collect();
        let first: Vec<_> = first.iter().map(String::as_str).collect();
        let program = find_program(agent.program, agent.own, &first, &spec.env)?;

        let default = person.is_some_and(|p| spec.home == p.join(agent.home));
        let folders = person.into_iter().chain(spec.cwd.ancestors());
        let config = var(&spec.env, "XDG_CONFIG_HOME").map(Path::new);
        let settings = folders.flat_map(|folder| {
            agent.settings.iter().map(move |at| {
                if Some(folder) == person
                    && let Some(config) = config
                    && let Some(file) = at.strip_prefix(".config/")
                {
                    return config.join(file);
                }
                folder.join(at)
            })
        });
        let settings: String = settings.filter_map(|file| words(&file)).collect();
        let mut env = clean(std::mem::take(&mut spec.env), agent.vendor);
        env.retain(|(name, _)| {
            let key = agent.keys.lines().find(|key| name == key);
            key.is_none_or(|key| settings.contains(&format!("{{env:{key}}}")))
        });
        if let Some((name, _)) = agent.homes.filter(|_| !default) {
            env.push((name.into(), spec.home.clone().into_os_string()));
        }
        if agent.name == "opencode" {
            let permission = match chosen {
                Some("edits") => {
                    r#"{"*":"ask","read":{"*":"allow","*.env":"ask","*.env.*":"ask"},"edit":"allow"}"#
                }
                Some(_) => r#"{"*":"ask","read":{"*":"allow","*.env":"ask","*.env.*":"ask"}}"#,
                None => r#""allow""#,
            };
            // Cloud environment variables have other uses, so leave them in place.
            let disabled = r#"["amazon-bedrock","google-vertex","google-vertex-anthropic","azure","azure-cognitive-services"]"#;
            let config =
                format!(r#"{{"permission":{permission},"disabled_providers":{disabled}}}"#);
            env.push(("OPENCODE_CONFIG_CONTENT".into(), config.into()));
        }
        env.extend(agent.env.iter().map(|(k, v)| (k.into(), v.into())));
        Ok(Launch {
            program,
            args: vec![],
            cwd: spec.cwd.clone(),
            env,
        })
    }

    fn prepare(&self, mut spec: Spec) -> Result<(Launch, Wire), Failure> {
        let agent = self.0;
        let mut launch = self.launch(&mut spec)?;
        let person = var(&launch.env, "HOME").map(Path::new);
        let default = person.is_some_and(|p| spec.home == p.join(agent.home));
        let login = match agent.homes {
            None => agent.login.into(),
            Some((name, _)) => {
                let home = (!default).then_some(spec.home.as_path());
                sign_in(name, home, person, agent.login)
            }
        };
        let paths = Paths {
            cwd: spec.cwd.clone(),
            person: person.map(Path::to_owned),
        };
        let resumed = spec.resume.is_some();
        let model = match spec.model {
            None if resumed => spec.first_model.map(Setting::DefaultModel),
            model => model.map(Setting::Model),
        };
        let effort = if agent.effort_config {
            None
        } else {
            match spec.effort.clone() {
                None if resumed => Some(match spec.own_effort {
                    Some(own) => Setting::OwnEffort(own),
                    None => Setting::DefaultEffort,
                }),
                effort => effort.map(Setting::Effort),
            }
        };
        let chosen = self.chosen_mode(spec.mode.as_deref())?;
        let mode = match (agent.name, chosen) {
            ("grok" | "opencode", Some(_)) => None,
            (_, Some(id)) => Some(Setting::Mode(id.into())),
            (_, None) => agent.mode.map(|mode| Setting::Mode(mode.into())),
        };
        let settings = mode.into_iter().chain(model).chain(effort).collect();
        let copy = spec
            .resume
            .as_ref()
            .filter(|id| self.copies() && spec.copy_of.as_ref() == Some(id));
        let source = copy.map(|id| {
            if agent.copy == CopySession::Grok
                && let Ok(Some(past)) = agent.store.find(std::slice::from_ref(&spec.home), id)
                && let Some(folder) = past.folder
            {
                return folder;
            }
            spec.cwd.clone()
        });
        let catalog_efforts = if agent.effort_config {
            catalog::models(agent.name, &spec.home)
                .into_iter()
                .filter(|m| !m.efforts.is_empty())
                .map(|m| {
                    (
                        m.id,
                        KnownEfforts {
                            efforts: m.efforts,
                            own: m.effort,
                        },
                    )
                })
                .collect()
        } else {
            Default::default()
        };
        let protocol = Wire::new(
            agent,
            paths,
            login,
            spec.resume,
            settings,
            source,
            catalog_efforts,
        );

        let args = if chosen.is_some() {
            agent.restricted_args
        } else {
            agent.args
        };
        let mut args: Vec<OsString> = args.iter().map(Into::into).collect();
        if agent.effort_config
            && let Some(effort) = spec.effort
            && let Ok(json) = serde_json::to_string(&effort)
        {
            args.extend([
                "-c".into(),
                format!("reasoning_effort={json}").into(),
                "-c".into(),
                "model_reasoning_efforts={}".into(),
            ]);
        }
        launch.args = args;
        Ok((launch, protocol))
    }
}

fn holds(path: &Path) -> bool {
    path.is_file() || fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}
