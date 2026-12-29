#![cfg(test)]

use bc_engine::{Cx, Engine, Event, Spec};
use bc_proto::{Failure, Outcome};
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
