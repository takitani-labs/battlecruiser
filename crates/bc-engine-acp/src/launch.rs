use crate::{agents::Agent, options::Setting, protocol::Wire};
use bc_engine::{
    Engine, Found, Launch, Program, Protocol, Session, Spec, clean, find_program, rows::Paths,
    sign_in, var,
};
use bc_proto::Failure;
use serde_json::Value;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

pub(crate) struct Acp(pub &'static Agent);

/// No settings are longer than this.
const MOST: u64 = 1024 * 1024;

/// What a file says that anybody may have put there. To open a pipe would wait for its other end.
fn words(file: &Path) -> Option<String> {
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
            .map(|(name, home)| Found { name, home })
            .collect()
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

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        let agent = self.0;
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
        let mode = agent.mode.map(|mode| Setting::Mode(mode.into()));
        let settings = mode.into_iter().chain(model).chain(effort).collect();
        let protocol = Wire::new(agent, paths, login, spec.resume, settings);

        let folders = person.into_iter().chain(spec.cwd.ancestors());
        let settings = folders.flat_map(|folder| agent.settings.iter().map(|at| folder.join(at)));
        let settings: String = settings.filter_map(|file| words(&file)).collect();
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
