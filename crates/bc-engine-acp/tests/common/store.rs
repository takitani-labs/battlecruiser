use bc_engine::Engine;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};

pub fn engine(name: &str) -> Box<dyn Engine> {
    bc_engine_acp::engines()
        .into_iter()
        .find(|e| e.name() == name)
        .unwrap()
}

pub fn sample(person: &Path, name: &str, id: &str) -> PathBuf {
    let home = person.join(match name {
        "muse" => ".config/muse",
        "antigravity" => ".gemini/antigravity-cli",
        "opencode" => ".local/share/opencode",
        "kimi" => ".kimi-code",
        "grok" => ".grok",
        _ => panic!(),
    });
    fs::create_dir_all(&home).unwrap();
    let folder = home.join("sessions/project").join(id);
    let put = |path: &Path, file: &str| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(format!("tests/stores/{file}"), path).unwrap();
    };
    match name {
        "kimi" => {
            put(&folder.join("state.json"), "kimi-state.json");
            put(&folder.join("agents/main/wire.jsonl"), "kimi-wire.jsonl");
        }
        "grok" => {
            put(&folder.join("summary.json"), "grok-summary.json");
            put(&folder.join("updates.jsonl"), "grok-updates.jsonl");
        }
        _ => {
            let db = match name {
                "muse" => person.join(".local/share/muse/session-index.db"),
                "opencode" => home.join("opencode.db"),
                _ => {
                    fs::create_dir_all(home.join("conversations")).unwrap();
                    fs::write(home.join(format!("conversations/{id}.db")), b"123").unwrap();
                    home.join("conversation_summaries.db")
                }
            };
            fs::create_dir_all(db.parent().unwrap()).unwrap();
            let sql = fs::read_to_string(format!("tests/stores/{name}.sql")).unwrap();
            Connection::open(db).unwrap().execute_batch(&sql).unwrap();
        }
    }
    home
}
