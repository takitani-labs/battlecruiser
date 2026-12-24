use super::page::decode;
use super::*;
use bc_engine::rows;
use std::collections::BTreeMap;

const ENTRY: &str = "SELECT id,parent,at,ended,status,content,calls,line FROM items";

fn entry(r: &Row<'_>) -> Result<Subagent> {
    let (title, sort) = match read(r, 5)? {
        Content::Tool(tool) => (rows::agent_title(&tool.label).into(), tool.detail),
        _ => Default::default(),
    };
    Ok(Subagent {
        id: ItemId(r.get(0)?),
        parent: r.get::<_, Option<i64>>(1)?.map(ItemId),
        title,
        sort,
        status: read(r, 4)?,
        at: r.get(2)?,
        ended: r.get(3)?,
        calls: r.get(6)?,
        line: r.get(7)?,
    })
}

pub fn subagents(db: &Connection, thread: ThreadId) -> Result<Vec<Subagent>> {
    let sql = format!("{ENTRY} WHERE thread=? AND calls IS NOT NULL ORDER BY id");
    db.prepare_cached(&sql)?
        .query_map([thread.0], entry)?
        .collect()
}

pub fn subagent(db: &Connection, id: ItemId) -> Result<Option<Subagent>> {
    db.prepare_cached(&format!("{ENTRY} WHERE id=? AND calls IS NOT NULL"))?
        .query_row([id.0], entry)
        .optional()
}

/// The thread of a subagent.
pub fn thread_of(db: &Connection, id: ItemId) -> Result<Option<ThreadId>> {
    db.prepare_cached("SELECT thread FROM items WHERE id=? AND calls IS NOT NULL")?
        .query_row([id.0], |r| r.get(0).map(ThreadId))
        .optional()
}

/// The newest thing in a subagent that has words, in one line. `running` holds the texts that are not stored yet.
pub fn last_line(
    db: &Connection,
    thread: ThreadId,
    id: ItemId,
    running: &BTreeMap<ItemId, Item>,
) -> Result<Option<String>> {
    let words = |content: &Content| {
        let line = match content {
            Content::Tool(tool) => rows::line(&tool.label),
            Content::Text(text) => rows::line(text),
            _ => return None,
        };
        (!line.is_empty()).then_some(line)
    };
    let live = (running.values().rev())
        .filter(|i| i.turn == Some(TurnId(id.0)))
        .find_map(|i| Some((i.id, words(&i.content)?)));
    let mut stored = db.prepare_cached(
        "SELECT id,content FROM items WHERE thread=? AND parent=? ORDER BY id DESC",
    )?;
    let mut rows = stored.query([thread.0, id.0])?;
    while let Some(r) = rows.next()? {
        let item = ItemId(r.get(0)?);
        if live.as_ref().is_some_and(|(id, _)| *id > item) {
            break;
        }
        if !running.contains_key(&item)
            && let Some(line) = words(&read(r, 1)?)
        {
            return Ok(Some(line));
        }
    }
    Ok(live.map(|(_, line)| line))
}

/// The turn that a subagent is, and what it was asked.
pub fn head(db: &Connection, thread: ThreadId, call: &Item) -> Result<(Turn, Option<Item>)> {
    let turn = TurnId(call.id.0);
    let last = call.parts.len().saturating_sub(1);
    let outcome = match call.status {
        Status::Running => None,
        Status::Done => Some(Outcome::Completed),
        Status::Stopped => Some(Outcome::Stopped),
        Status::Failed => {
            let words = match &call.content {
                Content::Tool(tool) => tool.note.clone(),
                _ => String::new(),
            };
            let message = match call.parts.get(last) {
                Some(part) if part.format == Format::Plain => body(db, call.id, last as u32)?,
                _ => None,
            };
            Some(Outcome::Failed(Failure::Agent {
                message: message.unwrap_or(words),
            }))
        }
    };
    let account = db
        .prepare_cached(
            "SELECT coalesce(
                (SELECT account FROM turns WHERE thread=?1 AND id<?2 ORDER BY id DESC LIMIT 1),
                (SELECT account FROM threads WHERE id=?1))",
        )?
        .query_row([thread.0, call.id.0], |r| r.get(0).map(AccountId))?;
    let asked = match call.parts.first() {
        Some(part) if part.format != Format::Plain => body(db, call.id, 0)?.map(|text| Item {
            id: call.id,
            turn: Some(turn),
            at: call.at,
            ended: Some(call.at),
            status: Status::Done,
            content: Content::User(text.into()),
            parts: vec![part.clone()],
        }),
        _ => None,
    };
    Ok((
        Turn {
            id: turn,
            account,
            by_agent: false,
            at: call.at,
            end: outcome.map(|outcome| End {
                at: call.ended.unwrap_or(call.at),
                outcome,
            }),
        },
        asked,
    ))
}

/// The newest items of a subagent before `before`. Its turn and what it was asked come with the oldest ones.
pub fn page_inside(
    db: &Connection,
    thread: ThreadId,
    call: &Item,
    before: i64,
    limit: usize,
    running: &BTreeMap<ItemId, Item>,
) -> Result<Page> {
    let turn = Some(TurnId(call.id.0));
    let mut live = (running.values().rev())
        .filter(|i| i.turn == turn && i.id.0 < before)
        .peekable();
    let mut stored = db.prepare_cached(
        "SELECT id,parent,at,ended,status,content,parts FROM items
        WHERE thread=? AND parent=? AND id<? ORDER BY id DESC",
    )?;
    let mut stored = stored
        .query_map([thread.0, call.id.0, before], decode)?
        .filter(|i| !matches!(i, Ok(i) if running.contains_key(&i.id)))
        .peekable();
    let mut page = Page::default();
    let mut bytes = 0usize;
    loop {
        let newest_is_live = match (live.peek(), stored.peek()) {
            (None, None) => break,
            (Some(live), Some(Ok(stored))) => live.id > stored.id,
            (live, _) => live.is_some(),
        };
        if bytes >= 1024 * 1024 || page.items.len() >= limit {
            page.more = true;
            break;
        }
        let item = if newest_is_live {
            live.next().cloned()
        } else {
            stored.next().transpose()?
        };
        if let Some(item) = item {
            bytes = bytes.saturating_add(json(&item)?.len());
            page.items.push(item);
        }
    }
    if !page.more && call.id.0 < before {
        let (turn, asked) = head(db, thread, call)?;
        page.turns.push(turn);
        page.items.extend(asked);
    }
    page.items.reverse();
    Ok(page)
}

#[test]
fn version_two_gets_the_list_of_its_subagents() {
    let mut db = Connection::open_in_memory().unwrap();
    for sql in &MIGRATIONS[..2] {
        db.execute_batch(sql).unwrap();
    }
    db.execute_batch(
        r#"
        INSERT INTO accounts VALUES(1,'test','/a','{}');
        INSERT INTO projects VALUES(1,'/p','project');
        INSERT INTO threads(id,project,cwd,title,account,outcome_state,since,returned,unseen)
            VALUES(1,1,'/p','title',1,'"idle"',0,0,0);
        INSERT INTO turns VALUES(2,1,1,0,1,2,'"completed"');
        UPDATE ids SET reserved=50;
    "#,
    )
    .unwrap();
    let call = |kind, label: &str, note: &str| {
        json(&Content::Tool(Tool {
            name: "x".into(),
            kind,
            label: label.into(),
            detail: "Explore".into(),
            note: note.into(),
            changed: None,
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
    ];
    for (id, parent, status, content, bodies) in &items {
        let part = |format| Part {
            format,
            bytes: 1,
            total: 1,
            file: None,
        };
        let parts: Vec<_> = (0..bodies.len()).map(|_| part(Format::Markdown)).collect();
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
    migrate(&mut db, 2).unwrap();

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
    let before_nul = tricky.split('\0').next().unwrap();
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
        ]
    );
    let words = |id: i64| {
        let call = item(&db, ItemId(id)).unwrap().unwrap();
        let page = page_inside(&db, ThreadId(1), &call, i64::MAX, 200, &BTreeMap::new()).unwrap();
        assert_eq!(page.turns[0].id, TurnId(id));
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
    let reserved: i64 = db
        .query_row("SELECT reserved FROM ids", [], |r| r.get(0))
        .unwrap();
    let newest: i64 = db
        .query_row("SELECT max(id) FROM items", [], |r| r.get(0))
        .unwrap();
    assert_eq!((reserved, newest), (52, 52));
}
