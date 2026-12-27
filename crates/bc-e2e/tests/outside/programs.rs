//! Which programs are an agent at work, and where that writes.

use super::*;
use bc_engine::{Engine, Program};
use bc_engine_codex::Codex;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};

struct Runs(Child);

impl Runs {
    fn new(home: &Home, name: &str, args: &str, env: &[(&str, &str)]) -> Self {
        install(home, name, "#!/bin/sh\nread end\n");
        let mut program = Command::new(home.path(&format!("project/{name}")));
        program
            .env_clear()
            .envs(env.iter().copied())
            .env("HOME", home.root.path());
        program.args(args.split(' ')).stdin(Stdio::piped());
        // What another test started meanwhile can have it open for writing for a moment.
        Self(until(WAIT, || program.spawn().ok()))
    }

    fn program(&self) -> Program {
        let named = |program: &Program| program.is_script();
        until(WAIT, || Program::running(self.0.id() as i32).filter(named))
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn an_agent_is_at_work_when_a_command_gave_it_something_to_do() {
    let home = Home::new("");
    let engines = bc_engine_acp::engines().into_iter();
    let engines = engines.chain([
        Box::new(Codex) as Box<dyn Engine>,
        Box::new(bc_engine_claude::Claude),
    ]);
    let engines: Vec<_> = engines.collect();
    for (name, args, at) in [
        ("codex", "-m x exec hello", Some(".codex")),
        ("codex", "review --uncommitted", Some(".codex")),
        ("codex", "app-server -c exec=1", None),
        ("codex", "-- exec", None),
        ("claude", "-p hello", Some(".claude")),
        ("claude", "--resume x --print hello", Some(".claude")),
        ("claude", "mcp list", None),
        ("kimi", "--prompt=hello", Some(".kimi-code")),
        ("kimi", "acp", None),
        ("grok", "--single hello", Some(".grok")),
        ("agy", "--print hello", Some(".gemini/antigravity-cli")),
        ("gemini", "-p hello", Some(".gemini")),
        ("opencode", "run hello", Some(".local/share/opencode")),
        ("opencode", "serve", None),
        ("muse", "exec hello", Some(".config/muse")),
        (
            "muse-bin-1.5.5-R11585.1",
            "exec hello",
            Some(".config/muse"),
        ),
        ("muse-bin-1.5.5-R11585.1", "acp", None),
        ("other", "-p exec run", None),
    ] {
        let runs = Runs::new(&home, name, args, &[]);
        let program = runs.program();
        let homes: Vec<_> = engines.iter().filter_map(|e| e.outside(&program)).collect();
        let at: Vec<_> = at.iter().map(|at| home.path(at)).collect();
        assert_eq!(homes, at, "{name} {args}");
    }
}

#[test]
fn an_agent_that_took_another_name_has_lost_its_arguments() {
    let home = Home::new("");
    let mut program = Command::new("cat");
    program.arg0("kimi-code").stdin(Stdio::piped());
    program.env("HOME", home.root.path());
    let runs = Runs(program.spawn().unwrap());
    let program = until(WAIT, || {
        Program::running(runs.0.id() as i32).filter(|program| program.name() == "kimi-code")
    });
    let engines = bc_engine_acp::engines().into_iter();
    let homes: Vec<_> = engines.filter_map(|e| e.outside(&program)).collect();
    assert_eq!(homes, [home.path(".kimi-code")]);
}

/// The plugin has a server do the work, which is not below the command.
#[test]
fn what_the_codex_plugin_asked_for_is_found_by_its_note() {
    let home = Home::new("");
    let id = "11111111-2222-7333-8444-555555555555";
    let data = home.path("data");
    let account = home.path(".codex-profiles/y");
    let env = [
        ("CLAUDE_PLUGIN_DATA", data.to_str().unwrap()),
        ("CODEX_HOME", account.to_str().unwrap()),
    ];
    let runs = Runs::new(&home, "codex-companion.mjs", "task --write hello", &env);
    let program = runs.program();
    assert_eq!(Codex.outside(&program).as_ref(), Some(&account));
    let homes = [home.path(".codex-profiles/x"), account.clone()];
    let session = || Codex.session_of(&program, &homes);
    assert_eq!(session(), None);

    let jobs = data.join("state/demo-0123/jobs");
    fs::create_dir_all(&jobs).unwrap();
    fs::write(jobs.join("other.json"), r#"{"pid":1,"threadId":"other"}"#).unwrap();
    fs::write(jobs.join("broken.json"), "{").unwrap();
    let note = format!(
        r#"{{"pid":{},"threadId":"{id}","status":"running"}}"#,
        program.pid
    );
    fs::write(jobs.join("task.json"), note).unwrap();
    let day = account.join("sessions/2026/12/27");
    fs::create_dir_all(&day).unwrap();
    assert_eq!(session(), None);
    let file = day.join(format!("rollout-2026-12-27T10-00-00-{id}.jsonl"));
    fs::write(&file, "").unwrap();
    assert_eq!(session(), Some(file));
    assert_eq!(Codex.session_of(&program, &homes[..1]), None, "not in use");
    drop(runs);

    let runs = Runs::new(&home, "codex-companion.mjs", "status", &env);
    assert_eq!(Codex.outside(&runs.program()), None);
}
