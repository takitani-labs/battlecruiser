use super::*;
use rusqlite::StatementStatus;

fn thread(version: usize) -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, 0, version).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','project');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(1,1,'/p','title',1,'"idle"',0,0,0);
    "#,
    )
    .unwrap();
    db
}

fn picture(n: u8) -> Picture {
    Picture {
        id: PictureId([n; 32]),
        width: 1280,
        height: 800,
        bytes: 112_000,
    }
}

fn turn(db: &Connection, id: i64, by_agent: bool) {
    let sql = "INSERT INTO turns(id,thread,account,by_agent,at) VALUES(?1,1,1,?2,?1*10)";
    db.execute("UPDATE turns SET ended=0", []).unwrap();
    db.execute(sql, params![id, by_agent]).unwrap();
}

#[test]
fn an_upgrade_lists_what_people_sent_before() {
    let albums = crate::db::MIGRATIONS
        .iter()
        .position(|sql| sql.contains("ADD COLUMN album"))
        .unwrap();
    for version in 7..=albums {
        upgrade(version);
    }
}

fn upgrade(version: usize) {
    let mut db = thread(version);
    let item = |id: i64, turn: Option<i64>, content: &str| {
        let sql = "INSERT INTO items(id,thread,turn,at,ended,status,content,parts) VALUES(?1,1,?2,?1*10,0,'\"done\"',?3,'[]')";
        db.execute(sql, params![id, turn, content]).unwrap();
    };
    let user = |text: &str, pictures: &[u8]| {
        let pictures = pictures.iter().copied().map(picture).collect();
        let text = text.into();
        json(&Content::User(Prompt { text, pictures })).unwrap()
    };
    let long = "é".repeat(300);
    turn(&db, 1, false);
    item(2, Some(1), &user("only words", &[]));
    item(
        3,
        Some(1),
        &user("\n \t compare \"these\" \\ 🍪  \nmore", &[1, 2]),
    );
    turn(&db, 4, false);
    item(5, Some(4), &user(&long, &[3]));
    turn(&db, 6, false);
    item(7, Some(6), &user("", &[4]));
    turn(&db, 8, true);
    item(9, Some(8), &user("in between", &[5]));
    // Not what this program writes.
    item(10, Some(8), "{\"user\":half");
    item(11, Some(8), "{\"user\":\"old\"}");
    migrate(&mut db, version, VERSION).unwrap();

    let all = albums(&db, ThreadId(1)).unwrap();
    let expected = |id: i64, turn: i64, title: Option<&str>, pictures: &[u8]| Album {
        item: ItemId(id),
        subagent: None,
        at: id * 10,
        call: None,
        tool: None,
        turn: Some(Heading {
            id: TurnId(turn),
            at: turn * 10,
            title: title.map(str::to_owned),
        }),
        looks: pictures.iter().map(|n| picture(*n).into()).collect(),
    };
    let cut = format!("{}…", "é".repeat(200));
    assert_eq!(
        all,
        [
            expected(3, 1, Some("only words"), &[1, 2]),
            expected(5, 4, Some(&cut), &[3]),
            expected(7, 6, Some(""), &[4]),
            expected(9, 8, None, &[5]),
        ]
    );
    // It is what this build writes itself.
    for album in all {
        let turn = heading(&db, ThreadId(1), album.item).unwrap();
        assert_eq!(turn, album.turn);
        assert!(!save_album(&db, album.item, Some(&album)).unwrap());
    }
}

/// A thread of so many items, evenly mixed with 1,000 that have a picture.
fn long(items: i64) -> Connection {
    let db = thread(VERSION);
    turn(&db, 1, false);
    let album = |id| Album {
        item: ItemId(id),
        subagent: None,
        at: 5,
        call: Some("Read screenshot.png".into()),
        tool: Some("Read".into()),
        turn: Some(Heading {
            id: TurnId(1),
            at: 1,
            title: Some("Look at the settings in both themes".into()),
        }),
        looks: vec![picture(1).into()],
    };
    db.execute(
        "WITH RECURSIVE n(id) AS (VALUES(2) UNION ALL SELECT id+1 FROM n WHERE id<?1+1)
         INSERT INTO items(id,thread,turn,at,ended,status,content,parts)
         SELECT id,1,1,0,0,'\"done\"','{\"text\":\"some words\"}','[]' FROM n",
        [items],
    )
    .unwrap();
    db.execute_batch("BEGIN").unwrap();
    for n in 0..1000 {
        let id = 2 + n * (items / 1000);
        assert!(save_album(&db, ItemId(id), Some(&album(id))).unwrap());
    }
    db.execute_batch("COMMIT").unwrap();
    db
}

#[test]
fn the_list_does_not_take_longer_in_a_longer_thread() {
    let steps = |items| {
        let db = long(items);
        let start = std::time::Instant::now();
        assert_eq!(albums(&db, ThreadId(1)).unwrap().len(), 1000);
        eprintln!("1000 pictures of {items} items in {:?}", start.elapsed());
        let mut read = db.prepare(LIST).unwrap();
        assert_eq!(read.query_map([1], |_| Ok(())).unwrap().count(), 1000);
        let plan: String = db
            .query_row(&format!("EXPLAIN QUERY PLAN {LIST}"), [1], |r| r.get(3))
            .unwrap();
        assert!(plan.contains("COVERING INDEX items_albums"), "{plan}");
        read.get_status(StatementStatus::VmStep)
    };
    assert_eq!(steps(1000), steps(100_000));
}
