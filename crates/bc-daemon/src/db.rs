mod page;

use bc_proto::*;
pub(crate) use page::{body, item, page, save_item};
use rusqlite::{Connection, OptionalExtension, Result, Row, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use std::time::Duration;

const MIGRATIONS: &[&str] = &[include_str!("db/schema.sql")];
pub const VERSION: usize = MIGRATIONS.len();

pub fn open(path: &Path) -> anyhow::Result<Connection> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::File::options()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    drop(file);
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize;
    anyhow::ensure!(
        version <= VERSION,
        "a newer battlecruiserd wrote it (version {version}, this one knows {VERSION})"
    );
    if version == 0 {
        db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    let mode =
        db.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
    anyhow::ensure!(mode.eq_ignore_ascii_case("wal"), "Could not enable WAL");
    db.pragma_update(None, "synchronous", "FULL")?;
    db.pragma_update(None, "journal_size_limit", 16 * 1024 * 1024)?;
    if version > 0 && version < VERSION {
        let backup = path.with_extension(format!("v{version}.bak"));
        db.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
    }
    migrate(&mut db, version)?;
    Ok(db)
}

pub fn migrate(db: &mut Connection, version: usize) -> Result<()> {
    db.pragma_update(None, "foreign_keys", "OFF")?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = db.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as u32 + 1)?;
        tx.commit()?;
    }
    db.pragma_update(None, "foreign_keys", "ON")?;
    db.set_prepared_statement_cache_capacity(64);
    Ok(())
}

pub fn recover(db: &mut Connection, now: Millis) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute(
        "UPDATE items SET ended=?1,status=?2 WHERE ended IS NULL",
        params![now, json(&Status::Stopped)?],
    )?;
    tx.execute(
        "UPDATE threads SET outcome_state=?2, since=?1, returned=?1, unseen=1
                WHERE id IN (SELECT thread FROM turns WHERE ended IS NULL)",
        params![now, json(&State::Failed)?],
    )?;
    tx.execute(
        "UPDATE turns SET ended=?1,outcome=?2 WHERE ended IS NULL",
        params![now, json(&Outcome::Failed(Failure::DaemonStopped))?],
    )?;
    tx.execute(
        "UPDATE pending SET state=?1 WHERE state=?2",
        params![json(&PendingState::Unsure)?, json(&PendingState::Waiting)?],
    )?;
    tx.commit()
}

pub fn json<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

pub fn read<T: DeserializeOwned>(r: &Row<'_>, i: usize) -> Result<T> {
    serde_json::from_slice(r.get_ref(i)?.as_str()?.as_bytes()).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub fn accounts(db: &Connection) -> Result<Vec<Account>> {
    db.prepare_cached("SELECT data FROM accounts ORDER BY id")?
        .query_map([], |r| read(r, 0))?
        .collect()
}

pub fn account(db: &Connection, id: AccountId) -> Result<Option<Account>> {
    db.prepare_cached("SELECT data FROM accounts WHERE id=?")?
        .query_row([id.0], |r| read(r, 0))
        .optional()
}

pub fn store_account(db: &Connection, a: &Account) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO accounts VALUES (?,?,?,?) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
    )?
    .execute(params![a.id.0, a.engine, a.home, json(a)?])?;
    Ok(())
}

pub fn projects(db: &Connection, id: Option<ProjectId>) -> Result<Vec<Project>> {
    db.prepare_cached(
        "SELECT p.id,p.path,p.name,t.account,t.model,t.effort FROM projects p
      LEFT JOIN threads t ON t.id=(SELECT max(id) FROM threads WHERE project=p.id)
      WHERE ?1 IS NULL OR p.id=?1",
    )?
    .query_map([id.map(|i| i.0)], |r| {
        let config = match r.get::<_, Option<i64>>(3)? {
            Some(account) => Some(Config {
                account: AccountId(account),
                model: r.get(4)?,
                effort: r.get(5)?,
            }),
            None => None,
        };
        Ok(Project {
            id: ProjectId(r.get(0)?),
            path: r.get(1)?,
            name: r.get(2)?,
            config,
        })
    })?
    .collect()
}

fn row(r: &Row<'_>) -> Result<Thread> {
    Ok(Thread {
        id: ThreadId(r.get(0)?),
        project: ProjectId(r.get(1)?),
        title: r.get(2)?,
        config: Config {
            account: AccountId(r.get(3)?),
            model: r.get(4)?,
            effort: r.get(5)?,
        },
        state: read(r, 6)?,
        since: r.get(7)?,
        returned: r.get(8)?,
        unseen: r.get(9)?,
    })
}

const ROWS: &str =
    "SELECT id,project,title,account,model,effort,outcome_state,since,returned,unseen FROM threads";

pub fn threads(db: &Connection) -> Result<Vec<Thread>> {
    db.prepare_cached(ROWS)?.query_map([], row)?.collect()
}

pub fn thread(db: &Connection, id: ThreadId) -> Result<Option<Thread>> {
    db.prepare_cached(&format!("{ROWS} WHERE id=?"))?
        .query_row([id.0], row)
        .optional()
}

pub fn save_thread(db: &Connection, t: &Thread, rest: State) -> Result<()> {
    db.prepare_cached(
        "UPDATE threads SET title=?,account=?,model=?,effort=?,
         outcome_state=?,since=?,returned=?,unseen=? WHERE id=?",
    )?
    .execute(params![
        t.title,
        t.config.account.0,
        t.config.model,
        t.config.effort,
        json(&rest)?,
        t.since,
        t.returned,
        t.unseen,
        t.id.0
    ])?;
    Ok(())
}

pub fn pending(db: &Connection, id: ThreadId) -> Result<Vec<Pending>> {
    db.prepare_cached("SELECT request,text,state FROM pending WHERE thread=? ORDER BY id")?
        .query_map([id.0], |r| {
            Ok(Pending {
                request: RequestId::from_bytes(r.get(0)?),
                text: r.get(1)?,
                state: read(r, 2)?,
            })
        })?
        .collect()
}

pub fn known(db: &Connection, request: RequestId) -> Result<Option<ThreadId>> {
    db.prepare_cached(
        "SELECT thread FROM pending WHERE request=?1
         UNION ALL SELECT thread FROM items WHERE request=?1",
    )?
    .query_row([request.as_bytes()], |r| r.get(0).map(ThreadId))
    .optional()
}

pub fn draft(db: &Connection, place: Place) -> Result<String> {
    db.prepare_cached("SELECT text FROM drafts WHERE place=?")?
        .query_row([json(&place)?], |r| r.get(0))
        .optional()
        .map(Option::unwrap_or_default)
}

pub fn save_draft(db: &Connection, place: Place, text: &str) -> Result<()> {
    if text.is_empty() {
        db.prepare_cached("DELETE FROM drafts WHERE place=?")?
            .execute([json(&place)?])?;
    } else {
        db.prepare_cached("INSERT OR REPLACE INTO drafts VALUES(?,?)")?
            .execute([&json(&place)?, text])?;
    }
    Ok(())
}

#[test]
fn pragmas_and_version_guard() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let db = open(&path).unwrap();
    let mode: String = db
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    for (key, value) in [
        ("user_version", 1),
        ("auto_vacuum", 2),
        ("synchronous", 2),
        ("foreign_keys", 1),
        ("journal_size_limit", 16 * 1024 * 1024),
        ("busy_timeout", 5000),
    ] {
        let n = db
            .pragma_query_value(None, key, |r| r.get::<_, i64>(0))
            .unwrap();
        assert_eq!(n, value, "{key}");
    }
    db.pragma_update(None, "user_version", 999).unwrap();
    drop(db);
    assert!(open(&path).is_err());
}
