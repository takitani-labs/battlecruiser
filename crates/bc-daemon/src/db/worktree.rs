use super::*;
use crate::worktree::Worktree;
use bc_proto::Tree;

/// What the daemon keeps and the folder of the thread are two columns, one after the other.
pub fn shown(r: &Row<'_>, i: usize) -> Result<Option<bc_proto::Worktree>> {
    let Some(kept) = stored(r, i)? else {
        return Ok(None);
    };
    Ok(Some(kept.shown(r.get(i + 1)?)))
}

fn stored(r: &Row<'_>, i: usize) -> Result<Option<Worktree>> {
    match r.get_ref(i)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        _ => read(r, i).map(Some),
    }
}

pub fn elsewhere(r: &Row<'_>, i: usize) -> Result<Option<Tree>> {
    match r.get_ref(i)? {
        rusqlite::types::ValueRef::Null => Ok(None),
        _ => read(r, i).map(Some),
    }
}

pub fn save_elsewhere(db: &Connection, id: ThreadId, tree: Option<&Tree>) -> Result<()> {
    db.prepare_cached("UPDATE threads SET elsewhere=? WHERE id=?")?
        .execute(params![tree.map(json).transpose()?, id.0])?;
    Ok(())
}

/// The folder of the thread, and its worktree if it has one.
pub fn worktree(db: &Connection, id: ThreadId) -> Result<(String, Option<Worktree>)> {
    db.prepare_cached("SELECT cwd,worktree FROM threads WHERE id=?")?
        .query_row([id.0], |r| Ok((r.get(0)?, stored(r, 1)?)))
}

pub fn save_worktree(db: &Connection, id: ThreadId, worktree: &Worktree) -> Result<()> {
    db.prepare_cached("UPDATE threads SET worktree=? WHERE id=?")?
        .execute(params![json(worktree)?, id.0])?;
    Ok(())
}

/// The folders of all worktrees, also of those that were removed.
pub fn taken(db: &Connection) -> Result<Vec<String>> {
    db.prepare_cached("SELECT worktree FROM threads WHERE worktree IS NOT NULL")?
        .query_map([], |r| Ok(read::<Worktree>(r, 0)?.path))?
        .collect()
}

/// As the version before worktrees left it, with threads that rest, wait and failed.
#[test]
fn threads_from_before_are_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let mut old = Connection::open(&path).unwrap();
    let tx = old.transaction().unwrap();
    for migration in &MIGRATIONS[..2] {
        tx.execute_batch(migration).unwrap();
    }
    tx.execute_batch(
        r#"
        PRAGMA user_version=2;
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','project');
        INSERT INTO threads VALUES
            (1,1,'/p','first',1,'opus','high','test','s1',1,'"idle"',10,11,0),
            (2,1,'/p/x','second',1,NULL,NULL,NULL,NULL,NULL,'"failed"',20,21,1),
            (3,1,'/p','third',1,NULL,NULL,'test','s3',1,'{"limited":{"until":5}}',30,31,0);
        INSERT INTO turns VALUES(4,1,1,0,1,2,'"completed"');
        "#,
    )
    .unwrap();
    tx.commit().unwrap();
    drop(old);

    let db = open(&path).unwrap();
    let thread = |id, title: &str, state, since, unseen| Thread {
        id: ThreadId(id),
        project: ProjectId(1),
        title: title.into(),
        config: Config {
            mode: None,
            account: AccountId(1),
            model: (id == 1).then(|| "opus".into()),
            effort: (id == 1).then(|| "high".into()),
            teleport: None,
            ultracode: false,
        },
        state,
        since,
        returned: since + 1,
        unseen,
        worktree: None,
        elsewhere: None,
        closed: None,
        snoozed: None,
        highlights: vec![],
        highlights_more: 0,
        suggestion: None,
        opened_by: None,
        approach: Default::default(),
    };
    let limited = State::Limited { until: Some(5) };
    let expected = [
        thread(1, "first", State::Idle, 10, false),
        thread(2, "second", State::Failed, 20, true),
        thread(3, "third", limited, 30, false),
    ];
    assert_eq!(threads(&db).unwrap(), expected);
    assert_eq!(worktree(&db, ThreadId(2)).unwrap(), ("/p/x".into(), None));
    assert_eq!(taken(&db).unwrap(), [] as [String; 0]);
    let session = "SELECT session FROM sessions WHERE thread=3";
    let session: String = db.query_row(session, [], |r| r.get(0)).unwrap();
    assert_eq!(session, "s3");
}
