use bc_engine::Engine as _;
use bc_engine_codex::Codex;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};

/// Told in parts, and with whole turns, because its file is of the old kind.
pub const PARTS: &str = "01a2b9c2-13df-76b2-8f88-1ebcf860b8af";
pub const WHOLE: &str = "01a2b9c2-2806-7503-98fd-55faab9b4bd9";

pub fn file(home: &Path, id: &str) -> PathBuf {
    home.join(format!(
        "sessions/2026/12/27/rollout-2026-12-27T20-07-13-{id}.jsonl"
    ))
}

pub fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn read(sample: &str) -> String {
    fs::read_to_string(format!("tests/stores/{sample}")).unwrap()
}

/// A home with the files of both.
pub fn sample(person: &Path, name: &str) -> PathBuf {
    let home = person.join(".codex-profiles").join(name);
    put(&file(&home, PARTS), &read("parts.jsonl"));
    put(&file(&home, WHOLE), &read("whole.jsonl"));
    home
}

/// Its index, as `state_5.sqlite`. It has one more, whose file is gone.
#[allow(dead_code, reason = "not every test file has one")]
pub fn index(home: &Path) -> Connection {
    let index = Connection::open(home.join("state_5.sqlite")).unwrap();
    index.execute_batch(&read("index.sql")).unwrap();
    index
}

#[allow(dead_code, reason = "not every test file has one")]
pub fn list(homes: &[PathBuf]) -> bc_engine::Listing {
    Codex.past(homes).unwrap()
}
