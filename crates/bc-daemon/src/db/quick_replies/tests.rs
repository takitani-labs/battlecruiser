use super::*;

fn database() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, 0, VERSION).unwrap();
    db
}

#[test]
fn only_short_plain_messages_are_learned() {
    let normalize = |s: &str| normalize_quick_reply(&s.into());
    assert_eq!(
        normalize("  Faça\t ISSO !?  "),
        Some(("faça isso".into(), "Faça ISSO !?".into()))
    );
    assert!(normalize(&"é".repeat(60)).is_some());
    assert!(normalize("a b c d e f g h").is_some());
    for bad in [
        "",
        " ... ",
        "a b c d e f g h i",
        &"a".repeat(61),
        "line\n",
        "line\rbreak",
        "[Image #1] go",
        "see [Tab #1 test]",
        "[Tab  #7 Report]",
        "[Image  #1]",
        "code ```",
        "http://a",
        "go https://b",
        " /start",
        "read ~/a",
        "read /etc/passwd",
        "read src/lib.rs",
    ] {
        assert_eq!(normalize(bad), None, "{bad:?}");
    }
    let mut prompt: Prompt = "look".into();
    prompt.pictures.push(Picture {
        id: PictureId([0; 32]),
        width: 2,
        height: 2,
        bytes: 1,
    });
    assert!(normalize_quick_reply(&prompt).is_none());
}

#[test]
fn combines_frequency_age_and_local_usage_then_pins_and_hides() {
    let db = database();
    let now = 365 * 86_400_000_i64;
    let record = |p, text: &str, at| {
        assert!(record_quick_reply(&db, ProjectId(p), &text.into(), at).unwrap());
    };
    let texts = |project| {
        list_quick_replies(&db, project, now)
            .unwrap()
            .into_iter()
            .map(|r| r.text)
            .collect::<Vec<_>>()
    };
    let here = Some(ProjectId(1));
    for _ in 0..2 {
        record(1, "Local!", now - 1000);
        record(2, "Global", now);
    }
    for _ in 0..4 {
        record(2, "Old", 0);
    }
    record(1, "Once", now);
    assert_eq!(texts(None), ["Global", "Local!", "Old"]);
    assert_eq!(texts(here), ["Local!", "Global", "Old"]);
    record(2, "LOCAL", now);
    assert_eq!(texts(here), ["Local!", "Global", "Old"]);
    assert_eq!(texts(None), ["LOCAL", "Global", "Old"]);
    change_quick_reply(&db, "once", QuickReplyAction::Pin).unwrap();
    change_quick_reply(&db, "old", QuickReplyAction::Pin).unwrap();
    assert_eq!(texts(here), ["Once", "Old", "Local!", "Global"]);
    change_quick_reply(&db, "once", QuickReplyAction::Unpin).unwrap();
    change_quick_reply(&db, "old", QuickReplyAction::Hide).unwrap();
    record(1, "old!", now);
    assert_eq!(texts(here), ["Local!", "Global"]);
    db.execute(
        "UPDATE quick_replies SET hidden=1 WHERE project=1 AND norm='local'",
        [],
    )
    .unwrap();
    assert_eq!(texts(here), ["Global"]);
    assert_eq!(texts(None), ["LOCAL", "Global"]);
}

#[test]
fn six_best_are_stable_even_with_thousands_of_ties() {
    let db = database();
    for i in 0..3000 {
        for _ in 0..2 {
            record_quick_reply(&db, ProjectId(3), &format!("reply {i:04}").into(), 500).unwrap();
        }
    }
    let replies = list_quick_replies(&db, Some(ProjectId(3)), 0).unwrap();
    assert_eq!(replies.len(), 6);
    for (i, r) in replies.iter().enumerate() {
        assert_eq!(r.norm, format!("reply {i:04}"));
    }
}

#[test]
fn pin_and_hide_replace_each_other_for_every_project() {
    let db = database();
    record_quick_reply(&db, ProjectId(1), &"Go".into(), 1).unwrap();
    for (action, pinned, hidden) in [
        (QuickReplyAction::Pin, true, false),
        (QuickReplyAction::Hide, false, true),
        (QuickReplyAction::Pin, true, false),
    ] {
        change_quick_reply(&db, "go", action).unwrap();
        let count: i64 = db
            .query_row(
                "SELECT count(*) FROM quick_replies WHERE pinned=? AND hidden=?",
                [pinned, hidden],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2, "{action:?}");
    }
}

#[test]
fn backfill_reads_recent_items_without_sorting() {
    let db = database();
    let mut plan = db
        .prepare(&format!("EXPLAIN QUERY PLAN {RECENT_MESSAGES}"))
        .unwrap();
    for detail in plan.query_map([], |r| r.get::<_, String>(3)).unwrap() {
        let detail = detail.unwrap();
        assert!(!detail.contains("USE TEMP B-TREE"), "{detail}");
    }
}

#[test]
fn upgrade_seeds_only_the_latest_two_thousand_top_level_messages_once() {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, 0, VERSION - 1).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','one');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen,arriving)
            VALUES(1,1,'/p','a',1,'"idle"',0,0,0,0),(2,1,'/p','b',1,'"idle"',0,0,0,1);
        WITH RECURSIVE series(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM series WHERE i<2004)
        INSERT INTO items(id,thread,at,ended,status,content,parts,parent)
        SELECT i,1+(i=2004),CASE WHEN i=1 THEN 3000 ELSE i END,i,'"done"',
            CASE i WHEN 2001 THEN '{"user":{"text":"Go!","pictures":[]}}'
                   WHEN 2002 THEN '{"text":"Go"}'
                   ELSE '{"user":{"text":"go","pictures":[]}}' END,
            '[]', CASE WHEN i=2003 THEN 42 END FROM series;
        "#,
    )
    .unwrap();
    migrate(&mut db, VERSION - 1, VERSION).unwrap();
    assert!(
        thread(&db, ThreadId(1))
            .unwrap()
            .unwrap()
            .suggestion
            .is_none()
    );
    for _ in 0..2 {
        recover(&mut db, 3000, &[]).unwrap();
        let mut rows = db
            .prepare("SELECT project,text,count,last_at FROM quick_replies ORDER BY project")
            .unwrap();
        let got = rows
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            got,
            [(0, "Go!".into(), 2000, 2001), (1, "Go!".into(), 2000, 2001)]
        );
    }
}
