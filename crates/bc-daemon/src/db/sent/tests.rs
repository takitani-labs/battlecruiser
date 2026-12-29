use super::*;
use rusqlite::StatementStatus;

/// Two projects. The first one has the threads 1 to 3, the second has 4.
fn threads() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, 0, VERSION).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','one'),(2,'/q','two');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(1,1,'/p','a',1,'"idle"',0,0,0),(2,1,'/p','b',1,'"idle"',0,0,0),
                (3,1,'/p','c',1,'"idle"',0,0,0),(4,2,'/q','d',1,'"idle"',0,0,0);
    "#,
    )
    .unwrap();
    db
}

fn stored(db: &Connection, id: i64, thread: i64, parent: Option<i64>, content: &str) {
    let sql = "INSERT INTO items(id,thread,parent,at,ended,status,content,parts)
        VALUES(?,?,?,0,0,'\"done\"',?,'[]')";
    db.execute(sql, params![id, thread, parent, content])
        .unwrap();
}

fn said(db: &Connection, id: i64, thread: i64, text: &str) {
    let content = json(&Content::User(text.into())).unwrap();
    stored(db, id, thread, None, &content);
}

fn waits(db: &Connection, thread: i64, text: &str) {
    let sql = "INSERT INTO pending(thread,request,text,state) VALUES(?,?,?,'\"waiting\"')";
    let request = RequestId::new_v4();
    db.execute(sql, params![thread, request.as_bytes(), text])
        .unwrap();
}

/// Page after page, with how many each one had.
fn walk(db: &Connection, place: Place) -> (Vec<String>, Vec<usize>) {
    let (mut all, mut pages, mut after) = (vec![], vec![], None);
    loop {
        let page = sent(db, place, after).unwrap();
        pages.push(page.prompts.len());
        all.extend(page.prompts.into_iter().map(|p| p.text));
        after = page.more;
        if after.is_none() {
            return (all, pages);
        }
    }
}

fn thread(id: i64) -> Place {
    Place::Thread(ThreadId(id))
}

#[test]
fn a_thread_comes_before_the_others_of_its_project() {
    let db = threads();
    for (id, thread, text) in [
        (10, 1, "first"),
        (11, 2, "elsewhere"),
        (12, 1, "second"),
        (13, 4, "another project"),
        (14, 3, "elsewhere later"),
    ] {
        said(&db, id, thread, text);
    }
    waits(&db, 1, "not read yet");
    waits(&db, 1, "nor this");
    waits(&db, 2, "nor that elsewhere");
    let own = ["nor this", "not read yet", "second", "first"];
    let others = ["nor that elsewhere", "elsewhere later", "elsewhere"];
    assert_eq!(walk(&db, thread(1)).0, [&own[..], &others[..]].concat());
    let project = [
        "nor that elsewhere",
        "nor this",
        "not read yet",
        "elsewhere later",
        "second",
        "elsewhere",
        "first",
    ];
    assert_eq!(walk(&db, Place::NewIn(ProjectId(1))).0, project);
    assert_eq!(walk(&db, thread(4)).0, ["another project"]);
    assert_eq!(walk(&db, thread(99)), (vec![], vec![0]));
}

#[test]
fn only_what_people_wrote_counts() {
    let db = threads();
    let text = json(&Content::Text("an answer".into())).unwrap();
    let task = json(&Content::User("for a subagent".into())).unwrap();
    stored(&db, 10, 1, None, &text);
    said(&db, 11, 1, "mine");
    stored(&db, 12, 1, Some(10), &task);
    // Not what this program writes.
    stored(&db, 13, 1, None, "{\"user\":half");
    said(&db, 14, 2, "half an old conversation");
    db.execute("UPDATE threads SET arriving=1 WHERE id=2", [])
        .unwrap();
    assert_eq!(walk(&db, thread(1)).0, ["mine"]);
}

#[test]
fn every_message_comes_once_however_many_there_are() {
    let db = threads();
    let count = 2 * PAGE as i64 + 7;
    for id in 1..=count {
        said(&db, id, 1 + id % 3, &id.to_string());
    }
    let newest = (1..=count).rev();
    let (own, others): (Vec<_>, Vec<_>) = newest.partition(|id| id % 3 == 0);
    let expected: Vec<_> = own.iter().chain(&others).map(i64::to_string).collect();
    assert_eq!(walk(&db, thread(1)), (expected, vec![PAGE, PAGE, 7]));

    let db = threads();
    let long = "a".repeat(PAGE_BYTES * 2 / 3);
    for id in 1..=5 {
        said(&db, id, 1, &long);
    }
    let (all, pages) = walk(&db, thread(1));
    assert_eq!((all.len(), pages), (5, vec![2, 2, 1]));
}

#[test]
fn what_the_agents_did_costs_it_nothing() {
    let steps = |items: i64| {
        let db = threads();
        db.execute(
            "WITH RECURSIVE n(id) AS (VALUES(1000) UNION ALL SELECT id+1 FROM n WHERE id<?1)
             INSERT INTO items(id,thread,at,ended,status,content,parts)
             SELECT id,1+id%3,0,0,'\"done\"','{\"text\":\"some words\"}','[]' FROM n",
            [1000 + items],
        )
        .unwrap();
        for id in 1..=300 {
            said(&db, id, 1 + id % 3, "words");
        }
        let of = params![None::<i64>, 1, u8::MAX, 0, PAGE as i64];
        let mut read = db.prepare(LIST).unwrap();
        assert_eq!(read.query_map(of, |_| Ok(())).unwrap().count(), PAGE);
        read.get_status(StatementStatus::VmStep)
    };
    assert_eq!(steps(1000), steps(100_000));
}

#[test]
fn unreadable_pictures_cost_only_their_own_unsent_row() {
    let db = threads();
    said(&db, 1, 1, "sent");
    db.execute_batch(
        "INSERT INTO unsent VALUES
            (2,1,1,0,'keep','[]'),
            (3,1,1,0,'broken','['),
            (4,1,1,0,'remove','[]')",
    )
    .unwrap();
    let removed = update_unsent(&db, ProjectId(1), Some(ThreadId(1)), &"remove".into(), None);
    assert_eq!(removed.unwrap(), [ItemId(4)]);
    assert_eq!(walk(&db, thread(1)).0, ["keep", "sent"]);
    let page = prompts(&db, ThreadId(1), None).unwrap();
    let ids: Vec<_> = page.entries.iter().map(|e| e.id).collect();
    assert_eq!(ids, [ItemId(2), ItemId(1)]);
}

#[test]
fn both_lists_page_through_items_and_unsent_prompts_without_gaps() {
    let db = threads();
    for id in 1..=147 {
        if id % 2 == 0 {
            said(&db, id, 1, &id.to_string());
        } else {
            update_unsent(
                &db,
                ProjectId(1),
                Some(ThreadId(1)),
                &Prompt::from(id.to_string()),
                Some((ItemId(id), id)),
            )
            .unwrap();
        }
    }
    let big = "á".repeat(PAGE_BYTES / 2);
    update_unsent(
        &db,
        ProjectId(1),
        Some(ThreadId(1)),
        &Prompt::from(big.clone()),
        Some((ItemId(148), 148)),
    )
    .unwrap();
    said(&db, 149, 2, "elsewhere");
    said(&db, 150, 4, "another project");
    let inside = json(&Content::User("subagent".into())).unwrap();
    stored(&db, 151, 1, Some(149), &inside);
    update_unsent(
        &db,
        ProjectId(1),
        None,
        &"new thread".into(),
        Some((ItemId(152), 152)),
    )
    .unwrap();
    waits(&db, 1, "waiting");
    let (sent, pages) = walk(&db, thread(1));
    assert_eq!(pages, [2, 50, 50, 49]);
    assert_eq!(sent[0], "waiting");
    assert_eq!(sent[1], big);
    assert_eq!(&sent[149..], ["new thread", "elsewhere"]);
    assert_eq!(
        &walk(&db, Place::NewIn(ProjectId(1))).0[..4],
        ["new thread", "waiting", "elsewhere", &big]
    );
    let mut before = None;
    let mut rows = vec![];
    for size in [1, 50, 50, 47] {
        let page = prompts(&db, ThreadId(1), before).unwrap();
        assert_eq!(page.entries.len(), size);
        rows.extend(page.entries);
        before = page.more;
    }
    assert_eq!(before, None);
    assert_eq!(rows[0].prompt.text, big);
    for (n, row) in rows.iter().enumerate() {
        assert_eq!(row.id.0, 148 - n as i64);
        assert_eq!(row.prompt.text, sent[n + 1]);
        assert_eq!(row.unsent, n == 0 || n % 2 == 1);
    }
}
