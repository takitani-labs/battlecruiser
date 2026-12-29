use super::*;

const RUNS: &str =
    "Command running in background with ID: b2. Output is being written to: /tmp/b2.output.";

/// One call as the versions before stored it, with its parts as (format, text, file).
fn store(db: &Connection, id: i64, tool: [&str; 3], status: &str, parts: &[(&str, &str, &str)]) {
    let [name, kind, note] = tool;
    let content = serde_json::json!({"tool":{
        "name":name,"kind":kind,"label":format!("Call {id}"),"detail":"make","note":note,"changed":null
    }});
    let meta: Vec<_> = parts
        .iter()
        .map(|(format, text, file)| {
            let file = (!file.is_empty()).then_some(file);
            serde_json::json!({"format":format,"bytes":text.len(),"total":text.len(),"file":file})
        })
        .collect();
    let ended = (status != "\"running\"").then_some(9);
    db.execute(
        "INSERT INTO items(id,thread,turn,at,ended,status,content,parts) VALUES(?,1,2,1,?,?,?,?)",
        params![id, ended, status, content.to_string(), json(&meta).unwrap()],
    )
    .unwrap();
    for (part, (_, text, _)) in (0..).zip(parts) {
        save_body(db, ItemId(id), part, text).unwrap();
    }
}

#[test]
fn a_database_gets_the_commands_that_ran_on() {
    for version in [7, 8] {
        upgrade(version);
    }
}

fn upgrade(version: usize) {
    let mut db = Connection::open_in_memory().unwrap();
    migrate(&mut db, 0, version).unwrap();
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects(id,path,name) VALUES(1,'/p','project');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(1,1,'/p','title',1,'"idle"',0,0,0);
        INSERT INTO turns VALUES(2,1,1,0,1,2,'"completed"');
        INSERT INTO turns(id,thread,account,by_agent,at) VALUES(30,1,1,0,3);
    "#,
    )
    .unwrap();
    let bash = |note| ["Bash", "command", note];
    let typed = ("command", "make", "");
    let tasks = "/tmp/claude-1000/-home-me/5d/tasks/b1.output";
    let large = "/home/me/.claude/projects/-home-me/5d/tool-results/b1.txt";
    let (done, failed, running) = ("\"done\"", "\"failed\"", "\"running\"");
    // These ran on.
    store(&db, 3, bash(""), done, &[typed, ("output", "", tasks)]);
    store(
        &db,
        4,
        bash("exit 3"),
        failed,
        &[typed, ("output", "", tasks)],
    );
    store(
        &db,
        5,
        bash(""),
        done,
        &[typed, ("output", "so far", tasks)],
    );
    store(
        &db,
        6,
        bash("background"),
        running,
        &[typed, ("output", "", tasks)],
    );
    store(&db, 7, bash(""), done, &[typed, ("output", RUNS, "")]);
    let watching = [("plain", "Monitor started (task b3, expires in 1m)", "")];
    for (id, note, status) in [
        (8, "", done),
        (9, "", "\"stopped\""),
        (10, "exit 6", failed),
    ] {
        store(&db, id, ["Monitor", "other", note], status, &watching);
    }
    // Its agent says no file.
    store(&db, 20, bash(""), running, &[typed]);
    // These did not.
    store(&db, 21, bash(""), running, &[typed]);
    db.execute_batch("UPDATE items SET turn=30 WHERE id=21")
        .unwrap();
    store(&db, 22, bash(""), running, &[typed]);
    db.execute_batch("UPDATE items SET parent=6 WHERE id=22")
        .unwrap();
    store(&db, 23, ["Read", "read", ""], running, &[]);
    store(&db, 24, bash("denied"), done, &[typed]);
    store(&db, 19, bash(""), done, &[typed, ("output", "ok", "")]);
    store(
        &db,
        11,
        bash(""),
        done,
        &[typed, ("output", "start", large)],
    );
    store(&db, 12, bash("denied"), failed, &[typed]);
    store(
        &db,
        13,
        ["Monitor", "other", "denied"],
        failed,
        &[("plain", "no", "")],
    );
    let read = [("source", "ls", ""), ("output", "", tasks)];
    store(&db, 14, ["Read", "read", ""], done, &read);
    let echoed = format!("{RUNS}{}", "x".repeat(1000));
    store(&db, 15, bash(""), done, &[typed, ("output", &echoed, "")]);
    // Not what this program writes.
    for (id, content, parts) in [
        (16, r#"{"tool":half"#, r#"[{"format":"output"}]"#),
        (
            17,
            r#"{"tool":{"name":"Bash","kind":"command"}}"#,
            r#"[{"format":"output"#,
        ),
        (
            18,
            r#"{"tool":{"name":"Bash","kind":"command"}}"#,
            r#"[7,"output",null]"#,
        ),
    ] {
        let sql =
            "INSERT INTO items(id,thread,at,status,content,parts) VALUES(?,1,1,'\"done\"',?,?)";
        db.execute(sql, params![id, content, parts]).unwrap();
    }
    store(&db, 25, bash(""), running, &[typed]);
    db.execute_batch("UPDATE items SET parts='[{' WHERE id=25")
        .unwrap();
    migrate(&mut db, version, VERSION).unwrap();

    let all = subagents(&db, ThreadId(1)).unwrap();
    let list: Vec<_> = (all.iter())
        .map(|s| {
            let work = s.work.as_ref().unwrap();
            assert_eq!((&*work.command, s.calls), ("make", 0));
            (s.id.0, &*s.sort, s.status, &*work.note)
        })
        .collect();
    assert_eq!(
        list,
        [
            (3, "Command", Status::Done, ""),
            (4, "Command", Status::Failed, "exit 3"),
            (5, "Command", Status::Done, ""),
            (6, "Command", Status::Running, ""),
            (7, "Command", Status::Done, ""),
            (8, "Monitor", Status::Done, ""),
            (9, "Monitor", Status::Stopped, ""),
            (10, "Monitor", Status::Failed, "exit 6"),
            (20, "Command", Status::Running, ""),
        ]
    );
    assert_eq!(all[0].title, "Call 3");
    // Their files can still be there. What was kept stays until then.
    assert_eq!(unkept(&db, None).unwrap(), [3, 4, 5, 6].map(ItemId));
    let output = |id| body(&db, ItemId(id), 1).unwrap();
    assert_eq!([3, 4, 6].map(output), [None, None, None]);
    assert_eq!(output(5).as_deref(), Some("so far"));
    assert_eq!(output(11).as_deref(), Some("start"));
    assert_eq!(body(&db, ItemId(3), 0).unwrap().as_deref(), Some("make"));
    let old = item(&db, ItemId(3)).unwrap().unwrap();
    let part = Part {
        format: Format::Output,
        before: 0,
        bytes: 0,
        total: 0,
        file: Some(tasks.into()),
        picture: None,
    };
    assert_eq!(old.in_file(), Some((1, &part)));
    let runs = item(&db, ItemId(20)).unwrap().unwrap();
    assert_eq!(runs.parts.len(), 2);
    assert_eq!(runs.parts[1], Part { file: None, ..part });
}
