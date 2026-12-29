#![cfg(test)]
use std::process::Command;

#[test]
fn help_needs_neither_a_thread_nor_a_usable_socket_path() {
    for (args, hint) in [
        (&["--help"][..], "battlecruiserd agents"),
        (&["agents", "--help"], "agents prompt THREAD"),
        (&["agents"], "agents prompt THREAD"),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_battlecruiserd"))
            .env_clear()
            .env(bc_proto::home::HOME_VAR, "x".repeat(150))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert!(out.stderr.is_empty());
        assert!(String::from_utf8(out.stdout).unwrap().contains(hint));
    }
}

#[test]
fn the_last_line_says_why_it_does_not_start() {
    let home = tempfile::tempdir().unwrap();
    let db = home.path().join("state.db");
    std::fs::write(&db, "This is not a database, whatever its name says.").unwrap();
    let daemon = Command::new(env!("CARGO_BIN_EXE_battlecruiserd"))
        .arg("serve")
        .env(bc_proto::home::HOME_VAR, home.path())
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert!(!daemon.status.success());
    let said = String::from_utf8(daemon.stderr).unwrap();
    let why = format!("Error: Can't open {}: file is not a database", db.display());
    assert_eq!(said.lines().last(), Some(why.as_str()));
}
