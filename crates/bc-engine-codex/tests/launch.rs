#![cfg(test)]

mod common;
#[path = "common/store.rs"]
mod store;

use bc_engine::{Cx, Engine, Event, Launch, Protocol, Spec};
use bc_engine_codex::Codex;
use bc_proto::{Failure, Model, Outcome};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

#[test]
fn discovery_leaves_the_files_of_an_account_unread() {
    let person = tempfile::tempdir().unwrap();
    let home = person.path().join(".codex");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("auth.json"), "{}").unwrap();
    let before = std::time::SystemTime::UNIX_EPOCH;
    let kept = r#"{"models":[{"slug":"one","visibility":"list"}]}"#;
    let files = [
        ("config.toml", r#"model = "one""#),
        ("models_cache.json", kept),
    ];
    let files = files.map(|(name, text)| {
        let path = home.join(name);
        fs::write(&path, text).unwrap();
        let file = fs::File::open(&path).unwrap();
        let times = fs::FileTimes::new().set_accessed(before);
        file.set_times(times).unwrap();
        file
    });
    let read = || {
        files
            .each_ref()
            .map(|f| f.metadata().unwrap().accessed().unwrap() != before)
    };
    let found = Codex.accounts(person.path());
    assert_eq!((found.len(), read()), (1, [false, false]));
    assert_eq!(Codex.settings(&found[0].home).0.as_deref(), Some("one"));
    assert_eq!(Codex.models(&found[0].home)[0].id, "one");
}

#[test]
fn an_account_has_the_models_that_codex_kept() {
    let person = tempfile::tempdir().unwrap();
    let home = person.path();
    let models = || Codex.models(home);
    assert!(models().is_empty());

    let entry = |slug: &str, name: Value, visibility: &str, priority: Value, efforts: &[&str]| {
        let levels = efforts
            .iter()
            .map(|e| json!({"effort":e,"description":"x"}));
        json!({
            "slug":slug, "display_name":name, "visibility":visibility, "priority":priority,
            "supported_reasoning_levels":levels.collect::<Vec<_>>(),
            "default_reasoning_level":efforts.last(),
        })
    };
    let kept = json!({"etag":"x", "models":[
        entry("unplaced", Value::Null, "list", Value::Null, &[]),
        entry("second", json!("Second"), "list", json!(12), &["low"]),
        entry("own", json!("Own"), "hide", json!(1), &["low"]),
        entry("first", json!("First"), "list", json!(2), &["low", "max"]),
        entry("", json!("Nameless"), "list", json!(3), &["low"]),
        "no model",
    ]});
    let path = home.join("models_cache.json");
    fs::write(&path, kept.to_string()).unwrap();
    let model = |id: &str, name: &str, efforts: &[&str]| Model {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|e| (*e).into()).collect(),
        efforts_later: false,
        effort: efforts.last().map(|e| (*e).into()),
        ultracode: false,
    };
    let expected = [
        model("first", "First", &["low", "max"]),
        model("second", "Second", &["low"]),
        model("unplaced", "unplaced", &[]),
    ];
    assert_eq!(models(), expected);
    // The effort of the account counts for all of them.
    let config = home.join("config.toml");
    fs::write(&config, "model_reasoning_effort = \"high\"").unwrap();
    assert!(models().iter().all(|m| m.effort.is_none()));
    fs::remove_file(config).unwrap();

    for broken in ["", "[]", "{\"models\":4}", "{\"models\":[{"] {
        fs::write(&path, broken).unwrap();
        assert!(models().is_empty(), "{broken}");
    }
}

#[test]
fn accounts_are_the_signed_in_homes_in_order_and_the_default_one_once() {
    let home = tempfile::tempdir().unwrap();
    let person = home.path();
    let profiles = person.join(".codex-profiles");
    assert!(Codex.accounts(person).is_empty());
    for name in ["z", "b", "signed-out", "a", "c", "d"] {
        fs::create_dir_all(profiles.join(name)).unwrap();
    }
    for name in ["z", "b", "a", "c", "d"] {
        fs::write(profiles.join(name).join("auth.json"), "{}").unwrap();
    }
    let config = |name: &str, text: &[u8]| {
        fs::write(profiles.join(name).join("config.toml"), text).unwrap();
    };
    config(
        "a",
        br#"
model = "gpt-6"
model_reasoning_effort = "high"
[mcp_servers.x.env]
TOKEN = "secret"
"#,
    );
    config("b", b"model = 4\nmodel_reasoning_effort = \"low\"");
    config("c", b"model = \"cut");
    config("d", &[0xff]);
    symlink(profiles.join("z"), profiles.join("linked")).unwrap();
    symlink("gone", profiles.join("broken")).unwrap();
    fs::write(profiles.join("file"), "").unwrap();
    fs::create_dir(person.join(".codex")).unwrap();
    let found = || {
        let accounts = Codex.accounts(person).into_iter();
        accounts
            .map(|a| {
                let (model, effort) = Codex.settings(&a.home);
                (a.name, a.home, model, effort)
            })
            .collect::<Vec<_>>()
    };
    let account = |name: &str, model: Option<&str>, effort: Option<&str>| {
        let home = profiles.join(name);
        (
            name.to_owned(),
            home,
            model.map(str::to_owned),
            effort.map(str::to_owned),
        )
    };
    let mut expected = vec![
        account("a", Some("gpt-6"), Some("high")),
        account("b", None, Some("low")),
        account("c", None, None),
        account("d", None, None),
        account("linked", None, None),
        account("z", None, None),
    ];
    assert_eq!(found(), expected);

    let default = person.join(".codex");
    fs::write(default.join("auth.json"), "{}").unwrap();
    fs::write(default.join("config.toml"), "model = \"gpt-5\"").unwrap();
    let model = Some("gpt-5".into());
    expected.push(("default".into(), default.clone(), model, None));
    assert_eq!(found(), expected);

    fs::remove_dir_all(&default).unwrap();
    symlink(profiles.join("b"), &default).unwrap();
    expected.pop();
    assert_eq!(found(), expected);
    // A folder with that name is an account like any other.
    fs::rename(profiles.join("z"), profiles.join("default")).unwrap();
    assert!(found().iter().any(|a| a.1 == profiles.join("default")));
}

fn executable(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, []).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn the_program_is_the_persons_own() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let mut spec = common::spec(person);
    let program = |spec: &Spec| Codex.session(common::copy(spec)).map(|s| s.launch.program);
    spec.env[1] = ("PATH".into(), person.join("bin").into());
    assert!(matches!(program(&spec), Err(Failure::NoProgram { .. })));
    executable(&person.join("bin/codex"));
    assert_eq!(program(&spec).unwrap(), person.join("bin/codex"));
    executable(&person.join("other"));
    let other = person.join("other");
    let setting = ("BATTLECRUISER_CODEX".into(), other.clone().into());
    spec.env.push(setting);
    assert_eq!(program(&spec).unwrap(), other);
}

/// The launch, and what the conversation is opened with.
fn opened(spec: Spec) -> (Launch, String, Value) {
    opening(Codex.session(spec).unwrap())
}

fn opening(session: bc_engine::Session) -> (Launch, String, Value) {
    let mut wire: Box<dyn Protocol> = session.protocol;
    let mut cx = Cx::default();
    wire.open(&mut cx);
    wire.line(br#"{"id":1,"result":{}}"#, &mut cx);
    let mut line: Value = serde_json::from_str(&cx.lines[3]).unwrap();
    let method = line["method"].as_str().unwrap().to_owned();
    (session.launch, method, line["params"].take())
}

fn params(more: Value) -> Value {
    let mut params = json!({
        "cwd":"/home/me/demo","sandbox":"danger-full-access",
        "approvalPolicy":{"granular":{
            "sandbox_approval":false,"rules":false,"skill_approval":false,"request_permissions":false,
            "mcp_elicitations":true
        }},
        "config":{"model_reasoning_summary":"auto"}
    });
    let fields = params.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    params
}

#[test]
fn a_new_and_a_resumed_conversation_with_a_clean_environment() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let mut spec = common::spec(person);
    spec.env.push(("KEEP".into(), "x".into()));
    let mut expected = spec.env.clone();
    expected.retain(|(key, _)| key != "BATTLECRUISER_CODEX");
    expected.push(("CODEX_HOME".into(), spec.home.clone().into()));
    for key in [
        "CODEX_HOME",
        "CODEX_API_KEY",
        "CODEX_ACCESS_TOKEN",
        "OPENAI_API_KEY",
        "OPENAI_BASE_URL",
        "BATTLECRUISER_HOME",
    ] {
        spec.env.push((key.into(), "remove".into()));
    }
    let args = ["app-server", "-c", "analytics.enabled=false"].map(OsString::from);
    let (launch, method, sent) = opened(common::copy(&spec));
    assert_eq!(launch.args, args);
    assert_eq!(launch.cwd, Path::new("/home/me/demo"));
    assert_eq!(launch.env, expected);
    assert_eq!(method, "thread/start");
    assert_eq!(sent, params(json!({"historyMode":"legacy"})));

    spec.model = Some("gpt-6".into());
    spec.effort = Some("max".into());
    fs::create_dir_all(&spec.home).unwrap();
    let config = "model_reasoning_summary = \"none\"";
    fs::write(spec.home.join("config.toml"), config).unwrap();
    let chosen = json!({"model":"gpt-6","config":{"model_reasoning_effort":"max"}});
    let mut expected = params(chosen);
    let (_, _, mut sent) = opened(common::copy(&spec));
    sent.as_object_mut().unwrap().remove("historyMode");
    assert_eq!(sent, expected);

    spec.resume = Some("abc".into());
    let (launch, method, sent) = opened(common::copy(&spec));
    assert_eq!(launch.args, args);
    assert_eq!(method, "thread/resume");
    expected["threadId"] = "abc".into();
    expected["excludeTurns"] = true.into();
    expected["modelProvider"] = "openai".into();
    assert_eq!(sent, expected);

    let config = "model_provider = \"own\"";
    fs::write(spec.home.join("config.toml"), config).unwrap();
    assert_eq!(opened(spec).2["modelProvider"], "own");
}

#[test]
fn a_conversation_of_another_account_is_opened_where_it_is() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let keep = |home: &str, day: &str, id: &str| -> PathBuf {
        let folder = person.join(home).join("sessions").join(day);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("rollout-2026-12-24T10-00-00-{id}.jsonl"));
        fs::write(&file, "").unwrap();
        file
    };
    for day in 1..=28 {
        for month in 1..=12 {
            let day = format!("2025/{month:02}/{day:02}");
            keep(
                ".codex-profiles/a",
                &day,
                &format!("{day}-x").replace('/', "-"),
            );
        }
    }
    // Neither has to be signed in.
    let other = keep(".codex-profiles/client", "2026/12/24", "one");
    let default = keep(".codex", "2024/01/01", "two");
    keep(".codex-profiles/personal", "2026/12/24", "three");
    keep(".codex-profiles/client", "2026/12/24", "three");
    let packed = |file: &PathBuf| PathBuf::from(format!("{}.zst", file.display()));
    let five = keep(".codex-profiles/client", "2026/11/24", "five");
    fs::rename(&five, packed(&five)).unwrap();
    let six = keep(".codex-profiles/client", "2026/11/24", "six");
    fs::write(packed(&six), "").unwrap();
    let seven = keep(".codex-profiles/personal", "2026/11/24", "seven");
    fs::rename(&seven, packed(&seven)).unwrap();
    fs::write(person.join(".codex-profiles/note"), "").unwrap();
    for (id, path) in [
        ("one", Some(other)),
        ("two", Some(default)),
        ("three", None),
        ("wo", None),
        ("four", None),
        ("five", Some(packed(&five))),
        ("six", Some(six)),
        ("seven", None),
        ("../../etc", None),
    ] {
        let mut spec = common::spec(person);
        spec.resume = Some(id.into());
        let (_, method, sent) = opened(spec);
        assert_eq!(method, "thread/resume");
        assert_eq!(sent["threadId"], id);
        let path = path.map(|path| path.to_str().unwrap().to_owned());
        assert_eq!(sent["path"].as_str(), path.as_deref(), "{id}");
    }
}

#[test]
fn a_fork_can_use_a_local_link_when_the_index_points_outside_the_account() {
    use store::{PARTS, file, index, sample};
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    let local = sample(person, "personal");
    let other = sample(person, "other");
    let local_file = file(&local, PARTS);
    let foreign_file = file(&other, PARTS);
    let db = index(&local);
    let point_to = |path: &Path| {
        db.execute(
            "UPDATE threads SET rollout_path=?1 WHERE id=?2",
            [path.to_str().unwrap(), PARTS],
        )
        .unwrap();
    };
    let alternate = person.join("state with \"quotes\"").join("codex-index/2");
    let spec = || {
        let mut spec = common::spec(person);
        spec.resume = Some(PARTS.into());
        spec.copy_of = spec.resume.clone();
        spec
    };
    let fork = || Codex::fork(spec(), &alternate);
    point_to(&local_file);
    let (ordinary, _, request) = opening(fork().unwrap());
    assert!(request["path"].is_null());
    assert_eq!(ordinary.args.len(), 3);

    point_to(&foreign_file);
    // Separate files with identical contents do not prove that they are the same conversation.
    assert!(fork().is_err());
    fs::remove_file(&local_file).unwrap();
    fs::hard_link(&foreign_file, &local_file).unwrap();
    let (launch, method, request) = opening(fork().unwrap());
    assert_eq!(method, "thread/fork");
    assert_eq!(request["threadId"], PARTS);
    assert_eq!(request["path"], json!(local_file.canonicalize().unwrap()));
    assert_eq!(launch.env, ordinary.env);
    assert_eq!(launch.args[3], "-c");
    assert_eq!(
        launch.args[4],
        format!("sqlite_home={}", json!(alternate)).as_str()
    );
    assert_eq!(
        db.query_row(
            "SELECT rollout_path FROM threads WHERE id=?1",
            [PARTS],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        foreign_file.to_str().unwrap()
    );

    let mut resume = spec();
    resume.copy_of = None;
    assert_eq!(opened(resume).0.args, ordinary.args);
    let legacy = store::read("parts.jsonl").replace("paginated", "legacy");
    fs::write(&local_file, legacy).unwrap();
    assert_eq!(fork().unwrap().launch.args, ordinary.args);
    fs::write(&local_file, store::read("whole.jsonl")).unwrap();
    assert!(fork().is_err());
}

#[test]
fn the_login_command_names_the_account() {
    let temp = tempfile::tempdir().unwrap();
    let person = temp.path();
    for (home, name) in [
        (
            person.join(".codex-profiles/a b"),
            "~/'.codex-profiles/a b'",
        ),
        (person.join(".codex"), "~/.codex"),
    ] {
        let mut spec = common::spec(person);
        spec.home = home;
        let mut wire = common::opened(spec);
        let mut cx = Cx::default();
        let error = json!({"message":"No","codexErrorInfo":"unauthorized"});
        let turn = json!({"id":"t","status":"failed","error":error});
        let line = json!({"method":"turn/completed","params":{"threadId":"main","turn":turn}});
        wire.line(&serde_json::to_vec(&line).unwrap(), &mut cx);
        let command = format!("CODEX_HOME={name} codex login");
        let failure = Failure::SignedOut { command };
        assert_eq!(cx.events, [Event::TurnEnded(Outcome::Failed(failure))]);
    }
}
