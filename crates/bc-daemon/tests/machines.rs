#![cfg(test)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[path = "machines/auto.rs"]
mod auto;

struct Check(tempfile::TempDir);

impl Check {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let project = path.join("project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join(".gitignore"), "ignored\n").unwrap();
        for name in [
            "tracked",
            "deleted",
            ".env",
            ".npmrc",
            "secrets.json",
            "ignored",
        ] {
            fs::write(project.join(name), "original").unwrap();
        }
        for args in [
            &["init", "-q", "-b", "master"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "-qm",
                "base",
            ],
        ] {
            assert!(
                Command::new("git")
                    .env_clear()
                    .env("HOME", path)
                    .env("PATH", "/usr/bin:/bin")
                    .current_dir(&project)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        fs::write(
            path.join("machines.json"),
            r#"{"hosts":[{"name":"lab","ssh":"dev@build-box"}]}"#,
        )
        .unwrap();
        let ssh = path.join("ssh");
        fs::write(
            &ssh,
            r#"#!/bin/sh
while [ "$1" != "--" ]; do shift || exit 44; done
[ "$2" = "dev@build-box" ] && [ "$3" = "battlecruiserd receive-check" ] && [ "$#" = 3 ] || exit 45
export BATTLECRUISER_HOME="$HOME/remote"
exec "$DAEMON" receive-check
"#,
        )
        .unwrap();
        fs::set_permissions(ssh, fs::Permissions::from_mode(0o700)).unwrap();
        Self(tmp)
    }

    fn run(&self, args: &[&str]) -> Command {
        self.on("lab", args)
    }

    fn on(&self, host: &str, args: &[&str]) -> Command {
        self.invoke(&["--host", host], args)
    }

    fn invoke(&self, target: &[&str], args: &[&str]) -> Command {
        let bin = env!("CARGO_BIN_EXE_battlecruiserd");
        let dir = self.0.path();
        let mut command = Command::new(bin);
        command
            .current_dir(dir.join("project"))
            .env_clear()
            .env("HOME", dir)
            .env("BATTLECRUISER_HOME", dir)
            .env("DAEMON", bin)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
            .arg("run")
            .args(target)
            .arg("--")
            .args(args);
        command
    }
}

#[test]
fn machines_check_keeps_caches_and_arguments_but_never_private_files() {
    let check = Check::new();
    let project = check.0.path().join("project");
    let first = check
        .run(&[
            "sh",
            "-ec",
            "test -f deleted; mkdir cache; echo kept > cache/output; pwd",
        ])
        .output()
        .unwrap();
    assert!(first.status.success(), "{first:?}");
    let dir = String::from_utf8(first.stdout).unwrap();
    let remote = Path::new(dir.trim());
    assert!(remote.starts_with(check.0.path().canonicalize().unwrap()));
    assert!(!remote.join(".env").exists());
    assert!(!remote.join(".npmrc").exists());
    assert!(!remote.join("secrets.json").exists());
    assert!(!remote.join("ignored").exists());
    let unchanged = remote
        .join(".gitignore")
        .metadata()
        .unwrap()
        .modified()
        .unwrap();
    fs::remove_file(project.join("deleted")).unwrap();
    fs::write(project.join("tracked"), "changed").unwrap();
    fs::write(project.join("new file"), "added").unwrap();
    let second = check.run(&[
        "sh","-ec",
        r#"test ! -f deleted; cat tracked "new file" cache/output; printf %s "$1"; echo failed >&2; exit 17"#,
        "sh","$(exit 33); *",
    ]).output().unwrap();
    assert_eq!(second.status.code(), Some(17), "{second:?}");
    assert_eq!(second.stdout, b"changedaddedkept\n$(exit 33); *");
    assert_eq!(second.stderr, b"failed\n");
    assert_eq!(
        remote
            .join(".gitignore")
            .metadata()
            .unwrap()
            .modified()
            .unwrap(),
        unchanged
    );
    assert!(!project.join("cache").exists());
    let outside = check.0.path().join("outside");
    fs::create_dir(&outside).unwrap();
    symlink(&outside, remote.join("src")).unwrap();
    fs::create_dir(project.join("src")).unwrap();
    fs::write(project.join("src/evil"), "no").unwrap();
    assert!(!check.run(&["true"]).status().unwrap().success());
    assert!(!outside.join("evil").exists());
}

#[test]
fn machines_sync_file_type_changes_without_deleting_generated_files() {
    let check = Check::new();
    let path = check.0.path().join("project/tracked");
    let first = check.run(&["pwd"]).output().unwrap();
    assert!(first.status.success(), "{first:?}");
    let remote = String::from_utf8(first.stdout).unwrap();
    let remote = Path::new(remote.trim()).join("tracked");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("test_credentials_parser.py"), "test").unwrap();
    assert!(
        check
            .run(&["test", "-f", "tracked/test_credentials_parser.py"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(remote.join("cache"), "keep").unwrap();
    fs::remove_file(path.join("test_credentials_parser.py")).unwrap();
    fs::remove_dir(&path).unwrap();
    fs::write(path, "again").unwrap();
    assert!(!check.run(&["true"]).output().unwrap().status.success());
    assert_eq!(fs::read(remote.join("cache")).unwrap(), b"keep");
    fs::remove_file(remote.join("cache")).unwrap();
    assert!(
        check
            .run(&["test", "-f", "tracked"])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn machines_reject_a_disconnect_before_launch() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let request = serde_json::json!({
        "proto": bc_proto::PROTO,
        "key": "a".repeat(64),
        "files": {},
        "args": ["/usr/bin/touch", dir.path().join("started")],
    });
    let (reader, mut writer) = std::io::pipe().unwrap();
    writeln!(writer, "{request}").unwrap();
    drop(writer);
    let result = Command::new(env!("CARGO_BIN_EXE_battlecruiserd"))
        .env_clear()
        .env("BATTLECRUISER_HOME", dir.path())
        .arg("receive-check")
        .stdin(reader)
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("cancelled before launch"),
        "{result:?}"
    );
    assert!(!dir.path().join("started").exists());
}

#[test]
fn machines_skip_custom_agent_homes_and_refuse_embedded_credentials() {
    let check = Check::new();
    let project = check.0.path().join("project");
    let private = project.join("settings");
    fs::create_dir(&private).unwrap();
    fs::write(private.join("history"), "private").unwrap();
    let result = check
        .run(&["test", "!", "-e", "settings/history"])
        .env("CODEX_HOME", &private)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    fs::write(project.join("tracked"), "  -----BEGIN PRIVATE KEY-----\r\n").unwrap();
    let result = check.run(&["true"]).output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Private key"));
}

#[test]
fn machines_check_excludes_concurrent_writers_and_cancels_on_disconnect() {
    let check = Check::new();
    let mut child = check
        .run(&["sh", "-c", "echo started; exec sleep 30"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "started\n");
    let blocked = check.run(&["true"]).output().unwrap();
    assert!(!blocked.status.success(), "{blocked:?}");
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("Another check"));
    child.kill().unwrap();
    child.wait().unwrap();
    let start = Instant::now();
    while !check.run(&["true"]).output().unwrap().status.success() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "cancelled check still holds lock"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn machines_bad_configuration_cannot_become_ssh_options_or_local_execution() {
    let check = Check::new();
    fs::write(
        check.0.path().join("machines.json"),
        r#"{"hosts":[{"name":"lab","ssh":"-oProxyCommand=anything"}]}"#,
    )
    .unwrap();
    let fail = check.run(&["touch", "fallback"]).output().unwrap();
    assert!(!fail.status.success());
    assert!(!check.0.path().join("project/fallback").exists());
}
