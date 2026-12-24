#![cfg(test)]
use std::process::Command;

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
