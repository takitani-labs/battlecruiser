use super::transcript::document::{Checkpoint, Document};
use super::transcript::rows::{Key, Kind, Model, Row};
use super::*;
use std::collections::HashSet;

fn pick(dice: &mut Dice, all: &[&str]) -> String {
    dice.pick(all).to_string()
}

pub fn orders() -> Value {
    let mut dice = Dice(11);
    let list = |dice: &mut Dice| {
        let mut threads: Vec<Thread> = (1..=dice.roll(40) + 1)
            .map(|id| {
                let state = match dice.roll(8) {
                    0 => json!({ "limited": { "until": null } }),
                    1 => json!({ "limited": { "until": 1_700_000_000_000i64 } }),
                    n => json!(
                        [
                            "approval",
                            "question",
                            "working",
                            "background",
                            "failed",
                            "idle"
                        ][n as usize - 2]
                    ),
                };
                let thread = json!({
                    "id": id, "project": 1, "title": "", "state": state, "since": 0,
                    "returned": dice.roll(9), "unseen": false,
                    "config": to_value(config()).unwrap(),
                });
                from_value(thread).unwrap()
            })
            .collect();
        let given = to_value(&threads).unwrap();
        threads.sort_by_key(Thread::order);
        let ids: Vec<_> = threads.iter().map(|t| t.id).collect();
        json!({ "threads": given, "ids": ids })
    };
    (0..30).map(|_| list(&mut dice)).collect()
}

fn config() -> Config {
    Config {
        account: AccountId(1),
        model: None,
        effort: None,
    }
}

fn item(dice: &mut Dice, id: i64, turn: Option<i64>) -> Value {
    let words = pick(
        dice,
        &[
            "",
            "  \n",
            "One",
            "Two\nlines",
            "\u{e9}\u{4e00}\u{1f600}",
            "**bold**\r\nand more",
        ],
    );
    let content = match dice.roll(12) {
        0 => json!({ "user": { "text": words, "pictures": [] } }),
        1..4 => json!({ "text": words }),
        4 => json!({ "thinking": words }),
        5 => json!({ "notice": { "said": { "warning": dice.roll(2) == 0, "text": "Careful" } } }),
        6 => json!({ "notice": match dice.roll(5) {
            0 => json!({ "compacted": { "before": 150_000, "after": 12_000 } }),
            1 => json!({ "compacted": { "before": 1_250_000, "after": null } }),
            2 => json!({ "compacted": { "before": null, "after": 900 } }),
            3 => json!({ "compacted": { "before": null, "after": null } }),
            _ => json!({ "switched": { "from": 1, "to": 2 } }),
        }}),
        _ => {
            let kinds = [
                "command", "read", "edit", "search", "fetch", "agent", "question", "other",
            ];
            json!({ "tool": {
                "name": "", "kind": pick(dice, &kinds), "label": "Run it", "detail": "", "note": "", "changed": null,
            }})
        }
    };
    json!({
        "id": id, "turn": turn, "at": id, "ended": null, "parts": [], "content": content,
        "status": pick(dice, &["running", "done", "done", "done", "failed", "stopped"]),
    })
}

fn turn(dice: &mut Dice, id: i64) -> Value {
    let outcome = match dice.roll(16) {
        0..6 => json!("completed"),
        6 | 7 => json!("stopped"),
        n => json!({ "failed": match n {
            8 => json!({ "no_program": { "path": "/opt/claude" } }),
            9 => json!({ "no_folder": { "path": "/srv/gone" } }),
            10 => json!({ "signed_out": { "command": "claude auth login" } }),
            11 => json!({ "limit": { "name": "5-hour limit", "until": pick_until(dice) } }),
            12 => json!(pick(dice, &["no_session", "session_lost", "daemon_stopped"])),
            13 => json!({ "agent": { "message": "It is overloaded" } }),
            _ => match dice.roll(3) {
                0 => json!({ "exited": { "code": 1, "signal": null, "error": "a\nb" } }),
                1 => json!({ "exited": { "code": null, "signal": 9, "error": "" } }),
                _ => json!({ "exited": { "code": null, "signal": null, "error": "No such file" } }),
            },
        }}),
    };
    let end = (dice.roll(6) > 0)
        .then(|| json!({ "at": id * 1000 + dice.roll(9_000_000) as i64, "outcome": outcome }));
    json!({ "id": id, "account": 1 + dice.roll(2), "by_agent": dice.roll(5) == 0, "at": id * 1000, "end": end })
}

fn pick_until(dice: &mut Dice) -> Value {
    [
        json!(null),
        json!(NOW - 5_000_000),
        json!(NOW + 7_300_000),
        json!(NOW + 400_000_000),
    ][dice.roll(4) as usize]
        .clone()
}

const NOW: i64 = 1_700_000_000_000;

fn transcript_of(dice: &mut Dice, from: i64, count: u64) -> Transcript {
    let (mut turns, mut items) = (vec![], vec![]);
    let mut id = from;
    for _ in 0..count {
        for _ in 0..[0, 0, 1][dice.roll(3) as usize] {
            items.push(item(dice, id, None));
            id += 1;
        }
        let owner = id;
        turns.push(turn(dice, id));
        id += 1;
        for _ in 0..dice.roll(12) {
            items.push(item(dice, id, Some(owner)));
            id += 1 + dice.roll(2) as i64;
        }
    }
    from_value(json!({
        "page": { "turns": turns, "items": items, "more": dice.roll(2) == 0 },
        "live": to_value(Live::default()).unwrap(),
    }))
    .unwrap()
}

/// What pushes make of a transcript, one by one.
pub fn transcripts() -> Value {
    let mut dice = Dice(23);
    let mut all = vec![];
    for _ in 0..40 {
        let mut held = transcript_of(&mut dice, 100, 3);
        let start = to_value(&held).unwrap();
        let mut steps = vec![];
        for _ in 0..25 {
            let id = 90 + dice.roll(60) as i64;
            let step = match dice.roll(5) {
                0 | 1 => {
                    let items: Vec<_> = (0..dice.roll(4))
                        .map(|i| item(&mut dice, id + 7 * i as i64, None))
                        .collect();
                    let turns: Vec<_> = (0..dice.roll(2)).map(|_| turn(&mut dice, id)).collect();
                    json!({ "change": {
                        "thread": 1, "turns": turns, "items": items, "removed": [90 + dice.roll(60)],
                        "live": (dice.roll(3) == 0).then(|| to_value(Live::default()).unwrap()),
                    }})
                }
                2 | 3 => {
                    let target = dice.pick(&held.page.items).clone();
                    let size = match &target.content {
                        Content::Text(text) | Content::Thinking(text) => text.len() as u64,
                        _ => 0,
                    };
                    let at = size + dice.roll(8) / 7;
                    let text = pick(&mut dice, &[" more", "\u{e9}", "\u{1f600}\n", ""]);
                    json!({ "append": { "thread": 1, "item": target.id, "at": at, "text": text } })
                }
                _ => {
                    let first = held.page.oldest().map_or(100, |id| id as i64);
                    let mut older = transcript_of(&mut dice, first - 40, 1).page;
                    older.items.retain(|item| item.id.0 < first);
                    json!({ "older": older })
                }
            };
            let mut in_step = true;
            match step
                .as_object()
                .unwrap()
                .iter()
                .next()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .unwrap()
            {
                ("change", change) => held.apply(from_value(change).unwrap()),
                ("append", append) => in_step = held.append(&from_value(append).unwrap()).is_ok(),
                (_, older) => held.prepend(from_value(older).unwrap()),
            }
            steps.push(json!({ "step": step, "in_step": in_step, "then": held.page }));
        }
        all.push(json!({ "start": start, "steps": steps }));
    }
    all.into()
}

fn key(row: &Row) -> Option<(String, usize)> {
    Some(match row.key {
        Key::Message(id, i) => (format!("m{}", id.0), i),
        Key::Pending(id, i) => (format!("p{}", to_value(id).ok()?.as_str()?), i),
        Key::Answer(id, i) => (format!("a{}", id.0), i),
        Key::Thinking(id) => (format!("t{}", id.0), 0),
        Key::Call(id) => (format!("c{}", id.0), 0),
        Key::Group(id) => (format!("g{}", id.0), 0),
        Key::Work(id) => (format!("w{}", id.0), 0),
        Key::Agent(id) => (format!("b{}", id.0), 0),
        Key::Footer(id) => (format!("e{}", id.0), 0),
        Key::Failure(id, i) => (format!("f{}", id.0), i),
        Key::Notice(id, i) => (format!("n{}", id.0), i),
        Key::Body(..) | Key::More(..) | Key::Hint(..) => return None,
    })
}

/// The rows as the page has them: one for what the window splits so that it can skip what is out of sight.
fn plain(rows: &[Row], names: &Model) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for row in rows {
        let Some((key, i)) = key(row) else { continue };
        let text = row.text();
        if i > 0 {
            if let Some(Value::String(all)) = out.last_mut().and_then(|last| last.get_mut("text")) {
                all.push_str(text);
            }
            continue;
        }
        out.push(match &row.kind {
            Kind::Message { pending, .. } => json!({ "key": key, "kind": "message", "pending": pending }),
            Kind::Markdown { .. } => json!({ "key": key, "kind": "answer" }),
            Kind::Fold { label, detail, failed } => {
                json!({ "key": key, "kind": "fold", "text": label, "detail": detail, "failed": failed })
            }
            Kind::Call { .. } => json!({ "key": key, "kind": "call" }),
            Kind::Footer { at, account, .. } => {
                json!({ "key": key, "kind": "footer", "at": at, "account": names.name(*account) })
            }
            Kind::Divider { .. } => json!({ "key": key, "kind": "divider", "text": text }),
            Kind::Said { warning, .. } => json!({ "key": key, "kind": "said", "text": text, "warning": warning }),
            Kind::Failure { .. } => json!({ "key": key, "kind": "failure", "text": text }),
            Kind::Part { .. } | Kind::More(_) | Kind::Hint(_) => continue,
        });
    }
    out
}

pub fn rows() -> Value {
    let mut dice = Dice(31);
    let mut all = vec![];
    for round in 0..120 {
        let mut held = transcript_of(&mut dice, 100, 1 + round % 4);
        if round % 3 == 0 {
            held.live.pending = from_value(json!([
                { "request": RequestId::from_u128(round as u128), "prompt": { "text": "Later", "pictures": [] }, "state": "waiting" },
            ]))
            .unwrap();
        }
        let mut model = Model::default();
        model.names.insert(AccountId(1), "personal".into());
        model.names.insert(AccountId(2), "client".into());
        for item in &held.page.items {
            if let Content::Text(text) | Content::Thinking(text) = &item.content {
                model
                    .documents
                    .insert(item.id, Document::parse(text, Checkpoint::default()));
            }
        }
        let last = held.page.turns.last().map(|turn| turn.id);
        for _ in 0..3 {
            let mut rows = model.page(&held.page.turns, &held.page.items, last, NOW);
            model.pending(&held, &mut rows);
            let open: HashSet<_> = model
                .open
                .iter()
                .filter_map(|k| {
                    key(&Row {
                        key: *k,
                        kind: Kind::More(0),
                    })
                })
                .collect();
            let open: Vec<_> = open.into_iter().map(|(key, _)| key).collect();
            all.push(json!({ "transcript": held, "now": NOW, "open": open, "rows": plain(&rows, &model) }));
            let folds = rows
                .iter()
                .filter(|row| matches!(row.kind, Kind::Fold { .. } | Kind::Call { .. }));
            model
                .open
                .extend(folds.filter(|_| dice.roll(2) == 0).map(|row| row.key));
        }
    }
    all.into()
}

pub fn hints() -> Value {
    let mut all = vec![];
    for (bytes, total) in [(10, 10), (1000, 5_000_000), (300_000, 400_000)] {
        for file in [None, Some("/tmp/out.txt".to_string())] {
            for format in [
                Format::Output,
                Format::Plain,
                Format::Markdown,
                Format::Source { from: 3 },
            ] {
                let part = Part {
                    format,
                    bytes,
                    total,
                    file: file.clone(),
                };
                all.push(json!({ "part": part, "hint": transcript::body::hint(&part) }));
            }
        }
    }
    all.into()
}
