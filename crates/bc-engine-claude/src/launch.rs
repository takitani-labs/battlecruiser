use crate::{
    Claude, commands,
    control::with_efforts,
    nonempty,
    past::{self, Conversation, Transcript},
    protocol::{FULL, Wire},
    tasks::Tasks,
};
use bc_engine::{
    BriefSpec, Cx, Engine, Found, Launch, Listing, Past, Program, Protocol, Question, Reader,
    Session, Spec, Telling, clean, find_program, rows::Paths, sign_in, system, var,
};
use bc_proto::{Failure, Mode, ModeChoice, Model};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{fs, io};

impl Engine for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn title(&self) -> &'static str {
        "Claude"
    }

    fn shares(&self) -> bool {
        true
    }

    fn mode(&self) -> Mode {
        bc_engine::mode_in_words(FULL, FULL)
    }

    fn modes(&self) -> Vec<ModeChoice> {
        [
            ("auto", "auto", "blocks or asks about what looks risky"),
            (
                "acceptEdits",
                "accept edits",
                "edits files, asks before commands",
            ),
            ("default", "manual", "asks before edits and commands"),
            ("plan", "plan", "plans before making changes"),
            ("dontAsk", "dont ask", "denies actions that need approval"),
        ]
        .map(|(id, name, does)| ModeChoice {
            id: id.into(),
            name: name.into(),
            does: does.into(),
        })
        .into()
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

    fn settings(&self, home: &Path) -> (Option<String>, Option<String>) {
        let settings = settings(home);
        // Claude puts the variable first.
        let model = nonempty(&settings.env["ANTHROPIC_MODEL"]).or(settings.model.as_str());
        (
            model.map(str::to_owned),
            settings.effort_level.as_str().map(str::to_owned),
        )
    }

    fn models(&self, home: &Path) -> Vec<Model> {
        let efforts = ["low", "medium", "high", "xhigh", "max"];
        let settings = settings(home);
        let custom = settings.custom_models();
        if !custom.is_empty() {
            let per_model = settings.efforts();
            return custom
                .into_iter()
                .map(|id| {
                    let mut model = with_efforts(&id, &id, efforts.into_iter());
                    model.effort = per_model.get(&id).cloned();
                    model
                })
                .collect();
        }
        let model =
            |name: &str| with_efforts(&name.to_ascii_lowercase(), name, efforts.into_iter());
        ["Opus", "Fable", "Sonnet", "Haiku"].map(model).into()
    }

    fn past(&self, homes: &[PathBuf]) -> Option<Listing> {
        Some(past::list(homes))
    }

    fn relocates(&self) -> bool {
        true
    }

    fn tell(
        &self,
        homes: &[PathBuf],
        env: &[(OsString, OsString)],
        id: &str,
        folder: Option<&Path>,
    ) -> io::Result<Option<(Past, Telling)>> {
        let Some((path, past)) = past::find(homes, id) else {
            return Ok(None);
        };
        let paths = Paths {
            cwd: past
                .folder
                .clone()
                .or_else(|| folder.map(Path::to_path_buf))
                .unwrap_or_default(),
            person: var(env, "HOME").map(PathBuf::from),
        };
        Ok(Some((
            past,
            Telling::File(Box::new(Conversation::open(&path, paths)?)),
        )))
    }

    fn restore(&self, saved: Value) -> serde_json::Result<Box<dyn Protocol>> {
        Ok(Box::new(serde_json::from_value::<Wire>(saved)?))
    }

    fn sign_in(&self) -> Option<Vec<&'static str>> {
        Some(vec!["auth", "login"])
    }

    fn outside(&self, program: &Program) -> Option<PathBuf> {
        // The last two are only for a program that talks to it.
        let once = ["-p", "--print", "--input-format", "--output-format"];
        let mut args = program.args().iter();
        if program.name() != "claude" || !args.any(|word| once.contains(&&**word)) {
            return None;
        }
        let home = program.var("CLAUDE_CONFIG_DIR");
        home.or_else(|| Some(program.var("HOME")?.join(".claude")))
    }

    fn session_of(&self, program: &Program, homes: &[PathBuf]) -> Option<PathBuf> {
        let home = system::real(&self.outside(program)?).ok()?;
        let home = homes
            .iter()
            .find(|h| system::real(h).is_ok_and(|h| h == home));
        past::open(home?, program.pid)
    }

    fn reader(&self, paths: Paths) -> Option<Box<dyn Reader>> {
        Some(Box::new(Transcript::new(paths)))
    }

    fn read_on(&self, saved: Value) -> Option<Box<dyn Reader>> {
        let reader: Transcript = serde_json::from_value(saved).ok()?;
        Some(Box::new(reader))
    }

    fn session(&self, spec: Spec) -> Result<Session, Failure> {
        let person = var(&spec.env, "HOME").map(Path::new);
        let first = [".local/bin/claude"];
        let program = find_program("claude", "BATTLECRUISER_CLAUDE", &first, &spec.env)?;
        let default = person.is_some_and(|p| spec.home == p.join(".claude"));
        let settings = settings(&spec.home);
        let mut protocol = Wire::new(
            Paths {
                cwd: spec.cwd.clone(),
                person: person.map(Path::to_owned),
            },
            Tasks::new(&spec.env),
            sign_in(
                "CLAUDE_CONFIG_DIR",
                (!default).then_some(spec.home.as_path()),
                person,
                "claude auth login",
            ),
            settings.efforts(),
            settings.custom_models(),
        );
        protocol.chosen.clone_from(&spec.mode);

        let mut args: Vec<OsString> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-mode",
            spec.mode.as_deref().unwrap_or(FULL),
            "--permission-prompt-tool",
            "stdio",
            "--disallowedTools",
            "EnterPlanMode,ExitPlanMode",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        choices(&mut args, &spec);
        if let Some(id) = spec.resume {
            let source = spec
                .copy_of
                .filter(|source| *source == id || !past::whole(&spec.home, &id, source));
            let copy = source.is_some();
            let target = source.unwrap_or(id);
            let resume = past::relocated_file(&spec.home, &spec.cwd, &target)
                .map(PathBuf::into_os_string)
                .unwrap_or_else(|| target.into());
            args.extend(["--resume".into(), resume, "--allow-account-switch".into()]);
            if copy {
                args.push("--fork-session".into());
            }
        }

        let mut env = environment(spec.env, (!default).then_some(spec.home), true);
        env.extend([
            // Without it nothing comes of what subagents say, or of those that a subagent started.
            ("CLAUDE_CODE_FORWARD_SUBAGENT_TEXT".into(), "1".into()),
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

    fn brief(&self, spec: BriefSpec) -> Result<Option<Session>, Failure> {
        let person = var(&spec.env, "HOME").map(Path::new);
        let first = [".local/bin/claude"];
        let program = find_program("claude", "BATTLECRUISER_CLAUDE", &first, &spec.env)?;
        let default = person.is_some_and(|p| spec.home == p.join(".claude"));
        let protocol = Wire::new(
            Paths {
                cwd: spec.cwd.clone(),
                person: person.map(Path::to_owned),
            },
            Tasks::new(&spec.env),
            sign_in(
                "CLAUDE_CONFIG_DIR",
                (!default).then_some(spec.home.as_path()),
                person,
                "claude auth login",
            ),
            HashMap::new(),
            vec![],
        );
        let args: Vec<OsString> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            "--model",
            "haiku",
            "--settings",
            r#"{"ultracode":false}"#,
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        let env = environment(spec.env, (!default).then_some(spec.home), true);
        Ok(Some(Session {
            launch: Launch {
                program,
                args,
                cwd: spec.cwd,
                env,
            },
            protocol: Box::new(protocol),
        }))
    }
    fn commands(&self, spec: BriefSpec) -> Result<Option<Question>, Failure> {
        let person = var(&spec.env, "HOME").map(PathBuf::from);
        let used = commands::used(&spec.home, person.as_deref());
        let Some(mut session) = self.brief(spec)? else {
            return Ok(None);
        };
        // No hook and no server of the person's runs for this.
        session.launch.args = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            "--settings",
            r#"{"disableAllHooks":true}"#,
        ]
        .map(Into::into)
        .into();
        let mut cx = Cx::default();
        session.protocol.open(&mut cx);
        Ok(cx.lines.pop().map(|ask| Question {
            launch: session.launch,
            ask,
            answer: Box::new(move |line| commands::read(line, &used, commands::now())),
        }))
    }
}

/// The variables can hold tokens.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    model: Value,
    effort_level: Value,
    model_settings: Value,
    env: Value,
}

fn settings(home: &Path) -> Settings {
    let path = home.join("settings.json");
    let bytes = path.is_file().then(|| fs::read(path).ok()).flatten();
    bytes
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl Settings {
    fn efforts(&self) -> HashMap<String, String> {
        let models = self.model_settings.as_object().into_iter().flatten();
        let efforts = models.filter_map(|(model, settings)| {
            let effort = nonempty(&settings["effortLevel"])?;
            Some((model.clone(), effort.to_owned()))
        });
        efforts.collect()
    }

    /// Configured models for a custom non-Anthropic endpoint (`ANTHROPIC_BASE_URL`), default first.
    fn custom_models(&self) -> Vec<String> {
        if nonempty(&self.env["ANTHROPIC_BASE_URL"]).is_none() {
            return vec![];
        }
        let mut out = Vec::new();
        for key in [
            "ANTHROPIC_MODEL",
            "ANTHROPIC_DEFAULT_OPUS_MODEL",
            "ANTHROPIC_DEFAULT_SONNET_MODEL",
            "CLAUDE_CODE_SUBAGENT_MODEL",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL",
            "ANTHROPIC_SMALL_FAST_MODEL",
        ] {
            let Some(id) = nonempty(&self.env[key]) else {
                continue;
            };
            if !out.iter().any(|existing| existing == id) {
                out.push(id.to_owned());
            }
        }
        out
    }
}

fn account(home: PathBuf, name: String) -> Option<(bool, Found)> {
    let credentials = home.join(".credentials.json").is_file();
    if !credentials && !home.join("settings.json").is_file() {
        return None;
    }
    Some((credentials, Found { name, home }))
}

fn environment(env: bc_engine::Env, home: Option<PathBuf>, native: bool) -> bc_engine::Env {
    let mut env = clean(
        env,
        &[
            "CLAUDE",
            "ANTHROPIC",
            "DISABLE_UPDATES",
            "DISABLE_INSTALLATION_CHECKS",
        ],
    );
    if let Some(home) = home {
        env.push(("CLAUDE_CONFIG_DIR".into(), home.into_os_string()));
    }
    if native {
        env.push(("CLAUDE_CODE_ENTRYPOINT".into(), "battlecruiser".into()));
    }
    env.extend([
        ("DISABLE_UPDATES".into(), "1".into()),
        ("DISABLE_INSTALLATION_CHECKS".into(), "1".into()),
        ("CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG".into(), "1".into()),
    ]);
    env
}

fn choices(args: &mut Vec<OsString>, spec: &Spec) {
    for (flag, value) in [("--model", &spec.model), ("--effort", &spec.effort)] {
        if let Some(value) = value {
            args.extend([flag.into(), value.into()]);
        }
    }
    // Said also when it is off, because the account can have it on.
    let ultracode = format!(r#"{{"ultracode":{}}}"#, spec.ultracode);
    args.extend(["--settings".into(), ultracode.into()]);
}

impl Claude {
    pub fn interactive(spec: Spec) -> Result<(Launch, crate::Journal), String> {
        Self::interactive_in(spec, &[])
    }

    pub fn interactive_in(
        spec: Spec,
        homes: &[PathBuf],
    ) -> Result<(Launch, crate::Journal), String> {
        let program = find_program(
            "claude",
            "BATTLECRUISER_CLAUDE",
            &[".local/bin/claude"],
            &spec.env,
        )
        .map_err(|_| "Claude Code was not found. Check the executable for this account.")?;
        if !spec.home.is_absolute() || !spec.home.is_dir() {
            return Err("The Claude account folder is unavailable.".into());
        }
        let mode = spec.mode.as_deref().unwrap_or(FULL);
        if (mode != FULL && !Claude.modes().iter().any(|choice| choice.id == mode))
            || [&spec.model, &spec.effort]
                .into_iter()
                .flatten()
                .any(|value| value.is_empty() || value.starts_with('-') || value.contains('\0'))
        {
            return Err(
                "Choose a valid Claude model, effort and permission mode in Native first.".into(),
            );
        }
        let mode = if mode == "default" { "manual" } else { mode };
        let mut args: Vec<OsString> = vec!["--permission-mode".into(), mode.into()];
        choices(&mut args, &spec);
        let (journal, target) = crate::Journal::prepare(&spec, homes)?;
        crate::trust::accept(&spec);
        if spec.resume.is_some() {
            args.extend(["--resume".into(), target]);
        } else {
            args.extend(["--session-id".into(), target]);
        }
        let default =
            var(&spec.env, "HOME").is_some_and(|p| spec.home == Path::new(p).join(".claude"));
        let mut env = environment(spec.env, (!default).then_some(spec.home), false);
        env.push(("CLAUDE_CODE_NO_FLICKER".into(), "1".into()));
        Ok((
            Launch {
                program,
                args,
                cwd: spec.cwd,
                env,
            },
            journal,
        ))
    }
}
