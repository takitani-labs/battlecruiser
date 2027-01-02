mod albums;
mod highlights;
mod history;
mod links;
mod outputs;
mod page;
mod quick_replies;
mod sent;
mod subagents;
mod worktree;

use crate::system::{OpenOptionsExt as _, set_mode};
pub(crate) use albums::*;
use bc_engine::system::whole_text;
use bc_proto::*;
pub(crate) use highlights::*;
pub(crate) use history::history;
pub(crate) use links::*;
pub(crate) use outputs::*;
pub(crate) use page::{body, item, page, save_item};
pub(crate) use quick_replies::*;
use rusqlite::{Connection, OptionalExtension, Result, Row, config::DbConfig, params};
pub(crate) use sent::{prompts, sent, update_unsent};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
pub(crate) use subagents::*;
pub(crate) use worktree::{save_elsewhere, save_worktree, taken, worktree};

const MIGRATIONS: &[&str] = &[
    include_str!("db/schema.sql"),
    include_str!("db/pictures.sql"),
    include_str!("db/subagents.sql"),
    include_str!("db/phones.sql"),
    include_str!("db/sessions.sql"),
    include_str!("db/worktree.sql"),
    include_str!("db/drafts.sql"),
    include_str!("db/setup.sql"),
    include_str!("db/outputs.sql"),
    include_str!("db/albums.sql"),
    include_str!("db/continue.sql"),
    include_str!("db/closed.sql"),
    include_str!("db/sent.sql"),
    include_str!("db/ultracode.sql"),
    include_str!("db/features.sql"),
    include_str!("db/push.sql"),
    include_str!("db/highlights.sql"),
    include_str!("db/dictation.sql"),
    include_str!("db/translation.sql"),
    include_str!("db/translation_keep_alive.sql"),
    include_str!("db/quick_replies.sql"),
    include_str!("db/in_worktree.sql"),
    include_str!("db/unsent.sql"),
    include_str!("db/mode.sql"),
    include_str!("db/opened_by.sql"),
    include_str!("db/agent_hint.sql"),
    include_str!("db/links.sql"),
    include_str!("db/links_triage.sql"),
    include_str!("db/snoozed.sql"),
    include_str!("db/teleport.sql"),
    include_str!("db/skills.sql"),
];
pub const VERSION: usize = MIGRATIONS.len();

/// Nothing reads them since there is a table of sessions. The first builds that made that table kept them.
const UNUSED: [&str; 3] = ["engine", "session", "session_account"];

#[cfg(test)]
mod tests;

pub fn open(path: &Path) -> anyhow::Result<Connection> {
    std::fs::File::options()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?;
    set_mode(path, 0o600)?;
    let (mut db, version) = look(path)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    if version == 0 {
        db.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
    }
    let mode =
        db.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;
    anyhow::ensure!(mode.eq_ignore_ascii_case("wal"), "Could not enable WAL");
    db.pragma_update(None, "synchronous", "FULL")?;
    db.pragma_update(None, "journal_size_limit", 16 * 1024 * 1024)?;
    if let Some(backup) = backup(path, version) {
        // SQLite only fills an empty file, and a start that was cut short leaves half a copy.
        std::fs::File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&backup)?;
        db.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
    }
    migrate(&mut db, version, VERSION)?;
    Ok(db)
}

/// Brings the log into the database while others write to it. Only the caller waits for the disk.
pub fn settle(path: &Path) -> Result<()> {
    Connection::open(path)?.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
}

/// The copy of the data of an older build that `open` would leave.
pub fn upgrades(path: &Path) -> anyhow::Result<Option<PathBuf>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let (_, version) = look(path)?;
    Ok(backup(path, version))
}

fn backup(path: &Path, version: usize) -> Option<PathBuf> {
    let is_older = version > 0 && version < VERSION;
    is_older.then(|| path.with_extension(format!("v{version}.bak")))
}

/// Opens it and changes nothing. What this build cannot read is refused.
fn look(path: &Path) -> anyhow::Result<(Connection, usize)> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    // Closing it would empty the log that a killed daemon left into it.
    if path.with_extension("db-wal").try_exists()? {
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    }
    let version = db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize;
    anyhow::ensure!(
        version <= VERSION,
        "a newer battlecruiserd wrote it (version {version}, this one knows {VERSION})"
    );
    let mut own = Connection::open_in_memory()?;
    migrate(&mut own, 0, version)?;
    let (known, mut here) = (columns(&own)?, columns(&db)?);
    let is_unused =
        |(table, name): &(String, String)| table == "threads" && UNUSED.contains(&&**name);
    here.retain(|column| {
        let is_ours = known.iter().any(|(own, _)| *own == column.0);
        known.contains(column) || is_ours && !is_unused(column)
    });
    anyhow::ensure!(
        here == known,
        "another build of battlecruiserd wrote it, and this one does not know its tables"
    );
    Ok((db, version))
}

fn columns(db: &Connection) -> Result<Vec<(String, String)>> {
    let all = "SELECT t.name,c.name FROM pragma_table_list t, pragma_table_info(t.name) c
        WHERE t.schema='main' AND t.name NOT LIKE 'sqlite_%' ORDER BY 1,2";
    let mut all = db.prepare(all)?;
    let all = all.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    all.collect()
}

pub fn migrate(db: &mut Connection, from: usize, to: usize) -> Result<()> {
    db.pragma_update(None, "foreign_keys", "OFF")?;
    for (i, sql) in MIGRATIONS.iter().enumerate().take(to).skip(from) {
        let tx = db.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as u32 + 1)?;
        tx.commit()?;
    }
    db.pragma_update(None, "foreign_keys", "ON")?;
    db.set_prepared_statement_cache_capacity(64);
    Ok(())
}

/// Deletes the conversations that did not arrive whole, or only that of one thread.
pub fn drop_half(db: &Connection, thread: Option<ThreadId>) -> Result<()> {
    for of in [
        "highlights WHERE thread",
        "items WHERE thread",
        "turns WHERE thread",
        "threads WHERE id",
    ] {
        let half = "SELECT id FROM threads WHERE arriving AND (?1 IS NULL OR id=?1)";
        db.execute(
            &format!("DELETE FROM {of} IN ({half})"),
            [thread.map(|t| t.0)],
        )?;
    }
    Ok(())
}

/// Ends what a daemon left open that is gone, and says in which threads. Those in `but` go on.
pub fn recover(db: &mut Connection, now: Millis, but: &[ThreadId]) -> Result<Vec<ThreadId>> {
    let but = json(&but)?;
    let tx = db.transaction()?;
    drop_half(&tx, None)?;
    seed_quick_replies(&tx)?;
    tx.execute(
        "UPDATE items SET ended=?1,status=?2 WHERE ended IS NULL
                AND thread NOT IN (SELECT value FROM json_each(?3))
                AND (NOT json_valid(content)
                    OR content->>'$.tool.outside.thread' IS NULL
                    OR CAST(content->>'$.tool.outside.thread' AS INTEGER) NOT IN (SELECT value FROM json_each(?3)))",
        params![now, json(&Status::Stopped)?, but],
    )?;
    let cut = tx
        .prepare(
            "UPDATE threads SET outcome_state=?2, since=?1, returned=?1, unseen=1
                WHERE id IN (SELECT thread FROM turns WHERE ended IS NULL)
                AND id NOT IN (SELECT value FROM json_each(?3)) RETURNING id",
        )?
        .query_map(params![now, json(&State::Failed)?, but], |r| {
            r.get(0).map(ThreadId)
        })?
        .collect::<Result<_>>()?;
    tx.execute(
        "UPDATE turns SET ended=?1,outcome=?2 WHERE ended IS NULL
                AND thread NOT IN (SELECT value FROM json_each(?3))",
        params![now, json(&Outcome::Failed(Failure::DaemonStopped))?, but],
    )?;
    tx.execute(
        "UPDATE pending SET state=?1 WHERE state=?2
                AND thread NOT IN (SELECT value FROM json_each(?3))",
        params![
            json(&PendingState::Unsure)?,
            json(&PendingState::Waiting)?,
            but
        ],
    )?;
    tx.commit()?;
    Ok(cut)
}

/// The open threads whose last turn ended because a daemon went down, unless the person has seen that.
pub fn interrupted(db: &Connection) -> Result<BTreeSet<ThreadId>> {
    db.prepare(
        "SELECT id FROM threads t WHERE unseen AND closed IS NULL AND NOT arriving
            AND (SELECT outcome FROM turns WHERE thread=t.id ORDER BY id DESC LIMIT 1)=?",
    )?
    .query_map([json(&Outcome::Failed(Failure::DaemonStopped))?], |r| {
        r.get(0).map(ThreadId)
    })?
    .collect()
}

pub fn json<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

pub fn read<T: DeserializeOwned>(r: &Row<'_>, i: usize) -> Result<T> {
    serde_json::from_slice(r.get_ref(i)?.as_str()?.as_bytes()).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub fn off(db: &Connection) -> Result<BTreeSet<Feature>> {
    let mut off = BTreeSet::new();
    let mut names = db.prepare_cached("SELECT name FROM off")?;
    let mut rows = names.query([])?;
    while let Some(row) = rows.next()? {
        // A newer build can know more features and still have the same tables.
        if let Ok(feature) = serde_json::from_str(row.get_ref(0)?.as_str()?) {
            off.insert(feature);
        }
    }
    Ok(off)
}

pub fn agent_hint(db: &Connection) -> Result<AgentHint> {
    db.query_row("SELECT agent_hint FROM setup", [], |row| read(row, 0))
}

/// One for each that this build knows.
pub fn skills(db: &Connection) -> Result<Vec<SkillSetup>> {
    let kept: Vec<serde_json::Value> =
        db.query_row("SELECT skills FROM setup", [], |row| read(row, 0))?;
    // A newer build can know more skills and still have the same tables.
    let mut kept: Vec<SkillSetup> = kept
        .into_iter()
        .filter_map(|setup| serde_json::from_value(setup).ok())
        .filter(|setup: &SkillSetup| setup.check().is_ok())
        .collect();
    let all = Skill::ALL.into_iter();
    Ok(all
        .map(|skill| match kept.iter().position(|s| s.skill == skill) {
            Some(at) => kept.swap_remove(at),
            None => skill.usual(),
        })
        .collect())
}

pub fn dictation(db: &Connection) -> Result<Dictation> {
    db.query_row("SELECT scribe, command FROM setup", [], |row| {
        // A newer build can know more programs and still have the same tables.
        let scribe: Option<String> = row.get(0)?;
        Ok(Dictation {
            scribe: scribe.and_then(|name| serde_json::from_str(&name).ok()),
            command: row.get(1)?,
        })
    })
}

pub fn translation(db: &Connection) -> Result<Translation> {
    db.query_row(
        "SELECT translator, translate_url, translate_model, translate_command, translate_target, translate_dictation, translate_send, translate_keep_alive FROM setup",
        [],
        |row| {
            let translator: Option<String> = row.get(0)?;
            Ok(Translation {
                translator: translator.and_then(|name| serde_json::from_str(&name).ok()),
                ollama_url: row.get(1)?,
                model: row.get(2)?,
                command: row.get(3)?,
                target: row.get(4)?,
                on_dictation: row.get::<_, i64>(5)? != 0,
                on_send: row.get::<_, i64>(6)? != 0,
                keep_alive: row.get::<_, i64>(7)? != 0,
            })
        },
    )
}

pub fn save_translation(db: &Connection, t: &Translation) -> Result<()> {
    let translator = t.translator.map(|kind| json(&kind)).transpose()?;
    db.execute(
        "UPDATE setup SET translator=?, translate_url=?, translate_model=?, translate_command=?, translate_target=?, translate_dictation=?, translate_send=?, translate_keep_alive=?",
        params![
            translator,
            t.ollama_url,
            t.model,
            t.command,
            t.target,
            i64::from(t.on_dictation),
            i64::from(t.on_send),
            i64::from(t.keep_alive),
        ],
    )?;
    Ok(())
}

pub fn search(db: &Connection) -> Result<Option<bool>> {
    db.query_row("SELECT search FROM setup", [], |r| r.get(0))
}

/// Whether new threads start in a worktree, where their project has no choice of its own.
pub fn in_worktrees(db: &Connection) -> Result<bool> {
    db.query_row("SELECT in_worktrees FROM setup", [], |r| r.get(0))
}

pub fn accounts(db: &Connection) -> Result<Vec<Account>> {
    db.prepare_cached("SELECT data FROM accounts ORDER BY id")?
        .query_map([], |r| read(r, 0))?
        .collect()
}

pub fn account_at(db: &Connection, engine: &str, home: &Path) -> Result<Option<AccountId>> {
    db.prepare_cached("SELECT id FROM accounts WHERE engine=? AND home=?")?
        .query_row(params![engine, whole_text(home)], |r| {
            r.get(0).map(AccountId)
        })
        .optional()
}

pub fn account(db: &Connection, id: AccountId) -> Result<Option<Account>> {
    db.prepare_cached("SELECT data FROM accounts WHERE id=?")?
        .query_row([id.0], |r| read(r, 0))
        .optional()
}

/// For each agent of a thread, the account that had its conversation last.
pub fn sessions(db: &Connection, id: ThreadId) -> Result<Vec<AccountId>> {
    db.prepare_cached("SELECT account FROM sessions WHERE thread=? ORDER BY engine")?
        .query_map([id.0], |r| r.get(0).map(AccountId))?
        .collect()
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
        "SELECT p.id,p.path,p.name,t.account,t.model,t.effort,t.ultracode,p.in_worktree,t.mode FROM projects p
      LEFT JOIN threads t ON t.id=(
        SELECT max(id) FROM threads WHERE project=p.id AND NOT arriving AND opened_by IS NULL)
      WHERE ?1 IS NULL OR p.id=?1",
    )?
    .query_map([id.map(|i| i.0)], |r| {
        let config = match r.get::<_, Option<i64>>(3)? {
            Some(account) => Some(Config {
                account: AccountId(account),
                model: r.get(4)?,
                effort: r.get(5)?,
                teleport: None,
                ultracode: r.get(6)?,
                mode: r.get(8)?,
            }),
            None => None,
        };
        Ok(Project {
            id: ProjectId(r.get(0)?),
            path: r.get(1)?,
            name: r.get(2)?,
            config,
            in_worktree: r.get(7)?,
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
            teleport: match r.get_ref(20)? {
                rusqlite::types::ValueRef::Null => None,
                _ => Some(read(r, 20)?),
            },
            ultracode: r.get(13)?,
            mode: r.get(17)?,
        },
        state: read(r, 6)?,
        since: r.get(7)?,
        returned: r.get(8)?,
        unseen: r.get(9)?,
        worktree: worktree::shown(r, 10)?,
        elsewhere: worktree::elsewhere(r, 16)?,
        closed: r.get(12)?,
        snoozed: r.get(19)?,
        highlights: vec![],
        highlights_more: 0,
        suggestion: r
            .get::<_, Option<i64>>(14)?
            .zip(r.get(15)?)
            .map(|(turn, text)| Suggestion {
                turn: TurnId(turn),
                text,
            }),
        opened_by: r.get::<_, Option<i64>>(18)?.map(ThreadId),
        approach: approach(r, 21)?,
    })
}

const ROWS: &str = "SELECT id,project,title,account,model,effort,outcome_state,since,returned,unseen,worktree,cwd,closed,ultracode,suggestion_turn,suggestion_text,elsewhere,mode,opened_by,snoozed,teleport,approach FROM threads";

pub fn threads(db: &Connection) -> Result<Vec<Thread>> {
    let mut rows: Vec<Thread> = db
        .prepare_cached(&format!("{ROWS} WHERE NOT arriving"))?
        .query_map([], row)?
        .collect::<Result<_>>()?;
    let mut by_thread = all_highlights(db)?;
    for t in &mut rows {
        if let Some((list, more)) = by_thread.remove(&t.id) {
            t.highlights = list;
            t.highlights_more = more;
        }
    }
    Ok(rows)
}

pub fn thread(db: &Connection, id: ThreadId) -> Result<Option<Thread>> {
    let Some(mut t) = db
        .prepare_cached(&format!("{ROWS} WHERE id=?"))?
        .query_row([id.0], row)
        .optional()?
    else {
        return Ok(None);
    };
    let (list, more) = highlights(db, id)?;
    t.highlights = list;
    t.highlights_more = more;
    Ok(Some(t))
}

/// Whether its agent can open other threads. One that an agent opened cannot, so that they never multiply by themselves.
pub fn opens(db: &Connection, id: ThreadId) -> Result<bool> {
    if off(db)?.contains(&Feature::Agents) {
        return Ok(false);
    }
    db.prepare_cached("SELECT opened_by IS NULL AND closed IS NULL FROM threads WHERE id=?")?
        .query_row([id.0], |r| r.get(0))
}

pub fn can_prompt(db: &Connection, by: ThreadId, to: ThreadId) -> Result<bool> {
    if by == to || off(db)?.contains(&Feature::Agents) {
        return Ok(false);
    }
    db.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM threads a JOIN threads b ON a.project=b.project
         WHERE a.id=?1 AND b.id=?2 AND a.closed IS NULL AND b.closed IS NULL)",
    )?
    .query_row([by.0, to.0], |r| r.get(0))
}

pub fn opened_by(db: &Connection, id: ThreadId) -> Result<Option<ThreadId>> {
    db.prepare_cached("SELECT opened_by FROM threads WHERE id=?")?
        .query_row([id.0], |r| Ok(r.get::<_, Option<i64>>(0)?.map(ThreadId)))
}

pub fn cwd(db: &Connection, id: ThreadId) -> Result<Option<String>> {
    db.prepare_cached("SELECT cwd FROM threads WHERE id=?")?
        .query_row([id.0], |r| r.get(0))
        .optional()
}

/// Where agents of this thread read or wrote this file, latest first. For a document, also where they had others.
pub fn touched(db: &Connection, id: ThreadId, name: &str) -> Result<[Vec<String>; 2]> {
    if name.is_empty() {
        return Ok(Default::default());
    }
    let is_document = |file: &str| file.ends_with(".md") || file.ends_with(".markdown");
    let document = is_document(name);
    let encoded = json(&name)?;
    let needle = if document {
        ".m"
    } else {
        &encoded[1..encoded.len() - 1]
    };
    let mut calls = db.prepare_cached(
        "SELECT content->>'$.tool.label',content->>'$.tool.detail'
         FROM items WHERE thread=?1 AND instr(content,?2) AND content LIKE '{\"tool\":%'
         AND content->>'$.tool.kind' IN ('read','edit') ORDER BY id DESC",
    )?;
    let mut all = [vec![], vec![]];
    let mut add = |folder: &str, file: &str| {
        let folders = if file == name {
            &mut all[0]
        } else if document && is_document(file) {
            &mut all[1]
        } else {
            return;
        };
        if !folders.iter().any(|f| f == folder) {
            folders.push(folder.to_owned());
        }
    };
    let mut rows = calls.query(params![id.0, needle])?;
    while let Some(row) = rows.next()? {
        let label = row.get_ref(0)?.as_str()?;
        let detail = row.get_ref(1)?.as_str()?;
        if label.ends_with(" files") {
            for path in detail.split(", ") {
                match path.rsplit_once('/') {
                    Some(("", file)) => add("/", file),
                    Some((folder, file)) => add(folder, file),
                    None => add("", path),
                }
            }
        } else if let Some((_, file)) = label.split_once(' ') {
            add(detail, file);
        }
    }
    Ok(all)
}

/// Nothing stands for the usual one, as in every thread from before there were others.
pub fn kept_approach(approach: &Approach) -> Result<Option<String>> {
    (!approach.is_alone()).then(|| json(approach)).transpose()
}

fn approach(r: &Row<'_>, i: usize) -> Result<Approach> {
    // A newer build can know more skills.
    let kept: Option<String> = r.get(i)?;
    Ok(kept
        .and_then(|kept| serde_json::from_str(&kept).ok())
        .unwrap_or_default())
}

pub fn approach_of(db: &Connection, id: ThreadId) -> Result<Approach> {
    db.prepare_cached("SELECT approach FROM threads WHERE id=?")?
        .query_row([id.0], |r| approach(r, 0))
}

pub fn save_thread(db: &Connection, t: &Thread, rest: State) -> Result<()> {
    db.prepare_cached(
        "UPDATE threads SET title=?,account=?,model=?,effort=?,ultracode=?,mode=?,
         outcome_state=?,since=?,returned=?,unseen=?,closed=?,snoozed=?,suggestion_turn=?,suggestion_text=?,approach=? WHERE id=?",
    )?
    .execute(params![
        t.title,
        t.config.account.0,
        t.config.model,
        t.config.effort,
        t.config.ultracode,
        t.config.mode,
        json(&rest)?,
        t.since,
        t.returned,
        t.unseen,
        t.closed,
        t.snoozed,
        t.suggestion.as_ref().map(|s| s.turn.0),
        t.suggestion.as_ref().map(|s| &s.text),
        kept_approach(&t.approach)?,
        t.id.0
    ])?;
    Ok(())
}

fn pending(db: &Connection, id: ThreadId) -> Result<Vec<Pending>> {
    db.prepare_cached("SELECT request,state,text,pictures FROM pending WHERE thread=? ORDER BY id")?
        .query_map([id.0], |r| {
            Ok(Pending {
                request: RequestId::from_bytes(r.get(0)?),
                state: read(r, 1)?,
                prompt: prompt(r, 2)?,
            })
        })?
        .collect()
}

/// What is stored of what goes on in a thread.
pub fn live(db: &Connection, id: ThreadId) -> Result<Live> {
    Ok(Live {
        pending: pending(db, id)?,
        sessions: sessions(db, id)?,
        ..Live::default()
    })
}

pub fn known(db: &Connection, request: RequestId) -> Result<Option<ThreadId>> {
    db.prepare_cached(
        "SELECT thread FROM pending WHERE request=?1
         UNION ALL SELECT thread FROM items WHERE request=?1",
    )?
    .query_row([request.as_bytes()], |r| r.get(0).map(ThreadId))
    .optional()
}

pub fn taken_back(db: &Connection, request: RequestId) -> Result<bool> {
    db.prepare_cached("SELECT 1 FROM taken_back WHERE request=?")?
        .exists([request.as_bytes()])
}

/// Its text and its pictures are two columns, one after the other.
fn prompt(r: &Row<'_>, i: usize) -> Result<Prompt> {
    Ok(Prompt {
        text: r.get(i)?,
        pictures: read(r, i + 1)?,
    })
}

pub fn draft(db: &Connection, place: Place) -> Result<Draft> {
    db.prepare_cached("SELECT text,pictures,worktree FROM drafts WHERE place=?")?
        .query_row([json(&place)?], |r| {
            Ok(Draft {
                prompt: prompt(r, 0)?,
                worktree: r.get(2)?,
            })
        })
        .optional()
        .map(Option::unwrap_or_default)
}

pub fn save_draft(db: &Connection, place: Place, draft: &Draft) -> Result<()> {
    let place = json(&place)?;
    let Draft { prompt, worktree } = draft;
    if prompt.is_empty() {
        db.prepare_cached("DELETE FROM drafts WHERE place=?")?
            .execute([place])?;
    } else {
        db.prepare_cached(
            "INSERT OR REPLACE INTO drafts(place,text,pictures,worktree) VALUES(?,?,?,?)",
        )?
        .execute(params![
            place,
            prompt.text,
            json(&prompt.pictures)?,
            worktree
        ])?;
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
        ("user_version", VERSION as i64),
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

#[test]
fn version_one_keeps_every_item_and_adds_empty_picture_lists() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let mut connection = Connection::open(&path).unwrap();
    let old = connection.transaction().unwrap();
    old.execute_batch(include_str!("db/schema.sql")).unwrap();
    old.execute_batch(
        r#"
        PRAGMA user_version=1;
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','project');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(1,1,'/p','title',1,'"idle"',0,0,0);
        INSERT INTO turns VALUES(2,1,1,0,1,2,'"completed"');
    "#,
    )
    .unwrap();
    let place = Place::Thread(ThreadId(1));
    let request = RequestId::from_u128(9);
    let tricky = "quote \" backslash \\ newline\nNUL \0 and 🍪 {\"user\":\"x\"}";
    old.execute(
        "INSERT INTO drafts VALUES(?,?)",
        params![json(&place).unwrap(), tricky],
    )
    .unwrap();
    old.execute(
        r#"INSERT INTO pending(thread,request,text,state) VALUES(1,?,?,'"waiting"')"#,
        params![request.as_bytes(), tricky],
    )
    .unwrap();

    let contents = [
        Content::Tool(Tool {
            name: "Agent".into(),
            kind: ToolKind::Agent,
            label: "look".into(),
            detail: tricky.into(),
            note: String::new(),
            changed: None,
            outside: None,
        }),
        Content::User(tricky.into()),
        Content::User("".into()),
        Content::Text(tricky.into()),
        Content::Thinking(tricky.into()),
        Content::Notice(Notice::Said {
            warning: false,
            text: tricky.into(),
        }),
    ];
    let mut expected = vec![];
    for parent in [None, Some(3)] {
        for content in &contents {
            let stored = match content {
                Content::User(prompt) => serde_json::json!({"user":prompt.text}).to_string(),
                other => json(other).unwrap(),
            };
            let id = ItemId(3 + expected.len() as i64);
            old.execute(
                r#"INSERT INTO items VALUES(?,1,2,?,NULL,1,2,'"done"',?,'[]')"#,
                params![id.0, parent, stored],
            )
            .unwrap();
            expected.push((id, content, stored));
        }
    }
    old.commit().unwrap();
    drop(connection);
    let backup = path.with_extension("v1.bak");
    std::fs::write(&backup, "half a copy").unwrap();

    let db = open(&path).unwrap();
    assert_eq!(draft(&db, place).unwrap(), Draft::from(tricky));
    assert_eq!(
        pending(&db, ThreadId(1)).unwrap(),
        [Pending {
            request,
            prompt: tricky.into(),
            state: PendingState::Waiting,
        }]
    );
    let old = Connection::open(backup).unwrap();
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    for (id, content, stored) in expected {
        assert_eq!(&item(&db, id).unwrap().unwrap().content, content);
        let original: String = old
            .query_row("SELECT content FROM items WHERE id=?", [id.0], |r| r.get(0))
            .unwrap();
        assert_eq!(original, stored);
    }
}
