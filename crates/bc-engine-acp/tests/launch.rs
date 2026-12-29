#![cfg(test)]

use bc_engine::{Cx, Engine, Event, Spec};
use bc_proto::{Failure, Model, Outcome};
use serde_json::json;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

fn engine(name: &str) -> Box<dyn Engine> {
    let mut engines = bc_engine_acp::engines().into_iter();
    engines.find(|engine| engine.name() == name).unwrap()
}

fn write(path: impl AsRef<Path>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn accounts(agent: &str, person: &Path) -> Vec<(String, String)> {
    let found = engine(agent).accounts(person);
    let home = |a: &bc_engine::Found| a.home.strip_prefix(person).unwrap().display().to_string();
    found.iter().map(|a| (a.name.clone(), home(a))).collect()
}

#[test]
fn an_account_is_there_when_somebody_signed_in() {
    for (agent, home, file) in [
        ("kimi", ".kimi-code", "credentials/kimi-code.json"),
        ("grok", ".grok", "auth.json"),
        (
            "antigravity",
            ".gemini/antigravity-cli",
            "antigravity-oauth-token",
        ),
        ("gemini", ".gemini", "oauth_creds.json"),
        ("opencode", ".local/share/opencode", "auth.json"),
        ("muse", ".config/muse", "auth.json"),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let home_path = temp.path().join(home);
        assert_eq!(accounts(agent, temp.path()), [], "{agent}");
        write(home_path.join("settings.json"));
        fs::create_dir_all(home_path.join(file).parent().unwrap()).unwrap();
        assert_eq!(accounts(agent, temp.path()), [], "{agent}");
        write(home_path.join(file));
        assert_eq!(engine(agent).settings(&home_path), (None, None));
        assert_eq!(
            accounts(agent, temp.path()),
            [("default".into(), home.into())],
            "{agent}"
        );
    }
}

#[test]
fn antigravity_can_keep_its_token_in_the_keyring() {
    let temp = tempfile::tempdir().unwrap();
    write(temp.path().join(".gemini/antigravity-cli/settings.json"));
    write(
        temp.path()
            .join(".config/antigravity/credential-user-scope"),
    );
    assert_eq!(accounts("antigravity", temp.path()).len(), 1);
}

#[test]
fn every_folder_of_kimi_profiles_is_an_account() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    for n in (0..300).rev() {
        write(person.join(format!(
            ".kimi-code-profiles/client-{n:03}/credentials/me.json"
        )));
    }
    write(person.join(".kimi-code-profiles/signed-out/config.toml"));
    fs::create_dir_all(person.join(".kimi-code-profiles/signed-out/credentials")).unwrap();
    write(person.join(".kimi-code-profiles/a-file"));
    write(person.join(".kimi-code/credentials/me.json"));
    let found = accounts("kimi", person);
    assert_eq!(found.len(), 301);
    let names = found.iter().map(|(name, _)| name.as_str());
    assert!(names.is_sorted_by_key(|name| (name == "default", name.to_owned())));
    assert_eq!(found[7].1, ".kimi-code-profiles/client-007");
}

fn spec(person: &Path, home: &str) -> Spec {
    Spec {
        mode: None,
        home: person.join(home),
        cwd: person.join("project"),
        resume: None,
        copy_of: None,
        model: None,
        effort: None,
        first_model: None,
        env: vec![
            ("HOME".into(), person.into()),
            ("PATH".into(), person.join("bin").into()),
            ("GITHUB_TOKEN".into(), "keep".into()),
        ],
        ultracode: false,
        own_effort: None,
    }
}

#[test]
fn arguments_and_environment_of_every_agent() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    for (agent, home, program, args, theirs, set) in [
        (
            "kimi",
            ".kimi-code",
            "bin/kimi",
            "acp",
            &["KIMI_CODE_HOME", "KIMI_API_KEY", "MOONSHOT_API_KEY"][..],
            vec![("KIMI_CODE_NO_AUTO_UPDATE", "1")],
        ),
        (
            "grok",
            ".grok",
            "bin/grok",
            "agent --always-approve stdio",
            &["XAI_API_KEY", "GROK_CODE_XAI_API_KEY", "GROK_AUTH_PATH"],
            vec![("GROK_DISABLE_AUTOUPDATER", "1")],
        ),
        (
            "antigravity",
            ".gemini/antigravity-cli",
            "bin/agy",
            "acp --dangerously-skip-permissions",
            &[
                "AGY_CLI_TOKEN",
                "ANTIGRAVITY_API_KEY",
                "GEMINI_API_KEY",
                "GOOGLE_API_KEY",
                "GOOGLE_APPLICATION_CREDENTIALS",
                "GOOGLE_CLOUD_LOCATION",
                "GOOGLE_CLOUD_PROJECT",
                "GOOGLE_GEMINI_BASE_URL",
                "GOOGLE_GENAI_USE_GCA",
                "GOOGLE_GENAI_USE_VERTEXAI",
            ],
            vec![("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
        ),
        (
            "gemini",
            ".gemini",
            "bin/gemini",
            "--acp --approval-mode yolo --skip-trust",
            &[
                "GEMINI_API_KEY",
                "GEMINI_DEFAULT_AUTH_TYPE",
                "GOOGLE_API_KEY",
                "GOOGLE_APPLICATION_CREDENTIALS",
                "GOOGLE_CLOUD_ACCESS_TOKEN",
                "GOOGLE_CLOUD_LOCATION",
                "GOOGLE_CLOUD_PROJECT",
                "GOOGLE_CLOUD_PROJECT_ID",
                "GOOGLE_GEMINI_BASE_URL",
                "GOOGLE_GENAI_USE_GCA",
                "GOOGLE_GENAI_USE_VERTEXAI",
                "GOOGLE_VERTEX_BASE_URL",
            ],
            // Without this it opens a page in the browser when nobody is signed in.
            vec![("NO_BROWSER", "true")],
        ),
        (
            "opencode",
            ".local/share/opencode",
            "bin/opencode",
            "acp",
            &[
                "OPENCODE_CONFIG",
                "OPENCODE_API_KEY",
                "ANTHROPIC_API_KEY",
                "OPENAI_API_KEY",
                "OPENROUTER_API_KEY",
                "ZHIPU_API_KEY",
                "ABLIT_KEY",
                "CLOUDFLARE_API_TOKEN",
                "COPILOT_GITHUB_TOKEN",
                "GITLAB_TOKEN",
                "GOOGLE_API_KEY",
                "HF_TOKEN",
            ],
            vec![
                (
                    "OPENCODE_CONFIG_CONTENT",
                    concat!(
                        r#"{"permission":"allow","disabled_providers":["amazon-bedrock","google-vertex","#,
                        r#""google-vertex-anthropic","azure","azure-cognitive-services"]}"#
                    ),
                ),
                ("OPENCODE_DISABLE_AUTOUPDATE", "1"),
            ],
        ),
        (
            "muse",
            ".config/muse",
            "bin/muse",
            "acp --disable-sandbox --trust-workspace",
            &["META_API_KEY", "MUSE_MODEL"],
            vec![],
        ),
    ] {
        write(person.join(program));
        // An old conversation is opened over the protocol, not with an argument.
        for resume in [None, Some("abc".to_owned())] {
            let mut spec = spec(person, home);
            spec.resume = resume;
            let mut expected = spec.env.clone();
            spec.env
                .extend(theirs.iter().map(|name| (name.into(), "remove".into())));
            spec.env
                .push(("BATTLECRUISER_HOME".into(), "remove".into()));
            expected.extend(set.iter().map(|(k, v)| (k.into(), v.into())));
            let launch = engine(agent).session(spec).unwrap().launch;
            assert_eq!(launch.program, person.join(program));
            let args: Vec<OsString> = args.split(' ').map(Into::into).collect();
            assert_eq!(launch.args, args, "{agent}");
            assert_eq!(launch.cwd, person.join("project"));
            assert_eq!(launch.env, expected, "{agent}");
        }
    }
}

/// Which of these variables OpenCode gets, with this in the file.
fn kept(names: &[&str], file: &str, settings: &str) -> Vec<String> {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path().join("me");
    write(person.join("bin/opencode"));
    write(temp.path().join(file));
    fs::write(temp.path().join(file), settings).unwrap();
    let mut spec = spec(&person, ".local/share/opencode");
    spec.cwd = temp.path().join("work/client");
    spec.env = spec.env.into_iter().take(2).collect();
    spec.env
        .extend(names.iter().map(|name| (name.into(), "x".into())));
    let env = engine("opencode").session(spec).unwrap().launch.env;
    let name = |(name, _): (OsString, _)| name.into_string().unwrap();
    let env = env.into_iter().map(name);
    env.filter(|name| names.contains(&name.as_str())).collect()
}

#[test]
fn what_a_command_of_opencode_needs_stays() {
    let own = [
        "STRIPE_API_KEY",
        "MINE_API_KEY",
        "OPENAI_API_KEY_OF_A_CLIENT",
        "MY_HF_TOKEN",
        "AWS_ACCESS_KEY_ID",
        "AWS_PROFILE",
        "AWS_REGION",
        "AZURE_RESOURCE_NAME",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "GOOGLE_CLOUD_PROJECT",
        "GOOGLE_VERTEX_PROJECT",
    ];
    assert_eq!(kept(&own, "x", ""), own);
}

#[test]
fn a_service_in_the_settings_of_opencode_gets_its_key() {
    let settings = r#"{"provider":{
        "own":{"options":{"apiKey":"{env:OPENROUTER_API_KEY}"}},
        "other":{"options":{"apiKey":"{env:HF_TOKEN}"}}
    }}"#;
    let names = ["OPENROUTER_API_KEY", "OPENAI_API_KEY", "HF_TOKEN"];
    for file in [
        "me/.config/opencode/opencode.json",
        "me/.config/opencode/opencode.jsonc",
        "work/client/opencode.json",
        "work/opencode.jsonc",
        "work/client/.opencode/opencode.json",
        "work/.opencode/opencode.jsonc",
    ] {
        let left = kept(&names, file, settings);
        assert_eq!(left, ["OPENROUTER_API_KEY", "HF_TOKEN"], "{file}");
    }
    assert_eq!(kept(&names, "work/client/notes.txt", settings), [""; 0]);
    // Only where it is the whole name.
    let longer = r#"{"apiKey":"{env:MY_HF_TOKEN}{env:HF_TOKEN_OF_MINE}"}"#;
    assert_eq!(kept(&names, "work/opencode.json", longer), [""; 0]);
}

#[test]
fn any_file_can_have_the_name_of_the_settings_of_opencode() {
    let key = "{env:HF_TOKEN}";
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path().join("me");
    write(person.join("bin/opencode"));
    let settings = |project: &str| {
        let folder = temp.path().join(project);
        fs::create_dir(&folder).unwrap();
        folder.join("opencode.json")
    };
    let kept = |project: &str| {
        let mut spec = spec(&person, ".local/share/opencode");
        spec.cwd = temp.path().join(project);
        spec.env.push(("HF_TOKEN".into(), "x".into()));
        let env = engine("opencode").session(spec).unwrap().launch.env;
        env.iter().any(|(name, _)| name == "HF_TOKEN")
    };
    let file = settings("file");
    assert!(!kept("file"));
    let long = |spaces| [" ".repeat(spaces).as_bytes(), key.as_bytes()].concat();
    for (text, reads) in [
        (long(1024 * 1024), false),
        (long(1000 * 1000), true),
        // It was not saved as UTF-8.
        ([b"{\"name\":\"Jos\xe9\"}", key.as_bytes()].concat(), true),
        (key.into(), true),
    ] {
        fs::write(&file, &text).unwrap();
        assert_eq!(kept("file"), reads, "{}", text.len());
    }
    symlink(file, settings("link")).unwrap();
    assert!(kept("link"));
    symlink("/dev/zero", settings("endless")).unwrap();
    assert!(!kept("endless"));
    let pipe = settings("pipe");
    let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());
    // A reader and a writer of a pipe wait for each other, so this one waits until the tests are over.
    std::thread::spawn(move || {
        let mut pipe = OpenOptions::new().write(true).open(pipe)?;
        pipe.write_all(key.as_bytes())
    });
    assert!(!kept("pipe"));
}

#[test]
fn a_launcher_that_updates_itself_is_passed_by() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let program = |agent: &str, home: &str| {
        let session = engine(agent).session(spec(person, home));
        session.map(|s| s.launch.program).map_err(|e| e.to_owned())
    };
    write(person.join("bin/kimi"));
    write(person.join("bin/muse"));
    write(person.join(".kimi-code/bin/kimi"));
    assert_eq!(
        program("kimi", ".kimi-code"),
        Ok(person.join(".kimi-code/bin/kimi"))
    );
    assert_eq!(program("muse", ".config/muse"), Ok(person.join("bin/muse")));
    write(person.join(".local/bin/muse-bin-1.5.5-R1"));
    fs::write(person.join(".local/bin/.muse-version"), "1.5.5-R1\n").unwrap();
    assert_eq!(
        program("muse", ".config/muse"),
        Ok(person.join(".local/bin/muse-bin-1.5.5-R1"))
    );
    assert!(matches!(
        program("grok", ".grok"),
        Err(Failure::NoProgram { .. })
    ));
}

#[test]
fn each_account_of_kimi_has_its_own_home_and_sign_in() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    write(person.join("bin/kimi"));
    for (home, set, command) in [
        (".kimi-code", false, "env -u KIMI_CODE_HOME kimi login"),
        (
            ".kimi-code-profiles/client",
            true,
            "KIMI_CODE_HOME=~/.kimi-code-profiles/client kimi login",
        ),
    ] {
        let mut session = engine("kimi").session(spec(person, home)).unwrap();
        let value = session
            .launch
            .env
            .iter()
            .find(|(name, _)| name == "KIMI_CODE_HOME")
            .map(|(_, value)| value.clone());
        assert_eq!(value, set.then(|| person.join(home).into()));
        let mut cx = Cx::default();
        session.protocol.open(&mut cx);
        let answer = br#"{"id":1,"error":{"code":-32000,"message":"Authentication required"}}"#;
        session.protocol.line(answer, &mut cx);
        assert_eq!(
            cx.events,
            [Event::TurnEnded(Outcome::Failed(Failure::SignedOut {
                command: command.into()
            }))]
        );
    }
}

#[test]
fn the_agents_that_open_a_page_can_sign_in_without_a_terminal() {
    let all = bc_engine_acp::engines();
    let words: Vec<_> = all.iter().map(|e| (e.name(), e.sign_in())).collect();
    let login = || Some(vec!["login"]);
    assert_eq!(
        words,
        [
            ("kimi", login()),
            ("grok", login()),
            ("antigravity", login()),
            ("gemini", None),
            ("opencode", None),
            ("muse", None),
        ]
    );
}

#[test]
fn discovery_leaves_settings_and_catalogs_unread() {
    let person = tempfile::tempdir().unwrap();
    let root = person.path();
    let before = std::time::SystemTime::UNIX_EPOCH;
    let put = |rel: &str, text: &str| {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        let file = fs::File::open(&path).unwrap();
        file.set_times(fs::FileTimes::new().set_accessed(before))
            .unwrap();
        file
    };
    write(root.join(".kimi-code/credentials/me.json"));
    write(root.join(".grok/auth.json"));
    write(root.join(".config/muse/auth.json"));
    write(root.join(".gemini/oauth_creds.json"));
    write(root.join(".local/share/opencode/auth.json"));
    let files = [
        put(".kimi-code/config.toml", "default_model = \"k\"\n"),
        put(".grok/config.toml", "[models]\ndefault = \"g\"\n"),
        put(".grok/models_cache.json", r#"{"models":{}}"#),
        put(".config/muse/settings.json", r#"{"model":"m"}"#),
        put(".local/share/muse/model-catalog/a.json", r#"{"rows":[]}"#),
        put(".gemini/settings.json", r#"{"model":{"name":"gem"}}"#),
        put(".config/opencode/opencode.jsonc", r#"{"model":"oc/a"}"#),
    ];
    for agent in ["kimi", "grok", "muse", "gemini", "opencode"] {
        assert_eq!(engine(agent).accounts(root).len(), 1, "{agent}");
    }
    for file in &files {
        assert_eq!(file.metadata().unwrap().accessed().unwrap(), before);
    }
}

#[test]
fn kimi_settings_and_models_come_from_config() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let kimi = engine("kimi");
    assert_eq!(kimi.settings(home), (None, None));
    assert!(kimi.models(home).is_empty());

    let config = r#"
default_model = "kimi-code/k3.1-pro"

[thinking]
enabled = true
effort = "max"

[providers."managed:kimi-code"]
api_key = "secret-do-not-read"

[models."kimi-code/k3"]
display_name = "K3"
support_efforts = ["low", "high", "max"]
default_effort = "high"
capabilities = ["thinking"]

[models."kimi-code/k3.1-pro"]
display_name = "K3.1 Pro"
support_efforts = ["low", "high", "max"]
default_effort = "high"
capabilities = ["thinking", "always_thinking"]

[models."kimi-code/highspeed"]
display_name = "K2.7 Highspeed"
capabilities = ["thinking"]

[models."kimi-code/plain"]
model = "plain-name"
capabilities = ["tool_use"]

[models."kimi-code/limited"]
display_name = "Limited"
support_efforts = ["low", "high"]
default_effort = "high"
"#;
    fs::write(home.join("config.toml"), config).unwrap();
    assert_eq!(
        kimi.settings(home),
        (Some("kimi-code/k3.1-pro".into()), Some("max".into()))
    );
    let model = |id: &str, name: &str, efforts: &[&str], later: bool, effort: Option<&str>| Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
        efforts_later: later,
        effort: effort.map(str::to_owned),
        ultracode: false,
    };
    let expected = vec![
        model(
            "kimi-code/k3.1-pro",
            "K3.1 Pro",
            &["low", "high", "max"],
            false,
            None,
        ),
        model("kimi-code/highspeed", "K2.7 Highspeed", &[], true, None),
        model("kimi-code/k3", "K3", &["low", "high", "max"], false, None),
        model(
            "kimi-code/limited",
            "Limited",
            &["low", "high"],
            false,
            Some("high"),
        ),
        model("kimi-code/plain", "plain-name", &[], false, None),
    ];
    assert_eq!(kimi.models(home), expected);

    // Without a global thinking effort, each model keeps its own default.
    let no_global = r#"
default_model = "kimi-code/k3"

[models."kimi-code/k3"]
display_name = "K3"
support_efforts = ["low", "high", "max"]
default_effort = "high"
"#;
    fs::write(home.join("config.toml"), no_global).unwrap();
    assert_eq!(kimi.settings(home), (Some("kimi-code/k3".into()), None));
    assert_eq!(kimi.models(home)[0].effort.as_deref(), Some("high"));

    // Explicit thinking disabled reports "off".
    fs::write(
        home.join("config.toml"),
        "default_model = \"a\"\n[thinking]\nenabled = false\neffort = \"high\"\n",
    )
    .unwrap();
    assert_eq!(kimi.settings(home), (Some("a".into()), Some("off".into())));

    for broken in ["", "default_model = [", "default_model = 7\n"] {
        fs::write(home.join("config.toml"), broken).unwrap();
        assert_eq!(kimi.settings(home), (None, None), "{broken}");
        assert!(kimi.models(home).is_empty(), "{broken}");
    }
}

#[test]
fn grok_settings_and_models_come_from_config_and_cache() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let grok = engine("grok");
    assert_eq!(grok.settings(home), (None, None));
    assert!(grok.models(home).is_empty());

    fs::write(
        home.join("config.toml"),
        "[models]\ndefault = \"grok-4.7\"\ndefault_reasoning_effort = \"xhigh\"\n",
    )
    .unwrap();
    let level = |value: &str, default: bool| json!({"id":value,"value":value,"default":default});
    let cache = json!({
        "models": {
            "grok-4.6": {
                "api_key": "secret-do-not-read",
                "info": {
                    "id": "grok-4.6",
                    "name": "Grok 4.6",
                    "hidden": false,
                    "supported_in_api": true,
                    "supports_reasoning_effort": true,
                    "reasoning_effort": "high",
                    "reasoning_efforts": [level("xhigh", false), level("high", true), level("low", false)]
                }
            },
            "grok-4.7": {
                "info": {
                    "id": "grok-4.7",
                    "name": "Grok 4.7",
                    "hidden": false,
                    "supported_in_api": true,
                    "supports_reasoning_effort": true,
                    "reasoning_effort": "high",
                    "reasoning_efforts": [level("xhigh", false), level("high", true), level("medium", false), level("low", false)]
                }
            },
            "grok-4.5": {
                "info": {
                    "id": "grok-4.5",
                    "name": "Grok 4.5",
                    "hidden": false,
                    "supported_in_api": true,
                    "supports_reasoning_effort": true,
                    "reasoning_effort": "high",
                    "reasoning_efforts": [level("high", true), level("medium", false), level("low", false)]
                }
            },
            "grok-fast": {
                "info": {
                    "id": "grok-fast",
                    "name": "Grok Fast",
                    "hidden": false,
                    "supported_in_api": true,
                    "supports_reasoning_effort": false
                }
            },
            "hidden": {
                "info": { "id": "hidden", "name": "Hidden", "hidden": true, "supported_in_api": true }
            },
            "unsupported": {
                "info": { "id": "unsupported", "name": "No API", "hidden": false, "supported_in_api": false }
            }
        }
    });
    fs::write(home.join("models_cache.json"), cache.to_string()).unwrap();

    assert_eq!(
        grok.settings(home),
        (Some("grok-4.7".into()), Some("xhigh".into()))
    );
    let model = |id: &str, name: &str, efforts: &[&str], effort: Option<&str>| Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
        efforts_later: false,
        effort: effort.map(str::to_owned),
        ultracode: false,
    };
    assert_eq!(
        grok.models(home),
        vec![
            model(
                "grok-4.7",
                "Grok 4.7",
                &["xhigh", "high", "medium", "low"],
                None
            ),
            model("grok-4.6", "Grok 4.6", &["xhigh", "high", "low"], None),
            model(
                "grok-4.5",
                "Grok 4.5",
                &["high", "medium", "low"],
                Some("high")
            ),
            model("grok-fast", "Grok Fast", &[], None),
        ]
    );

    // Without a global default effort, every reasoning model keeps its own default.
    fs::remove_file(home.join("config.toml")).unwrap();
    let models = grok.models(home);
    assert_eq!(models[0].id, "grok-4.6");
    assert_eq!(models[0].effort.as_deref(), Some("high"));
    assert_eq!(models[1].effort.as_deref(), Some("high"));
    assert_eq!(models[2].effort.as_deref(), Some("high"));
    assert_eq!(models[3].effort, None);

    for broken in ["", "[]", "{\"models\":4}", "{"] {
        fs::write(home.join("models_cache.json"), broken).unwrap();
        assert!(grok.models(home).is_empty(), "{broken}");
    }
}

#[test]
fn muse_settings_and_models_come_from_config_and_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let home = person.join(".config/muse");
    let catalog = person.join(".local/share/muse/model-catalog");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&catalog).unwrap();
    write(person.join("bin/muse"));
    let muse = engine("muse");

    fs::write(
        home.join("settings.json"),
        r#"{
            "provider":"meta",
            "model":"muse-spark-1.3",
            "reasoning_effort":"xhigh",
            "model_reasoning_efforts":{"muse-spark-1.3":"xhigh","muse-ember-1.1":"medium"}
        }"#,
    )
    .unwrap();
    assert_eq!(
        muse.settings(&home),
        (Some("muse-spark-1.3".into()), Some("xhigh".into()))
    );

    let variants = json!([
        {"tier":"minimal"},
        {"tier":"low"},
        {"tier":"medium"},
        {"tier":"high"},
        {"tier":"xhigh"},
        {"tier":"max"}
    ]);
    fs::write(
        catalog.join("other.json"),
        json!({
            "provider_id": "other",
            "rows": [{"model_id":"other-1","display_label":"Other","visibility":"visible"}]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        catalog.join("meta.json"),
        json!({
            "provider_id": "meta",
            "rows": [
                {"model_id":"muse-image-2.0","display_label":"Muse Image","visibility":"hidden"},
                {"model_id":"muse-wonder-1.0","display_label":"muse-wonder-1.0","visibility":"visible","is_default":true,"display_order":2,"reasoning_effort_variants":variants},
                {"model_id":"muse-ember-1.1","display_label":"Muse Ember 1.1","visibility":"visible","display_order":1,"reasoning_effort_variants":variants},
                {"model_id":"muse-spark-1.3","display_label":"muse-spark-1.3","visibility":"visible","is_current":true,"reasoning_effort_variants":variants}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let tiers: Vec<String> = ["minimal", "low", "medium", "high", "xhigh", "max"]
        .into_iter()
        .map(String::from)
        .collect();
    let names: Vec<_> = muse
        .models(&home)
        .into_iter()
        .map(|m| (m.id, m.name, m.efforts, m.efforts_later, m.effort))
        .collect();
    assert_eq!(
        names,
        vec![
            (
                "muse-spark-1.3".into(),
                "muse-spark-1.3".into(),
                tiers.clone(),
                false,
                None
            ),
            (
                "muse-ember-1.1".into(),
                "Muse Ember 1.1".into(),
                tiers.clone(),
                false,
                Some("medium".into())
            ),
            (
                "muse-wonder-1.0".into(),
                "muse-wonder-1.0".into(),
                tiers.clone(),
                false,
                None
            ),
        ]
    );

    // Passing an effort to Muse adds `-c` overrides and preserves catalog efforts on session/new.
    let mut s = spec(person, ".config/muse");
    s.effort = Some("high".into());
    let mut session = muse.session(s).unwrap();
    let args: Vec<_> = session
        .launch
        .args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        [
            "acp",
            "--disable-sandbox",
            "--trust-workspace",
            "-c",
            "reasoning_effort=\"high\"",
            "-c",
            "model_reasoning_efforts={}",
        ]
    );
    let mut cx = Cx::default();
    session.protocol.open(&mut cx);
    session.protocol.line(
        br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}"#,
        &mut cx,
    );
    let opened = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": {
            "sessionId": "s",
            "configOptions": [{
                "id": "model",
                "category": "model",
                "currentValue": "muse-spark-1.3",
                "options": [
                    {"value": "muse-spark-1.3", "name": "muse-spark-1.3"},
                    {"value": "muse-ember-1.1", "name": "Muse Ember 1.1"}
                ]
            }]
        }
    });
    cx.events.clear();
    session
        .protocol
        .line(opened.to_string().as_bytes(), &mut cx);
    assert_eq!(
        cx.events,
        [Event::Models(vec![
            Model {
                id: "muse-spark-1.3".into(),
                name: "muse-spark-1.3".into(),
                efforts: tiers.clone(),
                efforts_later: false,
                effort: None,
                ultracode: false,
            },
            Model {
                id: "muse-ember-1.1".into(),
                name: "Muse Ember 1.1".into(),
                efforts: tiers,
                efforts_later: false,
                effort: Some("medium".into()),
                ultracode: false,
            },
        ])]
    );
    assert!(
        cx.lines
            .iter()
            .all(|line| !line.contains("session/set_config_option"))
    );
}

#[test]
fn gemini_opencode_and_antigravity_settings_on_disk() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();

    let gemini_home = person.join(".gemini");
    fs::create_dir_all(&gemini_home).unwrap();
    fs::write(
        gemini_home.join("settings.json"),
        r#"{"model":{"name":"gemini-3.1-pro-preview"}}"#,
    )
    .unwrap();
    assert_eq!(
        engine("gemini").settings(&gemini_home),
        (Some("gemini-3.1-pro-preview".into()), None)
    );
    fs::write(
        gemini_home.join("settings.json"),
        r#"{"model":"gemini-2.5-pro"}"#,
    )
    .unwrap();
    assert_eq!(
        engine("gemini").settings(&gemini_home),
        (Some("gemini-2.5-pro".into()), None)
    );

    let oc_home = person.join(".local/share/opencode");
    let oc_cfg = person.join(".config/opencode");
    fs::create_dir_all(&oc_home).unwrap();
    fs::create_dir_all(&oc_cfg).unwrap();
    fs::write(oc_cfg.join("opencode.json"), r#"{"model":"a/from-json"}"#).unwrap();
    assert_eq!(
        engine("opencode").settings(&oc_home),
        (Some("a/from-json".into()), None)
    );
    fs::write(
        oc_cfg.join("opencode.jsonc"),
        r#"{
            "$schema": "https://opencode.ai/config.json",
            // comment with "quotes" and https://example.com
            "model": "opencode-go/deepseek-v4-pro",
            "agent": { "build": { "variant": "high" } },
            /* block comment */
            "note": "keep /* not a comment */ and // too \"escaped\"",
        }"#,
    )
    .unwrap();
    assert_eq!(
        engine("opencode").settings(&oc_home),
        (
            Some("opencode-go/deepseek-v4-pro".into()),
            Some("high".into())
        )
    );

    // Antigravity stores a display label in settings.json that does not match ACP model ids.
    let agy_home = person.join(".gemini/antigravity-cli");
    fs::create_dir_all(&agy_home).unwrap();
    fs::write(
        agy_home.join("settings.json"),
        r#"{"model":"Gemini 4 Neon (XHigh)"}"#,
    )
    .unwrap();
    assert_eq!(engine("antigravity").settings(&agy_home), (None, None));
    assert!(engine("antigravity").models(&agy_home).is_empty());
}

#[test]
fn chosen_modes_remove_full_access_and_must_be_accepted_before_prompting() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    for agent in bc_engine_acp::engines() {
        let name = agent.name();
        let program = if name == "antigravity" { "agy" } else { name };
        write(person.join("bin").join(program));
        assert!(!agent.modes().is_empty());
        for mode in agent.modes() {
            let mut spec = spec(person, "home");
            spec.mode = Some(mode.id.clone());
            let session = agent.session(spec).unwrap();
            let args = session.launch.args;
            assert!(
                args.iter()
                    .all(|a| !a.to_string_lossy().starts_with("--") || a == "--acp"),
                "{args:?}"
            );
            if name == "opencode" {
                let (_, config) = session
                    .launch
                    .env
                    .iter()
                    .find(|(k, _)| k == "OPENCODE_CONFIG_CONTENT")
                    .unwrap();
                let config: serde_json::Value =
                    serde_json::from_str(&config.to_string_lossy()).unwrap();
                assert_eq!(config["permission"]["*"], "ask");
                assert_eq!(
                    config["permission"]["edit"] == "allow",
                    mode.id == "opencode:edits"
                );
                continue;
            }
            if name == "grok" {
                assert_eq!(args, ["agent", "stdio"]);
                continue;
            }
            let mut wire = session.protocol;
            let mut cx = Cx::default();
            wire.open(&mut cx);
            wire.line(br#"{"id":1,"result":{"protocolVersion":1}}"#, &mut cx);
            wire.line(br#"{"id":2,"result":{"sessionId":"s"}}"#, &mut cx);
            let sent: serde_json::Value = serde_json::from_str(cx.lines.last().unwrap()).unwrap();
            let id = mode.id.split_once(':').unwrap().1;
            assert_eq!(sent["method"], "session/set_mode");
            assert_eq!(sent["params"]["modeId"], id);
            let mut cx = Cx::default();
            wire.line(br#"{"id":3,"error":{"code":-1,"message":"no"}}"#, &mut cx);
            assert!(cx.lines.is_empty());
            assert!(matches!(
                cx.events.first(),
                Some(Event::TurnEnded(Outcome::Failed(_)))
            ));
        }
    }
}
