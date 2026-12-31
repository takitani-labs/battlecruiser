use super::*;
use std::collections::BTreeMap;

/// What a daemon of version two wrote that ran four recorded sessions. The names in it are made up.
const WRITTEN: &str = include_str!("tests/version_two.sql");

struct Folder {
    dir: tempfile::TempDir,
}

impl Folder {
    /// A database as a daemon that knew so many migrations leaves it, with `sql` run in it.
    fn of(version: usize, sql: &str) -> Self {
        let folder = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let mut db = Connection::open(folder.path()).unwrap();
        db.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))
            .unwrap();
        migrate(&mut db, 0, version).unwrap();
        db.execute_batch("PRAGMA foreign_keys=OFF; DELETE FROM ids")
            .unwrap();
        db.execute_batch(if sql.is_empty() { WRITTEN } else { sql })
            .unwrap();
        folder
    }

    /// What a daemon that knew so many migrations made of it.
    fn since(version: usize) -> Self {
        let folder = Self::of(2, "");
        let mut db = Connection::open(folder.path()).unwrap();
        migrate(&mut db, 2, version).unwrap();
        folder
    }

    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("state.db")
    }

    fn files(&self) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
        let all = std::fs::read_dir(self.dir.path()).unwrap();
        let all = all.map(|file| file.unwrap().path());
        all.map(|path| (path.clone(), std::fs::read(path).unwrap()))
            .collect()
    }
}

/// These columns of every row, as text.
fn rows(db: &Connection, table: &str, columns: &str) -> Vec<String> {
    let columns = columns.replace(',', ")||'|'||quote(");
    let sql = format!("SELECT quote({columns}) FROM {table} ORDER BY 1");
    let mut all = db.prepare(&sql).unwrap();
    let all = all.query_map([], |r| r.get(0)).unwrap();
    all.map(Result::unwrap).collect()
}

const COLUMNS: &str = "SELECT t.name||'|'||c.cid||'|'||c.name||'|'||c.type||'|'||c.\"notnull\"||'|'
    ||coalesce(c.dflt_value,'')||'|'||c.pk FROM pragma_table_list t, pragma_table_info(t.name) c
    WHERE t.schema='main' ORDER BY 1";
const REST: &str =
    "SELECT type||'|'||name||'|'||tbl_name||'|'||coalesce(sql,'') FROM sqlite_schema ORDER BY 1";

fn shape(db: &Connection) -> Vec<String> {
    [COLUMNS, REST]
        .into_iter()
        .flat_map(|sql| {
            let mut all = db.prepare(sql).unwrap();
            let all = all.query_map([], |r| r.get(0)).unwrap();
            all.map(Result::unwrap).collect::<Vec<String>>()
        })
        .collect()
}

#[test]
fn an_upgrade_leaves_every_feature_on() {
    let old = Folder::since(14);
    let db = open(&old.path()).unwrap();
    assert!(off(&db).unwrap().is_empty());
}

#[test]
fn an_upgraded_database_is_like_a_new_one() {
    let new = tempfile::tempdir().unwrap();
    let new = shape(&open(&new.path().join("state.db")).unwrap());
    assert!(new.len() > 50, "{new:#?}");
    for version in 2..VERSION {
        let old = Folder::since(version);
        assert_eq!(shape(&open(&old.path()).unwrap()), new, "{version}");
    }
}

#[test]
fn turns_are_as_before_but_need_no_account() {
    let new = |sql: &&str| sql.contains("all_turns");
    let before = MIGRATIONS.iter().position(new).unwrap();
    let folder = Folder::since(before);
    let mut db = Connection::open(folder.path()).unwrap();
    let old = shape(&db);
    migrate(&mut db, before, before + 1).unwrap();
    let new = shape(&db);
    let of = |all: &[String], than: &[String]| -> Vec<String> {
        let only = all.iter().filter(|line| !than.contains(line));
        // How it was written says nothing.
        let plain = |line: &String| line.split_whitespace().collect::<Vec<_>>().join(" ");
        only.map(|line| {
            plain(line)
                .replace('"', "")
                .replace("( ", "(")
                .replace(" )", ")")
        })
        .collect()
    };
    let [gone, came] = [of(&old, &new), of(&new, &old)];
    let turns = |all: &[String]| -> Vec<String> {
        let all = all.iter().filter(|line| line.contains("turns"));
        all.cloned().collect()
    };
    let without = |line: String| {
        let line = line.replace("|account|INTEGER|1|", "|account|INTEGER|0|");
        line.replace("account INTEGER NOT NULL", "account INTEGER")
    };
    let [was, is] = [turns(&gone), turns(&came)];
    assert_eq!(was.len(), 2, "{was:#?}");
    assert_eq!(was.into_iter().map(without).collect::<Vec<_>>(), is);
    let others = |all: &[String]| all.len() - 2;
    // Two tables have one column more.
    assert_eq!((others(&gone), others(&came)), (2, 4), "{came:#?}");
}

/// What was in every table before an upgrade from `version`, and the database after it.
fn upgraded(version: usize) -> Connection {
    let old = Folder::since(version);
    let before = Connection::open(old.path()).unwrap();
    let mut tables = BTreeMap::<String, String>::new();
    for (table, column) in columns(&before).unwrap() {
        if table != "threads" || !UNUSED.contains(&&*column) {
            let columns = tables.entry(table).or_default();
            *columns += if columns.is_empty() { "" } else { "," };
            *columns += &column;
        }
    }
    let in_threads = columns(&before)
        .unwrap()
        .contains(&("threads".into(), "session".into()));
    let sessions = match in_threads {
        true => {
            "(SELECT id thread,engine,session,session_account account FROM threads WHERE session IS NOT NULL)"
        }
        false => "sessions",
    };
    let sessions = rows(&before, sessions, "thread,engine,session,account");
    assert_eq!(sessions.len(), 4);
    let all: Vec<_> = tables
        .iter()
        .map(|(table, columns)| rows(&before, table, columns))
        .collect();
    drop(before);
    let db = open(&old.path()).unwrap();
    assert_eq!(
        rows(&db, "sessions", "thread,engine,session,account"),
        sessions
    );
    for ((table, columns), was) in tables.iter().zip(all) {
        let is = rows(&db, table, columns);
        // The reports of its subagents become items, with the next ids.
        let grows = version == 2 && matches!(&**table, "items" | "ids");
        // The models of its accounts say whether they have ultracode.
        let says_more = table == "accounts";
        assert!(grows || says_more || is == was, "{table}");
        assert!(table == "ids" || says_more || was.iter().all(|row| is.contains(row)));
    }
    db
}

#[test]
fn an_upgrade_changes_nothing_that_was_there() {
    for version in 2..VERSION {
        let db = upgraded(version);
        let config = |id| thread(&db, ThreadId(id)).unwrap().unwrap().config;
        let chosen = |model: Option<&str>, effort: Option<&str>, account| Config {
            mode: None,
            account: AccountId(account),
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            teleport: None,
            ultracode: false,
        };
        assert_eq!(config(1), chosen(Some("opus"), Some("high"), 2));
        assert_eq!(config(12), chosen(Some("sonnet"), Some("low"), 1));
        let titles: Vec<_> = threads(&db).unwrap().into_iter().map(|t| t.title).collect();
        let said = "Read \"it\" \\ and say é 🍪";
        assert_eq!(
            titles,
            ["Links of the new pages", said, "And this", "Try this"]
        );
        let kept = draft(&db, Place::Thread(ThreadId(8))).unwrap().prompt;
        assert_eq!(kept.text, "not sent yet\nsecond \"line\"");
        assert_eq!(kept.pictures.len(), 1);
        assert_eq!(accounts(&db).unwrap().len(), 2);
        assert_eq!(projects(&db, None).unwrap().len(), 2);
        let agents = |id| subagents(&db, ThreadId(id)).unwrap().len();
        assert_eq!([1, 8, 12, 15].map(agents), [3, 0, 0, 1]);
    }
}

#[test]
fn an_upgrade_says_which_models_have_ultracode() {
    let folder = Folder::since(13);
    let models = |db: &Connection, id: usize| accounts(db).unwrap()[id].models.clone();
    let before = Connection::open(folder.path()).unwrap();
    let old = models(&before, 0);
    assert_eq!(old.len(), 4);
    assert!(old.iter().all(|m| !m.ultracode));
    let set = |engine: &str, models: &str| {
        let sql = "UPDATE accounts SET engine=?,data=json_set(data,'$.models',json(?)) WHERE id=2";
        before.execute(sql, [engine, models]).unwrap();
    };
    let two = r#"[{"id":"a","name":"A","efforts":["high","max"]},{"id":"b","name":"B","efforts":["xhigh"]}]"#;
    for (engine, list, has) in [
        ("claude", two, &[false, true][..]),
        ("claude", "[]", &[]),
        ("codex", two, &[false, false]),
    ] {
        set(engine, list);
        let copy = Folder {
            dir: tempfile::tempdir().unwrap(),
        };
        before
            .execute("VACUUM INTO ?1", [copy.path().to_string_lossy()])
            .unwrap();
        let db = open(&copy.path()).unwrap();
        let expected = old.iter().cloned().map(|m| Model {
            ultracode: true,
            ..m
        });
        assert_eq!(models(&db, 0), expected.collect::<Vec<_>>());
        let found: Vec<_> = models(&db, 1).iter().map(|m| m.ultracode).collect();
        assert_eq!(found, has, "{engine} {list}");
        let ids: Vec<_> = models(&db, 1).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["a", "b"][..has.len()]);
        assert!(threads(&db).unwrap().iter().all(|t| !t.config.ultracode));
    }
}

#[test]
fn what_another_build_wrote_is_refused_and_stays_as_it_was() {
    // Builds with phones, more agents or worktrees, and without the list of subagents, counted to three as well.
    let two = include_str!("tests/version_two.sql");
    let [phones, agents, worktrees] = [
        include_str!("phones.sql"),
        include_str!("sessions.sql"),
        include_str!("worktree.sql"),
    ]
    .map(|third| format!("{two}{third}PRAGMA user_version=3"));
    let missing = "DROP INDEX items_subagents; ALTER TABLE items DROP COLUMN line";
    let newer = format!("PRAGMA user_version={}", VERSION + 1);
    for (version, sql, why) in [
        (2, &*phones, "another build"),
        (2, &agents, "another build"),
        (2, &worktrees, "another build"),
        (VERSION, missing, "another build"),
        (VERSION, &newer, "a newer battlecruiserd"),
    ] {
        let folder = Folder::of(version, sql);
        // One whose daemon was killed has a part of it beside the file.
        for killed in [false, true] {
            let db = Connection::open(folder.path()).unwrap();
            db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, killed)
                .unwrap();
            db.execute_batch("INSERT INTO ids VALUES(7)").unwrap();
            drop(db);
            let mut before = folder.files();
            assert_eq!(before.len(), if killed { 3 } else { 1 });
            for result in [
                open(&folder.path()).map(|_| ()),
                upgrades(&folder.path()).map(|_| ()),
            ] {
                let error = result.unwrap_err().to_string();
                assert!(error.starts_with(why), "{error}");
            }
            let mut after = folder.files();
            // Whoever reads the log makes its index anew.
            let index = folder.path().with_extension("db-shm");
            for files in [&mut before, &mut after] {
                files.remove(&index);
            }
            assert!(before == after, "{sql}: it changed something");
        }
    }
}

#[test]
fn every_table_and_every_column_has_to_be_there() {
    let folder = Folder::since(VERSION);
    let db = Connection::open(folder.path()).unwrap();
    let all = columns(&db).unwrap();
    assert!(all.len() > 60, "{all:?}");
    let tables: std::collections::BTreeSet<_> = all.iter().map(|(table, _)| table).collect();
    let renamed = |from: &str, to: &str| format!("ALTER TABLE {from} RENAME TO {to}");
    let mut changes: Vec<_> = (tables.iter())
        .map(|table| (renamed(table, "gone"), renamed("gone", table)))
        .collect();
    changes.extend(all.iter().map(|(table, column)| {
        let renamed =
            |from: &str, to: &str| format!("ALTER TABLE {table} RENAME COLUMN {from} TO {to}");
        (renamed(column, "gone"), renamed("gone", column))
    }));
    for (change, back) in changes {
        db.execute_batch(&change).unwrap();
        let error = open(&folder.path()).unwrap_err().to_string();
        assert!(error.starts_with("another build"), "{change}: {error}");
        db.execute_batch(&back).unwrap();
        assert_eq!(upgrades(&folder.path()).unwrap(), None);
    }
}

#[test]
fn a_table_of_somebody_else_is_left_alone() {
    let folder = Folder::of(
        2,
        "CREATE TABLE _tool (seq INTEGER); INSERT INTO _tool VALUES(1)",
    );
    let db = open(&folder.path()).unwrap();
    assert_eq!(rows(&db, "_tool", "seq"), ["1"]);
}

#[test]
fn columns_that_nothing_reads_any_more_may_be_there() {
    // What the builds left that had the table of sessions and did not drop them.
    let left =
        "ALTER TABLE threads ADD COLUMN engine TEXT; ALTER TABLE threads ADD COLUMN session TEXT;
        ALTER TABLE threads ADD COLUMN session_account INTEGER REFERENCES accounts;
        UPDATE threads SET (engine,session,session_account)=
            (SELECT engine,session,account FROM sessions WHERE thread=threads.id);
        CREATE UNIQUE INDEX threads_session ON threads(engine, session) WHERE session IS NOT NULL";
    let before_sessions = 4;
    for version in before_sessions..=VERSION {
        let folder = Folder::since(version);
        let db = Connection::open(folder.path()).unwrap();
        if version == before_sessions {
            db.execute_batch("ALTER TABLE threads DROP COLUMN session_account")
                .unwrap();
            assert!(open(&folder.path()).is_err(), "they are read here");
            continue;
        }
        db.execute_batch(left).unwrap();
        let old = rows(&db, "threads", "id,engine,session,session_account");
        drop(db);
        let db = open(&folder.path()).unwrap();
        assert_eq!(
            rows(&db, "threads", "id,engine,session,session_account"),
            old
        );
        assert_eq!(threads(&db).unwrap().len(), 4);
        assert_eq!(sessions(&db, ThreadId(1)).unwrap(), [AccountId(2)]);
    }
}

#[test]
fn an_upgrade_is_known_before_it_happens() {
    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().join("state.db");
    assert_eq!(upgrades(&path).unwrap(), None);
    assert!(!path.exists());
    for version in 2..=VERSION {
        let folder = Folder::since(version);
        let before = folder.files();
        let backup = upgrades(&folder.path()).unwrap();
        assert!(folder.files() == before, "{version}");
        assert_eq!(backup.is_some(), version < VERSION, "{version}");
        open(&folder.path()).unwrap();
        let left = folder
            .files()
            .into_keys()
            .find(|path| path.extension().unwrap() == "bak");
        assert_eq!(left, backup);
        assert_eq!(upgrades(&folder.path()).unwrap(), None);
    }
}

#[test]
fn only_an_upgrade_with_accounts_enables_search() {
    let choosing = 1 + MIGRATIONS
        .iter()
        .position(|sql| sql.contains("setup"))
        .unwrap();
    for version in 1..choosing {
        for used in [false, true] {
            let mut db = Connection::open_in_memory().unwrap();
            migrate(&mut db, 0, version).unwrap();
            if used {
                let old =
                    r#"{"id":1,"engine":"test","name":"a","home":"/a","present":true,"models":[]}"#;
                db.execute("INSERT INTO accounts VALUES(1,'test','/a',?)", [old])
                    .unwrap();
            }
            migrate(&mut db, version, VERSION).unwrap();
            assert_eq!(search(&db).unwrap(), used.then_some(true));
            assert_eq!(
                accounts(&db).unwrap().iter().filter(|a| a.in_use()).count(),
                usize::from(used)
            );
        }
    }
}
