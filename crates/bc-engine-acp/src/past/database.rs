use super::{Store, bytes};
use bc_engine::{Listing, Past, millis};
use rusqlite::{Connection, OpenFlags, Row};
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn open(path: &Path) -> io::Result<Connection> {
    let path = path.canonicalize()?;
    let mut header = [0; 19];
    File::open(&path)?.read_exact(&mut header)?;
    // Even a read-only connection can create the log and its shared memory.
    let options = if header[18] == 2 {
        let sibling = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        if sibling("-wal").try_exists()? {
            if !sibling("-shm").try_exists()? {
                return Err(io::Error::other("The write-ahead log has no -shm file."));
            }
            "mode=ro&readonly_shm=1"
        } else {
            "immutable=1"
        }
    } else {
        "mode=ro"
    };
    let mut uri = String::from("file:");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let db =
        Connection::open_with_flags(format!("{uri}?{options}"), flags).map_err(io::Error::other)?;
    db.busy_timeout(Duration::from_secs(1))
        .map_err(io::Error::other)?;
    Ok(db)
}

fn workspace(json: &str) -> Option<PathBuf> {
    let uris = serde_json::from_str::<Vec<String>>(json).ok()?;
    let mut uri = uris
        .first()?
        .strip_prefix("file://")?
        .as_bytes()
        .iter()
        .copied();
    let mut path = vec![];
    while let Some(b) = uri.next() {
        path.push(if b == b'%' {
            let mut digit = || char::from(uri.next()?).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            b
        });
    }
    let path = PathBuf::from(OsString::from_vec(path));
    path.is_absolute().then_some(path)
}

impl Store {
    pub(super) fn database(self, folder: &Path, only: Option<&str>, list: &mut Listing) {
        let (file, key, query) = match self {
            Self::Antigravity => ("conversation_summaries.db", "conversation_id",
                "SELECT conversation_id, coalesce(nullif(trim(title), ''), preview), workspace_uris, last_modified_time
                 FROM conversation_summaries WHERE agent_name='' AND non_top_level=0 AND step_count>0"),
            Self::Muse => ("session-index.db", "session_id",
                "SELECT session_id, CASE WHEN title='New session' OR trim(title)='' THEN first_user_prompt ELSE title END,
                 workspace_root, updated_at_us, session_log_path FROM sessions
                 WHERE msp_kind='root' AND (prompt_count>0 OR msp_turn_count>0)"),
            Self::OpenCode => ("opencode.db", "id",
                "SELECT id, CASE WHEN untitled THEN
                    (SELECT data FROM session_message WHERE session_id=s.id AND type='user' ORDER BY seq LIMIT 1)
                 ELSE title END, directory, time_updated, untitled
                 FROM (SELECT *, title IS NULL OR trim(title)='' OR title GLOB 'New session*' AS untitled
                       FROM session_v2) s WHERE parent_id IS NULL"),
            _ => return,
        };
        let path = folder.join(file);
        let db = match open(&path) {
            Ok(db) => db,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => return list.failed(&path, e),
        };
        let mut read = || -> rusqlite::Result<()> {
            let sql = match only {
                Some(_) => format!("{query} AND {key}=?1"),
                None => query.into(),
            };
            let mut stmt = db.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(only), |row| {
                self.row(folder, row)
            })?;
            for row in rows {
                match row {
                    Ok(Some(mut past)) => {
                        if only.is_some() && matches!(self, Self::OpenCode) {
                            past.bytes = size(&db, &past.id)?;
                        }
                        list.sessions.push(past);
                    }
                    Ok(None) => {}
                    Err(e) => list.failed(&path, e),
                }
            }
            Ok(())
        };
        if let Err(e) = read() {
            list.failed(&path, e);
        }
    }

    fn row(self, folder: &Path, row: &Row<'_>) -> rusqlite::Result<Option<Past>> {
        let id: String = row.get(0)?;
        let mut title: Option<String> = row.get(1)?;
        if matches!(self, Self::OpenCode) && row.get::<_, bool>(4)? {
            let Some(data) = title else { return Ok(None) };
            let message: serde_json::Value = serde_json::from_str(&data).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?;
            title = message["text"].as_str().map(str::to_owned);
        }
        let mut cwd: Option<String> = row.get(2)?;
        let mut past = Past {
            id,
            title: title.unwrap_or_default(),
            folder: None,
            last: 0,
            bytes: 0,
            person: true,
            running: false,
            homes: vec![],
        };
        match self {
            Self::Antigravity => {
                if past.id.is_empty() || past.id.contains('/') {
                    return Ok(None);
                }
                let file = folder.join("conversations").join(format!("{}.db", past.id));
                if !file.is_file() {
                    return Ok(None);
                }
                past.bytes = bytes(&file);
                past.folder = cwd.take().as_deref().and_then(workspace);
                past.last = millis(&row.get::<_, String>(3)?).unwrap_or_default();
            }
            Self::Muse => {
                past.last = row.get::<_, Option<i64>>(3)?.unwrap_or_default() / 1000;
                past.bytes = bytes(Path::new(&row.get::<_, String>(4)?));
            }
            Self::OpenCode => past.last = row.get(3)?,
            _ => return Ok(None),
        }
        if let Some(cwd) = cwd {
            past.folder = Some(cwd.into());
        }
        Ok(Some(past))
    }
}

const SIZE: &str = "SELECT
    coalesce((SELECT sum(length(data)) FROM session_part WHERE session_id=?1), 0) +
    coalesce((SELECT sum(length(data)) FROM session_message WHERE session_id=?1), 0)";

fn size(db: &Connection, id: &str) -> rusqlite::Result<u64> {
    db.query_row(SIZE, [id], |r| r.get::<_, i64>(0).map(|n| n as u64))
}

#[test]
fn neither_sum_scans_a_table() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../../tests/stores/opencode.sql"))
        .unwrap();
    let mut stmt = db.prepare(SIZE).unwrap();
    let total: i64 = stmt
        .query_row(["ses_d47f01661ffeSWRKIWXWBlyuPx"], |r| r.get(0))
        .unwrap();
    assert_eq!(total, 957 + 987);
    assert_eq!(stmt.get_status(rusqlite::StatementStatus::FullscanStep), 0);
}
