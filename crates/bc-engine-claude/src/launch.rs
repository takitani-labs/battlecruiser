use crate::{Claude, protocol::Wire};
use bc_engine::{Engine, Found, Launch, Session, Spec};
use bc_proto::{Failure, Model};
use serde::Deserialize;
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

impl Engine for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn accounts(&self, person: &Path) -> Vec<Found> {
        let mut profiles: Vec<_> = fs::read_dir(person.join(".claude-profiles"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                account(
                    entry.path(),
                    entry.file_name().to_string_lossy().into_owned(),
                )
            })
            .collect();
        profiles.sort_by(|(a, left), (b, right)| b.cmp(a).then(left.name.cmp(&right.name)));
        profiles.extend(account(person.join(".claude"), "default".into()));
        profiles.into_iter().map(|(_, account)| account).collect()
    }

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        let get = |name: &str| {
            spec.env
                .iter()
                .find(|(k, v)| k == name && !v.is_empty())
                .map(|(_, v)| v.as_os_str())
        };
        let person = get("HOME").map(Path::new);
        let program = program(get("BATTLECRUISER_CLAUDE"), person, get("PATH"))?;
        let default = person.is_some_and(|p| spec.home == p.join(".claude"));
        let protocol = Wire::new(
            Paths {
                cwd: spec.cwd.clone(),
                person: person.map(Path::to_owned),
            },
            if default {
                "env -u CLAUDE_CONFIG_DIR claude auth login".into()
            } else {
                login_command(&spec.home, person)
            },
        );

        let mut args: Vec<OsString> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-mode",
            "bypassPermissions",
            "--permission-prompt-tool",
            "stdio",
            "--disallowedTools",
            "EnterPlanMode,ExitPlanMode",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        for (flag, value) in [("--model", spec.model), ("--effort", spec.effort)] {
            if let Some(value) = value {
                args.extend([flag.into(), value.into()]);
            }
        }
        if let Some(id) = spec.resume {
            args.extend([
                "--resume".into(),
                id.into(),
                "--allow-account-switch".into(),
            ]);
        }

        let mut env = spec.env;
        env.retain(|(key, _)| {
            let name = key.as_encoded_bytes();
            !["CLAUDE", "ANTHROPIC", "BATTLECRUISER", "CODEX_COMPANION"]
                .iter()
                .any(|prefix| name.starts_with(prefix.as_bytes()))
                && !matches!(
                    name,
                    b"AI_AGENT"
                        | b"NODE_OPTIONS"
                        | b"DEBUG"
                        | b"ELECTRON_RUN_AS_NODE"
                        | b"DISABLE_UPDATES"
                        | b"DISABLE_INSTALLATION_CHECKS"
                )
        });
        if !default {
            env.push(("CLAUDE_CONFIG_DIR".into(), spec.home.into_os_string()));
        }
        env.extend([
            ("CLAUDE_CODE_ENTRYPOINT".into(), "battlecruiser".into()),
            ("DISABLE_UPDATES".into(), "1".into()),
            ("DISABLE_INSTALLATION_CHECKS".into(), "1".into()),
            ("CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG".into(), "1".into()),
        ]);
        Ok(Session {
            launch: Launch {
                program,
                args,
                cwd: spec.cwd,
                env,
            },
            protocol: Box::new(protocol),
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    model: Value,
    effort_level: Value,
}

fn account(home: PathBuf, name: String) -> Option<(bool, Found)> {
    let credentials = home.join(".credentials.json").is_file();
    let path = home.join("settings.json");
    let settings = if path.is_file() {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    } else if credentials {
        Settings::default()
    } else {
        return None;
    };
    let models = ["Opus", "Fable", "Sonnet", "Haiku"]
        .into_iter()
        .map(|name| Model {
            id: name.to_ascii_lowercase(),
            name: name.into(),
            efforts: ["low", "medium", "high", "xhigh", "max"]
                .map(String::from)
                .into(),
        })
        .collect();
    Some((
        credentials,
        Found {
            name,
            home,
            models,
            model: settings.model.as_str().map(str::to_owned),
            effort: settings.effort_level.as_str().map(str::to_owned),
        },
    ))
}

fn program(
    explicit: Option<&OsStr>,
    person: Option<&Path>,
    path: Option<&OsStr>,
) -> Result<PathBuf, Failure> {
    let executable = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let first = explicit
        .map(PathBuf::from)
        .or_else(|| person.map(|h| h.join(".local/bin/claude")));
    if let Some(p) = &first
        && executable(p)
    {
        return Ok(p.clone());
    }
    let mut tried = first;
    if explicit.is_none() {
        for dir in path.into_iter().flat_map(std::env::split_paths) {
            let p = dir.join("claude");
            if executable(&p) {
                return Ok(p);
            }
            if tried.is_none() {
                tried = Some(p);
            }
        }
    }
    Err(Failure::NoProgram {
        path: tried
            .unwrap_or_else(|| "claude".into())
            .to_string_lossy()
            .into_owned(),
    })
}

fn login_command(home: &Path, person: Option<&Path>) -> String {
    let relative = person.and_then(|p| home.strip_prefix(p).ok());
    let name = relative.unwrap_or(home).to_string_lossy();
    let prefix = if relative.is_some() {
        if name.is_empty() { "~" } else { "~/" }
    } else {
        ""
    };
    let quoted = if name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
    {
        name.into_owned()
    } else {
        format!("'{}'", name.replace('\'', "'\\''"))
    };
    format!("CLAUDE_CONFIG_DIR={prefix}{quoted} claude auth login")
}

pub(crate) struct Paths {
    pub cwd: PathBuf,
    pub person: Option<PathBuf>,
}

impl Paths {
    pub fn display(&self, path: &Path) -> String {
        if let Ok(relative) = path.strip_prefix(&self.cwd) {
            return relative.to_string_lossy().into_owned();
        }
        if let Some(relative) = self.person.as_ref().and_then(|p| path.strip_prefix(p).ok()) {
            if relative.as_os_str().is_empty() {
                return "~".into();
            }
            return Path::new("~").join(relative).to_string_lossy().into_owned();
        }
        if path == Path::new(".") {
            String::new()
        } else {
            path.to_string_lossy().into_owned()
        }
    }
}
