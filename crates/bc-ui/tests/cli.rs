#![cfg(test)]

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    // Without a home, even a regression stops before GPUI starts.
    Command::new(env!("CARGO_BIN_EXE_battlecruiser"))
        .env_clear()
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn help_points_agents_to_the_command_for_other_threads() {
    for flag in ["--help", "-h"] {
        let out = run(&[flag]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        let help = String::from_utf8(out.stdout).unwrap();
        assert!(help.contains("Usage: battlecruiser"));
        assert!(help.contains(r#""$BATTLECRUISERD" agents"#));
    }
}

#[test]
fn version_comes_from_the_build() {
    for flag in ["--version", "-V"] {
        let out = run(&[flag]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        assert_eq!(
            out.stdout,
            concat!("battlecruiser ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
        );
    }
}

#[test]
fn unknown_and_extra_arguments_fail_before_opening_a_window() {
    for args in [
        &["--unknown"][..],
        &["agents"],
        &["--help", "--unknown"],
        &["--after-reload", "--unknown"],
        &["--unknown", "--after-reload"],
    ] {
        let out = run(args);
        assert!(!out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8(out.stderr).unwrap().contains("--help"));
    }
}
