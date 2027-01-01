use super::*;
use serde_json::{Value, json};
use std::io::Write as _;

// Supply deterministic load readings even on a saturated CI machine. The real receiver
// handles the file transfer, command and exit code.
fn fleet(hosts: Value) -> Check {
    let check = Check::new();
    let home = check.0.path();
    let project = home.join("project").canonicalize().unwrap();
    let mut config = json!({"hosts":hosts});
    for host in config["hosts"].as_array_mut().unwrap() {
        host["ssh"] = host["name"].clone();
        if host.get("projects").is_none() {
            host["projects"] = json!({(project.to_str().unwrap()):"/workspace"});
        }
    }
    fs::write(home.join("machines.json"), config.to_string()).unwrap();
    fs::write(
        home.join("ssh"),
        r#"#!/bin/sh
set -eu
while [ "$1" != "--" ]; do shift; done
[ "$#" = 3 ] && [ "$3" = "battlecruiserd receive-check --probe" ] || exit 45
export WORKER="$2" BATTLECRUISER_HOME="$HOME/$2"
IFS= read -r probe
printf '%s' "$probe" > "$HOME/$2.probe"
case "$2" in
    offline) exit 255 ;;
    broken_docker) echo '"unreachable"'; exit 0 ;;
    stuck) exec sleep 30 ;;
    missing) echo null; exit 0 ;;
    malformed) echo not-a-load; exit 0 ;;
    busy) cpus=64 ;;
    huge) cpus=1000000; ram=1000000000000000 ;;
    loaded) cpus=128; usage=96 ;;
    small) cpus=6 ;;
    *) cpus=16 ;;
esac
echo "{\"busy\":${usage:-0},\"cpus\":$cpus,\"available\":${ram:-1000},\"total\":${ram:-2000}}"
IFS= read -r key || exit 0
echo "$key" > "$HOME/$2.key"
if [ "$2" = busy ]; then echo false; exit 0; fi
echo true
exec "$DAEMON" receive-check
"#,
    )
    .unwrap();
    check
}

#[test]
fn automatic_checks_compare_local_capacity_and_never_repeat_a_failed_command() {
    let check = fleet(json!([{"name":"huge"}]));
    let home = check.0.path();
    let path = home.join("machines.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let run = || {
        check
            .invoke(
                &["--auto"],
                &[
                    "sh",
                    "-c",
                    r#"echo "${WORKER:-here}" >> "$HOME/attempts"; exit 17"#,
                ],
            )
            .output()
            .unwrap()
    };
    assert!(!run().status.success());
    assert!(!home.join("huge.probe").exists());
    assert!(!home.join("attempts").exists());
    config["auto_checks"] = json!(true);
    fs::write(&path, config.to_string()).unwrap();
    let out = run();
    assert_eq!(out.status.code(), Some(17), "{out:?}");
    assert_eq!(out.stderr, b"Running on huge\n");
    assert_eq!(fs::read_to_string(home.join("attempts")).unwrap(), "huge\n");
}

#[test]
fn local_checks_keep_the_checkout_and_respect_manual_in_a_linked_worktree() {
    let check = fleet(json!([{"name":"missing"},{"name":"offline"}]));
    let home = check.0.path();
    let path = home.join("machines.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let project = home.join("project").canonicalize().unwrap();
    let branch = add_worktree(home);
    let key = project.to_str().unwrap();
    config["auto_checks"] = json!(true);
    config["local"] = json!("manual");
    let run = || {
        check
            .invoke(
                &["--auto"],
                &["sh", "-c", "test -f .git && echo local >> ran"],
            )
            .current_dir(&branch)
            .output()
            .unwrap()
    };
    fs::write(&path, config.to_string()).unwrap();
    assert!(!run().status.success());
    assert!(!branch.join("ran").exists());
    config["local_overrides"] = json!({(key):"normal"});
    fs::write(&path, config.to_string()).unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Running on this computer"));
    assert_eq!(fs::read_to_string(branch.join("ran")).unwrap(), "local\n");
    assert!(!home.join("missing.key").exists());
    assert!(!project.join("ran").exists());
}

#[test]
fn only_the_selected_machine_gets_files_and_arguments_and_failure_is_final() {
    let check = fleet(json!([
        {"name":"manual","preference":"manual"},
        {"name":"disabled","enabled":false},
        {"name":"unmapped","projects":{}},
        {"name":"offline"}, {"name":"malformed"}, {"name":"missing"}, {"name":"loaded"},
        {"name":"busy"}, {"name":"large"}, {"name":"small","preference":"prefer"}
    ]));
    let home = check.0.path();
    fs::write(home.join("project/tracked"), "edited").unwrap();
    fs::write(home.join("project/added"), "new").unwrap();
    let out = check
        .on(
            "auto",
            &[
                "sh",
                "-ec",
                r#"test ! -e .env; cat tracked added; printf %s "$WORKER" "$1"; exit 17"#,
                "sh",
                "$(exit 5); *",
            ],
        )
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(17), "{out:?}");
    assert_eq!(out.stdout, b"editednewsmall$(exit 5); *");
    assert_eq!(out.stderr, b"Running on small\n");
    for host in ["manual", "disabled", "unmapped"] {
        assert!(!home.join(format!("{host}.probe")).exists());
    }
    for host in [
        "offline",
        "malformed",
        "missing",
        "loaded",
        "busy",
        "large",
        "small",
    ] {
        let data = fs::read(home.join(format!("{host}.probe"))).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&data).unwrap(),
            json!({
                "proto":bc_proto::PROTO, "program":"sh"
            })
        );
        assert_eq!(
            home.join(format!("{host}.key")).exists(),
            matches!(host, "busy" | "small")
        );
        assert_eq!(home.join(host).exists(), host == "small");
    }
}

fn add_worktree(home: &Path) -> std::path::PathBuf {
    let worktree = home.join("branch");
    assert!(
        Command::new("git")
            .env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .current_dir(home.join("project"))
            .args(["worktree", "add", "-q", "--detach"])
            .arg(&worktree)
            .status()
            .unwrap()
            .success()
    );
    worktree.canonicalize().unwrap()
}

#[test]
fn auto_uses_repository_preferences_for_the_main_checkout_and_its_worktrees() {
    let check = fleet(json!([
        {"name":"large", "preference":"prefer"},
        {"name":"small", "preference":"manual"}
    ]));
    let home = check.0.path();
    let project = home.join("project").canonicalize().unwrap();
    let path = home.join("machines.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let key = project.to_str().unwrap();
    config["hosts"][0]["overrides"] = json!({(key):"normal"});
    config["hosts"][1]["overrides"] = json!({(key):"prefer"});
    fs::write(&path, config.to_string()).unwrap();
    let run = |root: &Path| {
        let out = check
            .on("auto", &["printenv", "WORKER"])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        out.stdout
    };
    assert_eq!(run(&project), b"small\n");
    let branch = add_worktree(home);
    assert_eq!(run(&branch), b"small\n");
    config["hosts"][0]["overrides"][key] = json!("manual");
    config["hosts"][1]["overrides"][key] = json!("less");
    fs::write(&path, config.to_string()).unwrap();
    fs::remove_file(home.join("large.probe")).unwrap();
    assert_eq!(run(&branch), b"small\n");
    assert!(!home.join("large.probe").exists());
    config["hosts"][0]["projects"][branch.to_str().unwrap()] = json!("/branch");
    fs::write(&path, config.to_string()).unwrap();
    assert_eq!(run(&branch), b"large\n");
}

#[test]
fn never_falls_back_to_local_or_to_an_unmapped_host() {
    let check = fleet(
        json!([{"name":"missing"},{"name":"unmapped","projects":{}},{"name":"busy"},{"name":"loaded"}]),
    );
    let out = check.on("auto", &["touch", "fallback"]).output().unwrap();
    assert!(!out.status.success());
    let error = String::from_utf8(out.stderr).unwrap();
    for reason in ["command unavailable", "insufficient CPU", "directory busy"] {
        assert!(error.contains(reason), "{error}");
    }
    assert!(!check.0.path().join("project/fallback").exists());
    assert!(!check.0.path().join("unmapped.probe").exists());
    let unmapped = Check::new();
    let out = unmapped.on("auto", &["true"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("Settings > Machines"));
    assert!(!out.status.success());
}

#[test]
fn a_worktree_uses_its_repository_mapping_but_sends_its_own_files() {
    let check = fleet(json!([{"name":"build"}]));
    let home = check.0.path();
    let worktree = add_worktree(home);
    fs::create_dir(worktree.join("tools")).unwrap();
    let script = worktree.join("tools/build");
    fs::write(&script, "#!/bin/sh\ncat tracked\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(worktree.join("tracked"), "branch").unwrap();
    let out = check
        .on("auto", &["./tools/build"])
        .current_dir(worktree.join("tools"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"branch");
    let out = check.on("auto", &["../outside"]).output().unwrap();
    assert!(!out.status.success());
}

#[test]
fn a_stalled_probe_cannot_block_another_machine() {
    let check = fleet(json!([{"name":"stuck"},{"name":"build"}]));
    let start = Instant::now();
    let out = check.on("auto", &["echo", "done"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"done\n");
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn docker_checks_filter_hosts_before_ssh_and_use_the_worktree_mapping() {
    let check =
        fleet(json!([{"name":"huge","docker":false},{"name":"small"},{"name":"broken_docker"}]));
    let home = check.0.path();
    let worktree = add_worktree(home);
    let run = || {
        check
            .invoke(
                &["--host", "auto", "--docker"],
                &["sh", "-c", "echo $WORKER"],
            )
            .current_dir(&worktree)
            .output()
            .unwrap()
    };
    let out = run();
    assert_eq!(out.stdout, b"small\n", "{out:?}");
    assert!(!home.join("huge.probe").exists());
    assert!(!home.join("broken_docker.key").exists());
    let probe: Value =
        serde_json::from_slice(&fs::read(home.join("small.probe")).unwrap()).unwrap();
    assert_eq!(
        probe,
        json!({"proto":bc_proto::PROTO, "program":"sh", "docker":true})
    );
    let config = home.join("machines.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    let key = home.join("project").canonicalize().unwrap();
    data["hosts"][0]["docker_overrides"] = json!({(key.to_str().unwrap()):true});
    data["hosts"][1]["docker_overrides"] = json!({(key.to_str().unwrap()):false});
    fs::write(config, data.to_string()).unwrap();
    let out = run();
    assert_eq!(out.stdout, b"huge\n", "{out:?}");
}

#[test]
fn docker_programs_are_detected_but_other_checks_keep_their_normal_candidates() {
    let check = fleet(json!([{"name":"huge","docker":false}]));
    let home = check.0.path();
    for program in ["docker", "/opt/bin/docker", "docker-compose"] {
        let out = check.on("auto", &[program, "version"]).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("Enable Docker"));
        assert!(!home.join("huge.probe").exists());
    }
    let out = check.on("auto", &["echo", "docker"]).output().unwrap();
    assert_eq!(out.stdout, b"docker\n", "{out:?}");
}

#[test]
fn local_auto_checks_require_working_docker_when_the_remote_opts_out() {
    let check = fleet(json!([{"name":"huge","docker":false}]));
    let home = check.0.path();
    let path = home.join("machines.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["auto_checks"] = json!(true);
    fs::write(path, config.to_string()).unwrap();
    let docker = home.join("docker");
    fs::write(&docker, "#!/bin/sh\ntest -f \"$HOME/ready\"\n").unwrap();
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755)).unwrap();
    let run = || {
        check
            .invoke(&["--auto", "--docker"], &["touch", "ran"])
            .output()
            .unwrap()
    };
    let out = run();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("This computer: Cannot reach Docker"));
    assert!(!home.join("project/ran").exists());
    fs::write(home.join("ready"), "").unwrap();
    let out = run();
    assert!(out.status.success(), "{out:?}");
    assert!(home.join("project/ran").exists());
    assert!(!home.join("huge.probe").exists());
}

#[test]
fn docker_access_is_checked_on_the_receiver_before_sending_files() {
    let check = fleet(json!([{"name":"lab"}]));
    let home = check.0.path();
    let docker = home.join("docker");
    fs::write(
        &docker,
        r#"#!/bin/sh
[ "$1" = version ] || exit 7
echo "private diagnostic" >&2
test -e "$HOME/ready"
"#,
    )
    .unwrap();
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        home.join("ssh"),
        r#"#!/bin/sh
export BATTLECRUISER_HOME="$HOME/remote"
exec "$DAEMON" receive-check --probe
"#,
    )
    .unwrap();
    let out = check
        .invoke(&["--host", "auto", "--docker"], &["echo", "ok"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && error.contains("Cannot reach Docker"),
        "{out:?}"
    );
    assert!(!error.contains("private diagnostic"));
    assert!(!home.join("remote/checks").exists());
    fs::write(home.join("ready"), "").unwrap();
    // A working Docker engine can still be on a machine too busy for Auto.
    let reply = probe(home, "echo", true, None);
    let load: bc_proto::machines::Load = serde_json::from_str(&reply).unwrap();
    assert!(load.cpus > 0);
    assert!(!home.join("remote/checks").exists());
}

fn probe(home: &Path, name: &str, docker: bool, key: Option<&str>) -> String {
    let bin = env!("CARGO_BIN_EXE_battlecruiserd");
    let mut child = Command::new(bin)
        .env_clear()
        .env("HOME", home)
        .env("BATTLECRUISER_HOME", home.join("remote"))
        .env("PATH", format!("{}:/usr/bin:/bin", home.display()))
        .args(["receive-check", "--probe"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        "{}",
        json!({"proto":bc_proto::PROTO, "program":name, "docker":docker})
    )
    .unwrap();
    if let Some(key) = key {
        writeln!(input, "{}", json!(key)).unwrap();
    }
    drop(input);
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn the_receiver_checks_executability_and_reserves_the_same_directory_as_named_checks() {
    let check = Check::new();
    let home = check.0.path();
    let tool = home.join("worker-tool");
    fs::write(&tool, "#!/bin/sh\ntouch \"$HOME/ran\"\n").unwrap();
    assert_eq!(probe(home, "worker-tool", false, None), "null\n");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    let load: bc_proto::machines::Load =
        serde_json::from_str(&probe(home, "worker-tool", false, None)).unwrap();
    assert!(load.cpus > 0);
    assert!(!home.join("ran").exists());
    assert!(!home.join("remote/checks").exists());
    let result = check.run(&["pwd"]).output().unwrap();
    assert!(result.status.success());
    let root = String::from_utf8(result.stdout).unwrap();
    let dir = Path::new(root.trim()).parent().unwrap();
    let lock = fs::File::open(dir).unwrap();
    lock.try_lock().unwrap();
    let key = dir.file_name().unwrap().to_str().unwrap();
    assert!(probe(home, "/bin/sh", false, Some(key)).ends_with("\nfalse\n"));
}
