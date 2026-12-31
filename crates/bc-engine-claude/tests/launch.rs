#![cfg(test)]

use bc_engine::{Cx, Engine, Event, Spec};
use bc_engine_claude::Claude;
use bc_proto::{Failure, Outcome};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

#[test]
fn discovery_leaves_the_settings_file_unread() {
    let person = tempfile::tempdir().unwrap();
    let home = person.path().join(".claude");
    fs::create_dir(&home).unwrap();
    fs::write(home.join(".credentials.json"), "{}").unwrap();
    let path = home.join("settings.json");
    fs::write(&path, r#"{"model":"one"}"#).unwrap();
    let file = fs::File::open(&path).unwrap();
    let before = std::time::SystemTime::UNIX_EPOCH;
    file.set_times(fs::FileTimes::new().set_accessed(before))
        .unwrap();
    let found = Claude.accounts(person.path());
    assert_eq!(found.len(), 1);
    assert_eq!(file.metadata().unwrap().accessed().unwrap(), before);
    assert_eq!(Claude.settings(&found[0].home).0.as_deref(), Some("one"));
}

#[test]
fn discovery_includes_links_and_unreadable_settings_in_account_order() {
    let home = tempfile::tempdir().unwrap();
    let person = home.path();
    let profiles = person.join(".claude-profiles");
    assert!(Claude.accounts(person).is_empty());
    for name in ["z", "b", "no-files", "x", "a", "c"] {
        fs::create_dir_all(profiles.join(name)).unwrap();
    }
    fs::write(profiles.join("z/.credentials.json"), "").unwrap();
    fs::write(profiles.join("x/.credentials.json"), "").unwrap();
    fs::write(profiles.join("x/settings.json"), "{").unwrap();
    fs::write(
        profiles.join("a/settings.json"),
        r#"{"model":"haiku","effortLevel":"high","env":{"other":"ignored"}}"#,
    )
    .unwrap();
    fs::write(
        profiles.join("b/settings.json"),
        r#"{"model":4,"effortLevel":"low"}"#,
    )
    .unwrap();
    fs::write(profiles.join("c/settings.json"), [0xff]).unwrap();
    symlink(profiles.join("z"), profiles.join("linked")).unwrap();
    symlink("gone", profiles.join("broken")).unwrap();
    let default = person.join(".claude");
    fs::create_dir(&default).unwrap();
    fs::write(default.join("settings.json"), "{}").unwrap();
    let accounts = Claude.accounts(person);
    assert_eq!(
        accounts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
        ["linked", "x", "z", "a", "b", "c", "default"]
    );
    assert_eq!(accounts[0].home, profiles.join("linked"));
    assert_eq!(accounts[6].home, default);
    for i in [0, 1, 2, 5, 6] {
        assert_eq!(Claude.settings(&accounts[i].home), (None, None));
    }
    assert_eq!(
        Claude.settings(&accounts[3].home),
        (Some("haiku".into()), Some("high".into()))
    );
    assert_eq!(
        Claude.settings(&accounts[4].home),
        (None, Some("low".into()))
    );
    let models = Claude.models(&accounts[0].home);
    assert_eq!(
        models
            .iter()
            .map(|m| (&*m.id, &*m.name))
            .collect::<Vec<_>>(),
        [
            ("opus", "Opus"),
            ("fable", "Fable"),
            ("sonnet", "Sonnet"),
            ("haiku", "Haiku")
        ]
    );
    assert!(
        models
            .iter()
            .all(|m| m.ultracode && m.efforts == ["low", "medium", "high", "xhigh", "max"])
    );
    fs::remove_file(default.join("settings.json")).unwrap();
    assert_eq!(Claude.accounts(person).len(), 6);
    fs::write(default.join(".credentials.json"), "").unwrap();
    assert_eq!(Claude.accounts(person).len(), 7);
}

fn spec(person: &Path) -> Spec {
    Spec {
        mode: None,
        home: person.join(".claude-profiles/work"),
        cwd: person.join("repo"),
        env: vec![
            ("HOME".into(), person.into()),
            (
                "PATH".into(),
                std::env::join_paths(["bad", "first", "second"].map(|p| person.join(p))).unwrap(),
            ),
        ],
        resume: None,
        copy_of: None,
        model: None,
        effort: None,
        first_model: None,
        ultracode: false,
        own_effort: None,
    }
}

fn executable(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, []).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn executable_order_and_missing_path() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let local = person.join(".local/bin/claude");
    let first = person.join("first/claude");
    let second = person.join("second/claude");
    fs::create_dir_all(person.join("bad/claude")).unwrap();
    fs::create_dir_all(person.join("first")).unwrap();
    fs::write(&first, []).unwrap();
    assert_eq!(
        Claude.session(spec(person)).err(),
        Some(Failure::NoProgram {
            path: local.display().to_string()
        })
    );
    executable(&second);
    assert_eq!(Claude.session(spec(person)).unwrap().launch.program, second);
    executable(&first);
    assert_eq!(Claude.session(spec(person)).unwrap().launch.program, first);
    executable(&local);
    let mut s = spec(person);
    s.env.push(("BATTLECRUISER_CLAUDE".into(), "".into()));
    assert_eq!(Claude.session(s).unwrap().launch.program, local);
    let mut s = spec(person);
    s.env
        .push(("BATTLECRUISER_CLAUDE".into(), second.clone().into()));
    assert_eq!(Claude.session(s).unwrap().launch.program, second);
}

#[test]
fn new_resume_and_switch_with_clean_environment() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    let base = "-p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --permission-mode bypassPermissions --permission-prompt-tool stdio --disallowedTools EnterPlanMode,ExitPlanMode";
    for (account, resume, options) in [
        ("default", None, " --settings {\"ultracode\":false}"),
        ("work", None, " --settings {\"ultracode\":false}"),
        (
            "work",
            Some("abc"),
            " --settings {\"ultracode\":false} --resume abc --allow-account-switch",
        ),
        (
            "other",
            Some("abc"),
            " --model opus --effort max --settings {\"ultracode\":true} --resume abc --allow-account-switch",
        ),
    ] {
        let mut s = spec(person);
        s.home = if account == "default" {
            person.join(".claude")
        } else {
            person.join(".claude-profiles").join(account)
        };
        s.resume = resume.map(str::to_owned);
        if account == "other" {
            s.model = Some("opus".into());
            s.effort = Some("max".into());
            s.ultracode = true;
        }
        s.env.push(("DEBUGGER".into(), "keep".into()));
        let mut expected = s.env.clone();
        for key in [
            "CLAUDECODE",
            "CLAUDE_CODE_EFFORT_LEVEL",
            "CLAUDE_CONFIG_DIR",
            "ANTHROPIC_API_KEY",
            "BATTLECRUISER_HOME",
            "CODEX_COMPANION_ID",
            "AI_AGENT",
            "NODE_OPTIONS",
            "DEBUG",
            "ELECTRON_RUN_AS_NODE",
            "DISABLE_INSTALLATION_CHECKS",
            "DISABLE_UPDATES",
        ] {
            s.env.push((key.into(), "remove".into()));
        }
        if account != "default" {
            expected.push(("CLAUDE_CONFIG_DIR".into(), s.home.clone().into_os_string()));
        }
        expected.extend([
            ("CLAUDE_CODE_ENTRYPOINT".into(), "battlecruiser".into()),
            ("DISABLE_UPDATES".into(), "1".into()),
            ("DISABLE_INSTALLATION_CHECKS".into(), "1".into()),
            ("CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG".into(), "1".into()),
            ("CLAUDE_CODE_FORWARD_SUBAGENT_TEXT".into(), "1".into()),
        ]);
        let launch = Claude.session(s).unwrap().launch;
        assert_eq!(
            launch.args,
            format!("{base}{options}")
                .split_whitespace()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
        assert_eq!(launch.cwd, person.join("repo"));
        assert_eq!(launch.env, expected);
    }
}

#[test]
fn the_account_names_its_model_and_an_effort_for_each() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    let spec = spec(person);
    fs::create_dir_all(&spec.home).unwrap();
    let write = |settings: Value| {
        fs::write(spec.home.join("settings.json"), settings.to_string()).unwrap();
    };
    write(json!({"model":"opus","env":{"ANTHROPIC_MODEL":"other-1","TOKEN":"secret"}}));
    assert_eq!(Claude.settings(&spec.home).0.as_deref(), Some("other-1"));
    for env in [json!({"ANTHROPIC_MODEL":""}), json!({}), json!(4)] {
        write(json!({"model":"opus","env":env}));
        assert_eq!(Claude.settings(&spec.home).0.as_deref(), Some("opus"));
    }

    write(json!({"effortLevel":"xhigh","modelSettings":{
        "model-b":{"effortLevel":"low"}, "model-a":{"effortLevel":7}, "model-c":3
    }}));
    let mut wire = Claude.session(spec).unwrap().protocol;
    let mut cx = Cx::default();
    let entry = |id: &str, resolved: &str, efforts: &[&str]| json!({"value":id,"displayName":id,"resolvedModel":resolved,"supportedEffortLevels":efforts});
    let models = json!([
        entry("default", "model-b", &[]),
        entry("a", "model-a", &["low", "xhigh"]),
        entry("b", "model-b", &["low", "high"]),
        entry("c", "model-c", &[]),
    ]);
    let answer = json!({"type":"control_response","response":{
        "subtype":"success","request_id":"1","response":{"models":models}
    }});
    wire.open(&mut cx);
    wire.line(answer.to_string().as_bytes(), &mut cx);
    let [Event::Models(models)] = &cx.events[..] else {
        panic!("{:?}", cx.events)
    };
    let models: Vec<_> = (models.iter())
        .map(|m| (&*m.id, m.effort.as_deref(), m.ultracode))
        .collect();
    // The one that is the default comes first.
    let expected = [
        ("b", Some("low"), false),
        ("a", None, true),
        ("c", None, false),
    ];
    assert_eq!(models, expected);
}

#[test]
fn login_command_quotes_the_account_and_keeps_tilde_expansion() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    for (home, prefix) in [
        (person.join("a b/c's"), "CLAUDE_CONFIG_DIR=~/'a b/c'\\''s'"),
        (person.join(".claude"), "env -u CLAUDE_CONFIG_DIR"),
        (
            "/not home/$name".into(),
            "CLAUDE_CONFIG_DIR='/not home/$name'",
        ),
    ] {
        let mut spec = spec(person);
        spec.home = home;
        let mut wire = Claude.session(spec).unwrap().protocol;
        let mut cx = Cx::default();
        wire.line(
            br#"{"type":"result","subtype":"success","is_error":true,"api_error_status":401}"#,
            &mut cx,
        );
        assert_eq!(
            cx.events,
            [bc_engine::Event::TurnEnded(Outcome::Failed(
                Failure::SignedOut {
                    command: format!("{prefix} claude auth login")
                }
            ))]
        );
    }
}

#[test]
fn a_past_session_goes_on_in_a_copy_until_the_copy_is_whole() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    let projects = person.join(".claude-profiles/work/projects/-repo");
    fs::create_dir_all(&projects).unwrap();
    let row = |id: &str| format!(r#"{{"type":"user","uuid":"{id}","message":{{"content":"x"}}}}"#);
    let file = |name: &str, lines: &[String]| {
        fs::write(projects.join(format!("{name}.jsonl")), lines.join("\n")).unwrap();
    };
    let resumed = |resume: &str| {
        let mut spec = spec(person);
        spec.resume = Some(resume.into());
        spec.copy_of = Some("old".into());
        let args = Claude.session(spec).unwrap().launch.args;
        let at = args.iter().position(|a| a == "--resume").unwrap();
        let args: Vec<_> = args[at..].iter().map(|a| a.to_str().unwrap()).collect();
        args.join(" ")
    };
    let copies = "--resume old --allow-account-switch --fork-session";
    file("old", &[row("a"), row("b")]);
    assert_eq!(resumed("old"), copies);
    // Named, but not there, without the conversation, and without anything of its own.
    assert_eq!(resumed("new"), copies);
    file("new", &[r#"{"type":"mode","mode":"x"}"#.into()]);
    assert_eq!(resumed("new"), copies);
    file("new", &[row("a"), row("b")]);
    assert_eq!(resumed("new"), copies);

    file("new", &[row("a"), row("b"), row("c")]);
    let goes_on = "--resume new --allow-account-switch";
    assert_eq!(resumed("new"), goes_on);
    fs::remove_file(projects.join("old.jsonl")).unwrap();
    assert_eq!(resumed("new"), goes_on);
    assert_eq!(resumed("old"), copies);
}

#[test]
fn a_relocated_session_passes_its_original_file_to_resume() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    let id = "00000000-0000-4000-8000-000000000042";
    let old_dir = person.join(".claude-profiles/work/projects/-old-harbor");
    fs::create_dir_all(&old_dir).unwrap();
    let old_file = old_dir.join(format!("{id}.jsonl"));
    fs::write(
        &old_file,
        r#"{"type":"user","uuid":"u1","message":{"content":"hi"}}"#,
    )
    .unwrap();

    // Continuing from a renamed cwd passes the full .jsonl path so Claude finds it.
    let mut s = spec(person);
    s.cwd = person.join("lighthouse");
    s.resume = Some(id.into());
    s.copy_of = Some(id.into());
    let args = Claude.session(s).unwrap().launch.args;
    let at = args.iter().position(|a| a == "--resume").unwrap();
    assert_eq!(args[at + 1], old_file.as_os_str());
    assert!(args.iter().any(|a| a == "--fork-session"));

    // Once a file exists under the current cwd's project folder, plain UUID is passed.
    let encoded: String = person
        .join("lighthouse")
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let new_dir = person.join(".claude-profiles/work/projects").join(encoded);
    fs::create_dir_all(&new_dir).unwrap();
    fs::write(
        new_dir.join(format!("{id}.jsonl")),
        r#"{"type":"user","uuid":"u1","message":{"content":"hi"}}"#,
    )
    .unwrap();
    let mut s2 = spec(person);
    s2.cwd = person.join("lighthouse");
    s2.resume = Some(id.into());
    let args = Claude.session(s2).unwrap().launch.args;
    let at = args.iter().position(|a| a == "--resume").unwrap();
    assert_eq!(args[at + 1], id);
}

#[test]
fn a_thread_starts_in_the_mode_that_was_chosen() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    let chosen = Claude.modes().into_iter().map(|mode| Some(mode.id));
    for mode in chosen.chain([None]) {
        let mut s = spec(person);
        s.mode.clone_from(&mode);
        let args = Claude.session(s).unwrap().launch.args;
        let at = args.iter().position(|a| a == "--permission-mode").unwrap();
        assert_eq!(
            args[at + 1].to_str(),
            mode.as_deref().or(Some("bypassPermissions"))
        );
    }
}

#[test]
fn a_custom_endpoint_account_lists_its_configured_models() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    executable(&person.join(".local/bin/claude"));
    let s = spec(person);
    fs::create_dir_all(&s.home).unwrap();
    let settings = json!({
        "model": "opus[1m]",
        "effortLevel": "xhigh",
        "modelSettings": {
            "k3.2-flash": { "effortLevel": "low" }
        },
        "env": {
            "ANTHROPIC_BASE_URL": "https://api.kimi.com/coding",
            "ANTHROPIC_AUTH_TOKEN": "secret-do-not-read",
            "ANTHROPIC_MODEL": "k3.1-pro",
            "ANTHROPIC_DEFAULT_OPUS_MODEL": "k3.1-pro",
            "ANTHROPIC_DEFAULT_SONNET_MODEL": "k3.1-pro",
            "ANTHROPIC_DEFAULT_HAIKU_MODEL": "k3.2-flash",
            "ANTHROPIC_SMALL_FAST_MODEL": "k3.2-flash"
        }
    });
    fs::write(s.home.join("settings.json"), settings.to_string()).unwrap();

    assert_eq!(
        Claude.settings(&s.home),
        (Some("k3.1-pro".into()), Some("xhigh".into()))
    );
    let from_disk = Claude.models(&s.home);
    assert_eq!(
        from_disk
            .iter()
            .map(|m| (&*m.id, &*m.name, m.effort.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("k3.1-pro", "k3.1-pro", None),
            ("k3.2-flash", "k3.2-flash", Some("low"))
        ]
    );

    let mut wire = Claude.session(s).unwrap().protocol;
    let mut cx = Cx::default();
    let entry = |id: &str, display: &str, resolved: &str, efforts: &[&str]| {
        json!({
            "value": id,
            "displayName": display,
            "resolvedModel": resolved,
            "supportedEffortLevels": efforts
        })
    };
    let models = json!([
        entry(
            "default",
            "Default",
            "k3.1-pro[1m]",
            &["low", "high", "max"]
        ),
        entry("opus", "k3.1-pro", "k3.1-pro", &["low", "high", "max"]),
        entry(
            "fable",
            "Fable",
            "claude-fable-5-2",
            &["low", "high", "max"]
        ),
        entry("sonnet", "k3.1-pro", "k3.1-pro", &["low", "high", "max"]),
        entry("haiku", "k3.2-flash", "k3.2-flash", &["low", "high"])
    ]);
    let answer = json!({"type":"control_response","response":{
        "subtype":"success","request_id":"1","response":{"models":models}
    }});
    wire.open(&mut cx);
    wire.line(answer.to_string().as_bytes(), &mut cx);
    let [Event::Models(live)] = &cx.events[..] else {
        panic!("{:?}", cx.events)
    };
    assert_eq!(
        live.iter()
            .map(|m| (&*m.id, &*m.name, m.efforts.clone(), m.effort.as_deref()))
            .collect::<Vec<_>>(),
        [
            (
                "k3.1-pro",
                "k3.1-pro",
                vec!["low".into(), "high".into(), "max".into()],
                None
            ),
            (
                "k3.2-flash",
                "k3.2-flash",
                vec!["low".into(), "high".into()],
                Some("low")
            ),
        ]
    );

    // An older saved Wire without `custom_models` still restores cleanly.
    let mut saved = wire.save().unwrap();
    saved["control"]
        .as_object_mut()
        .unwrap()
        .remove("custom_models");
    assert!(Claude.restore(saved).is_ok());
}

#[test]
fn interactive_resolves_the_override_before_isolating_the_account() {
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    let program = person.join("custom CLI");
    executable(&program);
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    s.home = person.join("arbitrary profile");
    fs::create_dir(&s.home).unwrap();
    s.env.extend([
        ("BATTLECRUISER_CLAUDE".into(), program.clone().into()),
        ("CLAUDE_CONFIG_DIR".into(), "other".into()),
        ("CLAUDECODE".into(), "1".into()),
        ("CLAUDE_CODE_NO_FLICKER".into(), "0".into()),
        ("ANTHROPIC_AUTH_TOKEN".into(), "private".into()),
        ("NODE_OPTIONS".into(), "discard".into()),
    ]);
    s.mode = Some("acceptEdits".into());
    s.model = Some("custom model; $HOME".into());
    s.effort = Some("high".into());
    s.ultracode = true;
    let (launch, _) = Claude::interactive(s).unwrap();
    assert_eq!(launch.program, program);
    assert_eq!(launch.cwd, person.join("repo"));
    let args = launch
        .args
        .iter()
        .map(|s| s.to_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        &args[..args.len() - 1],
        [
            "--permission-mode",
            "acceptEdits",
            "--model",
            "custom model; $HOME",
            "--effort",
            "high",
            "--settings",
            r#"{"ultracode":true}"#,
            "--session-id"
        ]
    );
    assert!(args.last().unwrap().parse::<bc_proto::RequestId>().is_ok());
    let var = |key| bc_engine::var(&launch.env, key);
    assert_eq!(
        var("CLAUDE_CONFIG_DIR"),
        Some(person.join("arbitrary profile").as_os_str())
    );
    assert_eq!(var("CLAUDE_CODE_NO_FLICKER"), Some("1".as_ref()));
    for key in [
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "ANTHROPIC_AUTH_TOKEN",
        "NODE_OPTIONS",
        "BATTLECRUISER_CLAUDE",
    ] {
        assert_eq!(var(key), None);
    }
    let mut default = spec(person);
    default.home = person.join(".claude");
    fs::create_dir(&default.home).unwrap();
    default
        .env
        .push(("CLAUDE_CONFIG_DIR".into(), "other".into()));
    let (launch, _) = Claude::interactive(default).unwrap();
    assert_eq!(bc_engine::var(&launch.env, "CLAUDE_CONFIG_DIR"), None);
    let mut missing = spec(person);
    missing
        .env
        .push(("BATTLECRUISER_CLAUDE".into(), person.join("missing").into()));
    assert!(Claude::interactive(missing).is_err());
}

#[test]
fn interactive_modes_use_the_terminal_spellings() {
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    executable(&person.join(".local/bin/claude"));
    fs::create_dir_all(spec(person).home).unwrap();
    for (stored, expected) in [
        ("default", "manual"),
        ("acceptEdits", "acceptEdits"),
        ("auto", "auto"),
        ("bypassPermissions", "bypassPermissions"),
    ] {
        let mut s = spec(person);
        s.mode = Some(stored.into());
        let (launch, _) = Claude::interactive(s).unwrap();
        assert_eq!(launch.args[0], "--permission-mode");
        assert_eq!(launch.args[1], expected);
    }
}

#[test]
fn interactive_stops_on_a_session_command_even_without_pid_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    executable(&person.join(".local/bin/claude"));
    for command in ["/clear", "/resume"] {
        let mut s = spec(person);
        let id = bc_proto::RequestId::new_v4().to_string();
        s.resume = Some(id.clone());
        let folder = s.home.join("projects").join("previous-folder");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{id}.jsonl"));
        fs::write(&path, "{}\n").unwrap();
        let (_, mut journal) = Claude::interactive(s).unwrap();
        let row = json!({
            "type":"system", "subtype":"local_command",
            "content": format!("<command-name>{command}</command-name>")
        });
        fs::write(&path, format!("{{}}\n{row}\n")).unwrap();
        assert!(
            journal
                .drain(false, |_| panic!("followed a different session"))
                .is_err()
        );
    }
}

#[test]
fn interactive_replay_keeps_tools_and_settles_only_after_text() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    let id = bc_proto::RequestId::new_v4().to_string();
    s.resume = Some(id.clone());
    let folder = s.home.join("projects").join(
        s.cwd
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>(),
    );
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{id}.jsonl"));
    let mut file = fs::File::create(&path).unwrap();
    writeln!(
        file,
        "{}",
        json!({"type":"user","message":{"content":"old"}})
    )
    .unwrap();
    let (launch, mut journal) = Claude::interactive(s).unwrap();
    assert!(!launch.args.iter().any(|a| a == "--allow-account-switch"));
    assert!(
        launch
            .args
            .windows(2)
            .any(|pair| pair[0] == "--resume" && pair[1] == id.as_str())
    );
    let mut events = vec![];
    for row in [
        json!({"type":"user","message":{"content":"new"}}),
        json!({"type":"assistant","message":{"stop_reason":"tool_use","content":[{"type":"tool_use","name":"Bash","id":"x","input":{"command":"pwd"}}]}}),
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"x","content":"here"}]}}),
        json!({"type":"assistant","apiBlockIndex":0,"message":{"id":"same","content":[{"type":"thinking","thinking":"still thinking"}],"stop_reason":"end_turn"}}),
    ] {
        writeln!(file, "{row}").unwrap();
    }
    for _ in 0..2 {
        journal.drain(false, |batch| events.extend(batch)).unwrap();
    }
    assert!(!events.iter().any(|e| matches!(e, Event::TurnEnded(_))));
    writeln!(file,"{}",json!({"type":"assistant","apiBlockIndex":1,"message":{"id":"same","content":[{"type":"text","text":"answer"}],"stop_reason":"end_turn"}})).unwrap();
    for _ in 0..2 {
        journal.drain(false, |batch| events.extend(batch)).unwrap();
    }
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::TurnStarted { .. }))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::TurnEnded(Outcome::Completed)))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                Event::Item {
                    content: bc_proto::Content::User(_),
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(events.iter().any(|e| matches!(e, Event::Item { content: bc_proto::Content::Tool(_), status: bc_proto::Status::Done, parts: Some(parts), .. } if parts.iter().any(|p| p.text.contains("here")))));
    writeln!(
        file,
        "{}",
        json!({"type":"user","sessionId":"unrelated","message":{"content":"wrong session"}})
    )
    .unwrap();
    assert!(
        journal
            .drain(false, |_| panic!("crossed sessions"))
            .is_err()
    );
}

#[test]
fn interactive_finds_shortened_paths_and_only_resumes_in_the_selected_account() {
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    for _ in 0..4 {
        s.cwd.push("a".repeat(82));
    }
    let cwd = s.cwd.clone();
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(&s.home).unwrap();
    let folder = s.home.join("projects/shortened-123");
    let (launch, mut journal) = Claude::interactive(s).unwrap();
    let id = launch.args.last().unwrap().to_str().unwrap();
    journal.drain(false, |_| panic!()).unwrap();
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(format!("{id}.jsonl"));
    let row = json!({"type":"user","sessionId":id,"message":{"content":"first"}});
    fs::write(&path, format!("{row}\n")).unwrap();
    let mut events = vec![];
    journal.drain(false, |batch| events.extend(batch)).unwrap();
    assert!(matches!(events.first(), Some(Event::Session(found)) if found == id));
    let mut s = spec(person);
    s.cwd = cwd;
    s.resume = Some(id.into());
    let (launch, mut resumed) = Claude::interactive(s).unwrap();
    assert!(
        launch
            .args
            .windows(2)
            .any(|pair| pair[0] == "--resume" && pair[1] == path)
    );
    resumed
        .drain(false, |_| panic!("replayed old content"))
        .unwrap();
    fs::write(path, format!("{row}\n{row}\n")).unwrap();
    resumed.drain(true, |batch| events.extend(batch)).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Session(_)))
            .count(),
        2
    );
}

#[test]
fn interactive_remembers_row_uuids_across_reload_and_rejects_rewinds() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    let id = bc_proto::RequestId::new_v4().to_string();
    s.resume = Some(id.clone());
    let folder = s.home.join("projects/previous");
    fs::create_dir_all(&folder).unwrap();
    let mut file = fs::File::create(folder.join(format!("{id}.jsonl"))).unwrap();
    writeln!(file, "{{}}").unwrap();
    let (_, mut journal) = Claude::interactive(s).unwrap();
    let rows = [
        json!({"type":"user","uuid":"one","message":{"content":"original"}}),
        json!({"type":"assistant","uuid":"two","apiBlockIndex":0,"message":{"id":"same","content":[{"type":"thinking","thinking":"check"}]}}),
        json!({"type":"assistant","uuid":"three","apiBlockIndex":1,"message":{"id":"same","content":[{"type":"text","text":"answer"}],"stop_reason":"end_turn"}}),
        json!({"type":"system","uuid":"four","subtype":"turn_duration"}),
    ];
    let write = |file: &mut fs::File| {
        for row in &rows {
            writeln!(file, "{row}").unwrap();
        }
    };
    write(&mut file);
    let mut events = vec![];
    journal.drain(false, |batch| events.extend(batch)).unwrap();
    assert!(events.iter().any(
        |event| matches!(event, Event::Item{content:bc_proto::Content::Text(s),..} if s=="answer")
    ));
    for _ in 0..2 {
        write(&mut file);
        journal.drain(false, |_| panic!("duplicate turn")).unwrap();
        journal = serde_json::from_value(serde_json::to_value(&journal).unwrap()).unwrap();
    }
    writeln!(file,"{}",json!({"type":"system","subtype":"local_command","content":"<command-name>/fork</command-name>"})).unwrap();
    journal.drain(false, |_| {}).unwrap();
    writeln!(
        file,
        "{}",
        json!({"type":"last-prompt","explicit":true,"leafUuid":"one"})
    )
    .unwrap();
    writeln!(
        file,
        "{}",
        json!({"type":"user","message":{"content":"new branch"}})
    )
    .unwrap();
    assert!(
        journal
            .drain(false, |batch| assert!(!batch.iter().any(|event| matches!(
                event,
                Event::Item {
                    content: bc_proto::Content::User(_),
                    ..
                }
            ))))
            .is_err()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn interactive_running_checks_only_selected_profiles_sharing_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    let mut s = spec(person);
    let id = bc_proto::RequestId::new_v4().to_string();
    s.resume = Some(id.clone());
    let other = person.join("other");
    fs::create_dir_all(s.home.join("projects")).unwrap();
    fs::create_dir_all(other.join("sessions")).unwrap();
    let pid = std::process::id();
    let start = bc_engine::system::started(pid as i32).unwrap();
    let path = other.join(format!("sessions/{pid}.json"));
    fs::write(
        &path,
        json!({"sessionId":id, "procStart":start}).to_string(),
    )
    .unwrap();
    let homes = std::slice::from_ref(&other);
    assert!(Claude::check_session(&s, homes).is_ok());
    symlink(s.home.join("projects"), other.join("projects")).unwrap();
    assert!(Claude::check_session(&s, &[]).is_ok());
    assert!(Claude::check_session(&s, homes).is_err());
    fs::write(
        &path,
        json!({"sessionId":"different", "procStart":start}).to_string(),
    )
    .unwrap();
    assert!(Claude::check_session(&s, homes).is_ok());
}

#[test]
fn interactive_exit_drains_a_large_journal_in_batches_with_bounded_uuid_history() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let person = tmp.path();
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    let id = bc_proto::RequestId::new_v4().to_string();
    s.resume = Some(id.clone());
    let folder = s.home.join("projects/previous");
    fs::create_dir_all(&folder).unwrap();
    let mut file = fs::File::create(folder.join(format!("{id}.jsonl"))).unwrap();
    writeln!(file, "{{}}").unwrap();
    let (_, mut journal) = Claude::interactive(s).unwrap();
    for n in 0..5000 {
        writeln!(
            file,
            r#"{{"type":"user","uuid":"{n}","message":{{"content":"prompt {n}"}}}}"#
        )
        .unwrap();
    }
    write!(
        file,
        r#"{{"type":"user","uuid":"4999","message":{{"content":"duplicate"}}}}"#
    )
    .unwrap();
    let mut prompts = 0;
    let mut batches = 0;
    loop {
        batches += 1;
        let more = journal
            .drain(true, |events| {
                prompts += events
                    .iter()
                    .filter(|e| {
                        matches!(
                            e,
                            Event::Item {
                                content: bc_proto::Content::User(_),
                                ..
                            }
                        )
                    })
                    .count();
            })
            .unwrap();
        if !more {
            break;
        }
    }
    assert!(batches > 1);
    assert_eq!(prompts, 5000);
    let saved = serde_json::to_value(journal).unwrap();
    assert!(saved["recent"].as_array().unwrap().len() < prompts);
}

#[test]
fn interactive_trusts_only_the_chosen_project_in_the_selected_account() {
    let dir = tempfile::tempdir().unwrap();
    let person = dir.path();
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    let config = s.home.join(".claude.json");
    let repo = person.join("project with spaces");
    fs::create_dir_all(&s.home).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    s.cwd = repo.clone();
    s.mode = Some("acceptEdits".to_owned());
    let key = repo.canonicalize().unwrap();
    let key = key.to_str().unwrap();
    let mut data = json!({"other":42,"projects":{(key):{"tools":["one"]}, "/elsewhere":{"hasTrustDialogAccepted":false}}});
    fs::write(&config, data.to_string()).unwrap();
    let (launch, _) = Claude::interactive(s).unwrap();
    assert!(
        launch
            .args
            .windows(2)
            .any(|a| a[0] == "--permission-mode" && a[1] == "acceptEdits")
    );
    data["projects"][key]["hasTrustDialogAccepted"] = true.into();
    let got: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(got, data);
    assert_eq!(config.metadata().unwrap().permissions().mode() & 0o077, 0);
    assert!(!person.join(".claude.json").exists());

    let mut s = spec(person);
    s.cwd = repo;
    s.home = person.join(".claude");
    fs::create_dir(&s.home).unwrap();
    Claude::interactive(s).unwrap();
    let got: Value =
        serde_json::from_slice(&fs::read(person.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(
        got,
        json!({"projects":{(key):{"hasTrustDialogAccepted":true}}})
    );
}

#[test]
fn a_parent_git_directory_or_a_forged_worktree_cannot_expand_trust() {
    let dir = tempfile::tempdir().unwrap();
    let person = dir.path();
    executable(&person.join(".local/bin/claude"));
    let mut s = spec(person);
    fs::create_dir_all(&s.home).unwrap();
    let config = s.home.join(".claude.json");
    let parent = person.join("projects");
    let repo = parent.join("chosen");
    s.cwd = repo.clone();
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir(parent.join(".git")).unwrap();
    let key = repo.canonicalize().unwrap();
    let expected = json!({"projects":{(key.to_str().unwrap()):{"hasTrustDialogAccepted":true}}});
    Claude::interactive(s).unwrap();
    let read = || serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(read(), expected);
    let fake = person.join("elsewhere/.git/worktrees/other");
    fs::create_dir_all(&fake).unwrap();
    fs::create_dir_all(person.join("elsewhere/.git/objects")).unwrap();
    fs::write(person.join("elsewhere/.git/HEAD"), "ref: refs/heads/master").unwrap();
    fs::write(fake.join("HEAD"), "ref: refs/heads/other").unwrap();
    fs::write(fake.join("gitdir"), "/other/.git").unwrap();
    fs::write(repo.join(".git"), format!("gitdir: {}", fake.display())).unwrap();
    let mut s = spec(person);
    s.cwd = repo.clone();
    Claude::interactive(s).unwrap();
    assert_eq!(read(), expected);

    fs::write(fake.join("gitdir"), repo.join(".git").to_str().unwrap()).unwrap();
    let mut s = spec(person);
    s.cwd = repo.join("nested/project");
    fs::create_dir_all(&s.cwd).unwrap();
    Claude::interactive(s).unwrap();
    let main = person.join("elsewhere").canonicalize().unwrap();
    assert_eq!(
        read()["projects"][main.to_str().unwrap()]["hasTrustDialogAccepted"],
        true
    );
    assert_eq!(read()["projects"].as_object().unwrap().len(), 2);
}

#[test]
fn trust_does_not_replace_an_invalid_config_a_link_or_someone_elses_lock() {
    let dir = tempfile::tempdir().unwrap();
    let person = dir.path();
    executable(&person.join(".local/bin/claude"));
    let s = spec(person);
    fs::create_dir_all(&s.home).unwrap();
    fs::create_dir_all(&s.cwd).unwrap();
    let path = s.home.join(".claude.json");
    let lock = s.home.join(".claude.json.lock");
    for broken in ["{bad", r#"{"projects":[]}"#] {
        fs::write(&path, broken).unwrap();
        Claude::interactive(spec(person)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
    }
    fs::write(&path, "{}").unwrap();
    fs::create_dir(&lock).unwrap();
    Claude::interactive(spec(person)).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
    fs::remove_dir(lock).unwrap();
    fs::rename(&path, person.join("other")).unwrap();
    symlink(person.join("other"), &path).unwrap();
    Claude::interactive(spec(person)).unwrap();
    assert!(path.is_symlink());
    assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
}
