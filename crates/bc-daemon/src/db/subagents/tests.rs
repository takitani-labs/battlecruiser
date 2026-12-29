use super::*;

fn version_two(db: &Connection) {
    for sql in &MIGRATIONS[..2] {
        db.execute_batch(sql).unwrap();
    }
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','project');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(1,1,'/p','title',1,'"idle"',0,0,0);
        INSERT INTO turns VALUES(2,1,1,0,1,2,'"completed"');
        UPDATE ids SET reserved=50;
    "#,
    )
    .unwrap();
}

fn number(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn version_two_gets_the_list_of_its_subagents() {
    let mut db = Connection::open_in_memory().unwrap();
    version_two(&db);
    let call = |kind, label: &str, note: &str| {
        json(&Content::Tool(Tool {
            name: "x".into(),
            kind,
            label: label.into(),
            detail: "Explore".into(),
            note: note.into(),
            changed: None,
            outside: None,
        }))
        .unwrap()
    };
    let agent = |title: &str, note: &str| call(ToolKind::Agent, &rows::agent_label(title), note);
    let text = |text: &str| json(&Content::Text(text.into())).unwrap();
    let tricky = "quote \" backslash \\ NUL \0 and 🍪";
    let long = format!(" \n\t{}  \nmore", "é".repeat(200));
    let items = [
        // Its report is only with the call.
        (
            3,
            None,
            "done",
            agent(tricky, "2 calls"),
            vec!["look", tricky],
        ),
        (
            4,
            Some(3),
            "done",
            call(ToolKind::Command, "Say hi", ""),
            vec![],
        ),
        // Of this one only the number of its calls was known.
        (
            5,
            Some(3),
            "done",
            agent("inner", "7 calls"),
            vec!["go", "found"],
        ),
        // It said its report itself.
        (6, None, "done", agent("said", ""), vec!["look", "the end"]),
        (7, Some(6), "done", text(&long), vec![]),
        (
            8,
            None,
            "failed",
            agent("bad", "failed"),
            vec!["look", "It broke"],
        ),
        (
            9,
            Some(8),
            "done",
            text(&format!("{}!", "é".repeat(200))),
            vec![],
        ),
        (10, None, "running", agent("late", ""), vec!["look"]),
        (
            11,
            Some(10),
            "running",
            call(ToolKind::Command, "Wait", ""),
            vec![],
        ),
        (
            12,
            None,
            "done",
            agent("many", "99999999999999999999 calls"),
            vec![],
        ),
        // Not what this program writes.
        (
            13,
            None,
            "done",
            "{\"tool\":half".into(),
            vec!["look", "lost"],
        ),
        (14, Some(12), "done", "{\"tool\":half".into(), vec![]),
        (15, None, "done", text("not a call"), vec![]),
        // Version two did not know that these are subagents. What they came back with is a notice of the agent.
        (
            16,
            None,
            "done",
            call(ToolKind::Other, "Workflow", "").replace("\"x\"", "\"Workflow\""),
            vec!["{}", "Launched"],
        ),
        (
            17,
            None,
            "done",
            call(ToolKind::Other, "Skill", ""),
            vec!["{}", "Completed"],
        ),
        (18, Some(17), "done", agent("of a skill", ""), vec![]),
    ];
    for (id, parent, status, content, bodies) in &items {
        let part = |format| Part {
            format,
            before: 0,
            bytes: 1,
            total: 1,
            file: None,
            picture: None,
        };
        let format = if content.contains("\"kind\":\"other\"") {
            Format::Plain
        } else {
            Format::Markdown
        };
        let parts: Vec<_> = (0..bodies.len()).map(|_| part(format)).collect();
        let ended = (*status != "running").then_some(id * 10);
        db.execute(
            "INSERT INTO items VALUES(?1,1,2,?2,NULL,?1,?3,?4,?5,?6)",
            params![
                id,
                parent,
                ended,
                format!("\"{status}\""),
                content,
                json(&parts).unwrap()
            ],
        )
        .unwrap();
        for (part, body) in bodies.iter().enumerate() {
            db.execute(
                "INSERT INTO bodies VALUES(?,?,?)",
                params![id, part as i64, body],
            )
            .unwrap();
        }
    }
    migrate(&mut db, 2, VERSION).unwrap();

    let all = subagents(&db, ThreadId(1)).unwrap();
    let list: Vec<_> = (all.iter())
        .map(|s| {
            (
                s.id.0,
                s.parent.map(|p| p.0),
                &*s.title,
                s.status,
                s.calls,
                &*s.line,
            )
        })
        .collect();
    // SQLite's functions on text stop there.
    let before_nul = tricky.split('\0').next().unwrap().trim_end();
    let wide = "é".repeat(200);
    let cut = format!("{wide}…");
    assert_eq!(
        list,
        [
            (3, None, tricky, Status::Done, 2, before_nul),
            (5, Some(3), "inner", Status::Done, 7, "found"),
            (6, None, "said", Status::Done, 0, &wide),
            (8, None, "bad", Status::Failed, 0, &cut),
            (10, None, "late", Status::Running, 1, "Wait"),
            (12, None, "many", Status::Done, u32::MAX, ""),
            (16, None, "Workflow", Status::Done, 0, ""),
            (17, None, "Skill", Status::Done, 1, "Agent: of a skill"),
            (18, Some(17), "of a skill", Status::Done, 0, ""),
        ]
    );
    let words = |id: i64| {
        let call = item(&db, ItemId(id)).unwrap().unwrap();
        let page = page_inside(&db, ThreadId(1), &call, i64::MAX, 200, &BTreeMap::new()).unwrap();
        assert!(page.items.iter().all(|i| i.turn == Some(TurnId(id))));
        (page.items.into_iter())
            .map(|i| match i.content {
                Content::User(prompt) => prompt.text,
                Content::Text(text) => text,
                Content::Tool(tool) => tool.label,
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(words(3), ["look", "Say hi", "Agent: inner", tricky]);
    assert_eq!(words(5), ["go", "found"]);
    assert_eq!(words(6), ["look", &long]);
    assert_eq!(words(8).len(), 2);
    assert!(words(16).is_empty());
    let reserved = number(&db, "SELECT reserved FROM ids");
    let newest = number(&db, "SELECT max(id) FROM items");
    assert_eq!((reserved, newest), (52, 52));
}

#[test]
fn an_upgrade_that_was_cut_short_starts_from_the_beginning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let db = Connection::open(&path).unwrap();
    version_two(&db);
    let part = r#"{"format":"markdown","bytes":1,"total":1,"file":null}"#;
    db.execute_batch(&format!(
        r#"
        WITH new(id) AS (VALUES(3),(4),(5)) INSERT INTO items SELECT id,1,2,NULL,NULL,1,2,'"done"',
            '{{"tool":{{"name":"Agent","kind":"agent","label":"","detail":"","note":""}}}}','[{part},{part}]' FROM new;
        INSERT INTO bodies SELECT id,0,'look' FROM items;
        INSERT INTO bodies SELECT id,1,'report' FROM items;
    "#
    ))
    .unwrap();
    // The reports are there by now, and the new ids are taken.
    db.execute_batch(
        "CREATE TRIGGER full BEFORE UPDATE ON items WHEN OLD.id=5 BEGIN SELECT RAISE(FAIL,'full'); END;
         PRAGMA user_version=2;",
    )
    .unwrap();
    let all = "SELECT count(*) FROM items";
    let reserved = "SELECT reserved FROM ids";
    for _ in 0..2 {
        assert!(open(&path).is_err());
        assert_eq!(number(&db, "PRAGMA user_version"), 2);
        assert_eq!((number(&db, all), number(&db, reserved)), (3, 50));
        assert!(db.prepare("SELECT calls FROM items").is_err());
    }
    db.execute_batch("DROP TRIGGER full").unwrap();
    drop(db);
    for _ in 0..2 {
        let db = open(&path).unwrap();
        assert_eq!(number(&db, "PRAGMA user_version"), VERSION as i64);
        assert_eq!((number(&db, all), number(&db, reserved)), (6, 53));
        assert_eq!(subagents(&db, ThreadId(1)).unwrap().len(), 3);
    }
}
