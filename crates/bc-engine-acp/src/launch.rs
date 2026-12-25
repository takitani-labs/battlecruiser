use crate::{agents::Agent, options::Setting, protocol::Wire};
use bc_engine::{
    Engine, Found, Launch, Session, Spec, clean, find_program, rows::Paths, sign_in, var,
};
use bc_proto::Failure;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) struct Acp(pub &'static Agent);

impl Engine for Acp {
    fn name(&self) -> &'static str {
        self.0.name
    }

    fn title(&self) -> &'static str {
        self.0.title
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
            .filter(|(_, home)| agent.signed_in.iter().any(|at| holds(&home.join(at))))
            .map(|(name, home)| Found {
                name,
                home,
                models: Vec::new(),
                model: None,
                effort: None,
            })
            .collect()
    }

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        let agent = self.0;
        let person = var(&spec.env, "HOME").map(Path::new);
        let version = person
            .zip(agent.version)
            .and_then(|(person, file)| fs::read_to_string(person.join(file)).ok())
            .unwrap_or_default();
        let first: Vec<_> = agent
            .first
            .iter()
            .map(|place| place.replace("{}", version.trim()))
            .collect();
        let first: Vec<_> = first.iter().map(String::as_str).collect();
        let program = find_program(agent.program, agent.own, &first, &spec.env)?;

        let default = person.is_some_and(|p| spec.home == p.join(agent.home));
        let login = match agent.homes {
            None => agent.login.into(),
            Some((name, _)) if default => format!("env -u {name} {}", agent.login),
            Some((name, _)) => sign_in(name, &spec.home, person, agent.login),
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
        let effort = match spec.effort {
            None => resumed.then_some(Setting::DefaultEffort),
            effort => effort.map(Setting::Effort),
        };
        let mode = agent.mode.map(Setting::Mode);
        let settings = mode.into_iter().chain(model).chain(effort).collect();
        let protocol = Wire::new(agent, paths, login, spec.resume, settings);

        let folders = person.into_iter().chain(spec.cwd.ancestors());
        let settings = folders.flat_map(|folder| agent.settings.iter().map(|at| folder.join(at)));
        let settings: String = settings
            .filter_map(|file| fs::read_to_string(file).ok())
            .collect();
        let mut env = clean(spec.env, agent.vendor);
        env.retain(|(name, _)| {
            let key = agent.keys.lines().find(|key| name == key);
            key.is_none_or(|key| settings.contains(&format!("{{env:{key}}}")))
        });
        if let Some((name, _)) = agent.homes.filter(|_| !default) {
            env.push((name.into(), spec.home.into_os_string()));
        }
        env.extend(agent.env.iter().map(|(k, v)| (k.into(), v.into())));
        Ok(Session {
            launch: Launch {
                program,
                args: agent.args.iter().map(Into::into).collect(),
                cwd: spec.cwd,
                env,
            },
            protocol: Box::new(protocol),
        })
    }
}

fn holds(path: &Path) -> bool {
    path.is_file() || fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}
