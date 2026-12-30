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
        for option in ["--ssh <host>", "--remote-socket <path>", "--socket <path>"] {
            assert!(help.contains(option));
        }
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
        &["--ssh"],
        &["--socket"],
        &["--ssh", "desktop", "--remote-socket"],
        &["--ssh="],
        &["--ssh", ""],
        &["--socket="],
        &["--socket", ""],
        &["--ssh=desk", "--remote-socket="],
        &["--ssh=desk", "--remote-socket", ""],
        &["--ssh", "one", "--ssh=two"],
        &["--socket=/one", "--socket", "/two"],
        &["--ssh=one", "--remote-socket=/one", "--remote-socket=/two"],
        &["--ssh=host", "extra"],
        &["--socket", "/somewhere", "extra"],
        &["--ssh=host", "--unknown=value"],
        &["--ssh", "host", "--socket=/somewhere"],
        &["--socket", "/one", "--ssh=host"],
        &["--remote-socket", "/somewhere"],
        &["--socket=/one", "--remote-socket=/two"],
        &["--ssh", "--socket"],
        &["--socket", "--help"],
        &["--after-reload", "--socket=/one"],
        &["--ssh=desk", "--after-reload"],
        &["--ssh=desk", "--help"],
        &["-h", "--socket=/one"],
        &["--version", "--ssh=desk"],
        &["--socket=/one", "-V"],
        &["--after-reload", "--after-reload"],
        &["--help", "--help"],
        &["-V", "--version"],
        &["--ssh", "-oProxyCommand=x"],
        &["--ssh=-desk"],
        &["--ssh", "two hosts"],
        &["--ssh", "one\ttwo"],
        &["--ssh", "one\rtwo"],
        &["--ssh", "one\ntwo"],
        &["--ssh", "one\x0btwo"],
        &["--ssh", "one\x0ctwo"],
        &["--ssh", "desk", "--remote-socket=relative"],
        &["--ssh", "desk", "--remote-socket=/one:two"],
        &["--ssh", "desk", "--remote-socket=/one/%h"],
        &["--ssh", "desk", "--remote-socket=/one/${HOME}"],
        &["--ssh", "desk", r"--remote-socket=/one\two"],
        &["--remote-socket", "/a\rb", "--ssh=desk"],
        &["--remote-socket", "/a\nb", "--ssh=desk"],
    ] {
        let out = run(args);
        assert!(!out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8(out.stderr).unwrap().contains("--help"));
    }
}

#[cfg(windows)]
#[test]
fn ssh_explains_which_systems_can_forward_sockets() {
    let output = run(&["--ssh", "desktop"]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Linux and macOS"));
}
