use super::transcript::document::{Checkpoint, Document};
use super::transcript::rows::{Key, Kind, Model, Row};
use super::*;
use std::collections::HashSet;
use std::iter::successors;

// Every kind that there is, each named by the one before it. One that is new does not build until it has a place here,
// and then the page has to show it the way the window does.

fn states() -> Vec<State> {
    let next = |state: &State| {
        Some(match state {
            State::Approval => State::Question,
            State::Question => State::Working,
            State::Working => State::Background,
            State::Background => State::Limited { until: None },
            State::Limited { until: None } => State::Limited { until: Some(NOW) },
            State::Limited { .. } => State::Failed,
            State::Failed => State::Idle,
            State::Idle => return None,
        })
    };
    successors(Some(State::Approval), next).collect()
}

fn statuses() -> Vec<Status> {
    let next = |status: &Status| {
        Some(match status {
            Status::Running => Status::Done,
            Status::Done => Status::Failed,
            Status::Failed => Status::Stopped,
            Status::Stopped => return None,
        })
    };
    successors(Some(Status::Running), next).collect()
}

fn tools() -> Vec<ToolKind> {
    let next = |kind: &ToolKind| {
        Some(match kind {
            ToolKind::Command => ToolKind::Read,
            ToolKind::Read => ToolKind::Edit,
            ToolKind::Edit => ToolKind::Search,
            ToolKind::Search => ToolKind::Fetch,
            ToolKind::Fetch => ToolKind::Agent,
            ToolKind::Agent => ToolKind::Question,
            ToolKind::Question => ToolKind::Other,
            ToolKind::Other => return None,
        })
    };
    successors(Some(ToolKind::Command), next).collect()
}

fn notices() -> Vec<Notice> {
    let compacted = |before, after| Notice::Compacted { before, after };
    let said = |warning| Notice::Said {
        warning,
        text: "Careful".into(),
    };
    let next = |notice: &Notice| {
        Some(match notice {
            Notice::Compacted {
                before: Some(150_000),
                ..
            } => compacted(Some(1_250_000), None),
            Notice::Compacted {
                before: Some(_), ..
            } => compacted(None, Some(900)),
            Notice::Compacted { after: Some(_), .. } => compacted(None, None),
            Notice::Compacted { .. } => Notice::Switched {
                from: AccountId(1),
                to: AccountId(2),
            },
            Notice::Switched { .. } => said(true),
            Notice::Said { warning: true, .. } => said(false),
            Notice::Said { .. } => return None,
        })
    };
    successors(Some(compacted(Some(150_000), Some(12_000))), next).collect()
}

fn contents(dice: &mut Dice, words: &str) -> Vec<Content> {
    let kind = *dice.pick(&tools());
    let notice = dice.pick(&notices()).clone();
    let next = |content: &Content| {
        Some(match content {
            Content::User(_) => Content::Text(words.into()),
            Content::Text(_) => Content::Thinking(words.into()),
            Content::Thinking(_) => Content::Tool(Tool {
                name: String::new(),
                kind,
                label: "Run it".into(),
                detail: String::new(),
                note: String::new(),
                changed: None,
                outside: None,
            }),
            Content::Tool(_) => Content::Notice(notice.clone()),
            Content::Notice(_) => return None,
        })
    };
    successors(Some(Content::User(words.into())), next).collect()
}

fn failures(dice: &mut Dice) -> Vec<Failure> {
    let until = *dice.pick(&[
        None,
        Some(0),
        Some(NOW - 5_000_000),
        Some(NOW + 7_300_000),
        Some(NOW + 400_000_000),
    ]);
    let exited = |code, signal, error: &str| Failure::Exited {
        code,
        signal,
        error: error.into(),
    };
    let next = |failure: &Failure| {
        Some(match failure {
            Failure::NoProgram { .. } => Failure::NoFolder {
                path: "/srv/gone".into(),
            },
            Failure::NoFolder { .. } => Failure::SignedOut {
                command: "claude auth login".into(),
            },
            Failure::SignedOut { .. } => Failure::Limit {
                name: "5-hour limit".into(),
                until,
            },
            Failure::Limit { .. } => Failure::NoSession,
            Failure::NoSession => Failure::SessionLost,
            Failure::SessionLost => exited(Some(1), None, "a\nb"),
            Failure::Exited { code: Some(_), .. } => exited(None, Some(9), ""),
            Failure::Exited {
                signal: Some(_), ..
            } => exited(None, None, "No such file"),
            Failure::Exited { .. } => Failure::DaemonStopped,
            Failure::DaemonStopped => Failure::Agent {
                message: "It is overloaded".into(),
            },
            Failure::Agent { .. } => return None,
        })
    };
    let first = Failure::NoProgram {
        path: "/opt/claude".into(),
    };
    successors(Some(first), next).collect()
}

fn outcomes(dice: &mut Dice) -> Vec<Outcome> {
    let failure = dice.roll(100) as usize;
    let failures = failures(dice);
    let failure = &failures[failure % failures.len()];
    let next = |outcome: &Outcome| {
        Some(match outcome {
            Outcome::Completed => Outcome::Stopped,
            Outcome::Stopped => Outcome::Failed(failure.clone()),
            Outcome::Failed(_) => return None,
        })
    };
    successors(Some(Outcome::Completed), next).collect()
}

fn waits() -> Vec<PendingState> {
    let next = |state: &PendingState| {
        Some(match state {
            PendingState::Waiting => PendingState::NotSent,
            PendingState::NotSent => PendingState::Unsure,
            PendingState::Unsure => return None,
        })
    };
    successors(Some(PendingState::Waiting), next).collect()
}

fn formats() -> Vec<Format> {
    let next = |format: &Format| {
        Some(match format {
            Format::Command => Format::Output,
            Format::Output => Format::Source { from: 3 },
            Format::Source { .. } => Format::Diff,
            Format::Diff => Format::Markdown,
            Format::Markdown => Format::Plain,
            Format::Plain => return None,
        })
    };
    successors(Some(Format::Command), next).collect()
}

pub fn orders() -> Value {
    let mut dice = Dice(11);
    let states = states();
    let list = |dice: &mut Dice| {
        let mut threads: Vec<Thread> = (1..=dice.roll(40) + 1)
            .map(|id| {
                let state = *dice.pick(&states);
                let closed = (dice.roll(4) == 0).then(|| 1 + dice.roll(9));
                let snoozed = closed
                    .is_none()
                    .then(|| (dice.roll(3) == 0).then(|| 1 + dice.roll(9)))
                    .flatten();
                let thread = json!({
                    "id": id, "project": 1, "title": "", "state": state, "since": 0,
                    "returned": dice.roll(9), "unseen": false,
                    "closed": closed,
                    "snoozed": snoozed,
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

/// What people read where an account is named.
pub fn accounts() -> Value {
    let account = |(id, (agent, name)): (i64, &(&str, &str))| Account {
        modes: vec![],
        id: AccountId(id),
        name: name.to_string(),
        home: String::new(),
        engine: agent.to_lowercase(),
        agent: agent.to_string(),
        used: Some(true),
        present: true,
        shares: false,
        signs_in: true,
        models: vec![],
        model: None,
        effort: None,
        defaults: Defaults::default(),
        limited_until: None,
        mode: None,
        quota: None,
    };
    let all: [&[(&str, &str)]; 5] = [
        &[],
        &[("Claude", "personal"), ("Claude", "client")],
        &[("Claude", "default"), ("Claude", "client")],
        &[
            ("Claude", "personal"),
            ("Codex", "client"),
            ("Kimi", "default"),
        ],
        &[("", "default"), ("Codex", "client")],
    ];
    let said = all.map(|all| {
        let accounts: Vec<_> = (1..).zip(all).map(account).collect();
        let several = names::several(accounts.iter());
        let labels = accounts.iter().map(|a| names::label(a, several));
        let labels: Vec<_> = labels.collect();
        json!({ "accounts": accounts, "labels": labels })
    });
    said.to_vec().into()
}

fn config() -> Config {
    Config {
        mode: None,
        account: AccountId(1),
        model: None,
        effort: None,
        teleport: None,
        ultracode: false,
    }
}

fn item(dice: &mut Dice, id: i64, turn: Option<i64>) -> Item {
    let words = *dice.pick(&[
        "",
        "  \n",
        "One",
        "Two\nlines",
        "\u{e9}\u{4e00}\u{1f600}",
        "**bold**\r\nand more",
    ]);
    // Most of a transcript is text and calls that went well.
    let mut contents = contents(dice, words);
    contents.retain(|content| {
        dice.roll(4) == 0 || matches!(content, Content::Text(_) | Content::Tool(_))
    });
    let content = dice.pick(&contents).clone();
    let pictures = match content {
        Content::Tool(_) => dice.roll(6).saturating_sub(3),
        _ => 0,
    };
    let parts = (0..pictures).map(|_| pictured(dice)).collect();
    Item {
        id: ItemId(id),
        turn: turn.map(TurnId),
        at: id,
        ended: None,
        status: match dice.roll(3) {
            0 => *dice.pick(&statuses()),
            _ => Status::Done,
        },
        content,
        parts,
    }
}

fn pictured(dice: &mut Dice) -> Part {
    let picture = Picture {
        id: PictureId([7; 32]),
        width: 1131,
        height: 658,
        bytes: 114_688,
    };
    let kept = (dice.roll(3) > 0).then_some(picture);
    Part {
        format: Format::Plain,
        before: 0,
        bytes: 0,
        total: 0,
        file: None,
        picture: Some(Look {
            kept: kept.ok_or_else(|| "The picture is empty.".into()),
            file: None,
            original: None,
        }),
    }
}

fn turn(dice: &mut Dice, id: i64) -> Turn {
    let outcomes = outcomes(dice);
    let took = *dice.pick(&[9_000, 9_000_000]);
    let end = End {
        at: id * 10_000 + dice.roll(took) as i64,
        outcome: dice.pick(&outcomes).clone(),
    };
    Turn {
        id: TurnId(id),
        account: (1..=3).nth(dice.roll(4) as usize).map(AccountId),
        by_agent: dice.roll(3) == 0,
        at: id * 10_000,
        end: (dice.roll(6) > 0).then_some(end),
    }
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
        let most = *dice.pick(&[1, 12, 12]);
        for _ in 0..dice.roll(most) {
            items.push(item(dice, id, Some(owner)));
            id += 1 + dice.roll(2) as i64;
        }
    }
    let more = (dice.roll(2) == 0).then_some(from);
    Transcript {
        page: Page { turns, items, more },
        live: Live::default(),
        subagents: vec![],
        albums: vec![],
    }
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
                2 | 3 if !held.page.items.is_empty() => {
                    let target = dice.pick(&held.page.items).clone();
                    let size = match &target.content {
                        Content::Text(text) | Content::Thinking(text) => text.len() as u64,
                        _ => 0,
                    };
                    let at = size + dice.roll(8) / 7;
                    let text = *dice.pick(&[" more", "\u{e9}", "\u{1f600}\n", ""]);
                    json!({ "append": { "thread": 1, "item": target.id, "at": at, "text": text } })
                }
                _ => {
                    let turns = held.page.turns.first().map(|turn| turn.id.0);
                    let items = held.page.items.first().map(|item| item.id.0);
                    let oldest = turns.into_iter().chain(items).min();
                    let first = held.page.more.or(oldest).unwrap_or(100);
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
        Key::Body(..) | Key::More(..) | Key::Hint(..) | Key::Pictures(..) => return None,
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
                json!({ "key": key, "kind": "footer", "at": at, "account": account.map(|id| names.name(id)) })
            }
            Kind::Divider { .. } => json!({ "key": key, "kind": "divider", "text": text }),
            Kind::Said { warning, .. } => json!({ "key": key, "kind": "said", "text": text, "warning": warning }),
            Kind::Failure { .. } => json!({ "key": key, "kind": "failure", "text": text }),
            Kind::Part { .. } | Kind::More(_) | Kind::Hint(_) | Kind::Pictures(..) => continue,
        });
    }
    out
}

pub fn rows() -> Value {
    let mut dice = Dice(31);
    let mut all = vec![];
    for round in 0..300 {
        let mut held = transcript_of(&mut dice, 100, 1 + round % 4);
        if round % 4 != 0 {
            for turn in &mut held.page.turns {
                if round % 4 != 1 {
                    turn.at = 0;
                }
                if round % 4 != 2
                    && let Some(end) = &mut turn.end
                {
                    end.at = 0;
                }
            }
        }
        if round % 3 == 0 {
            let pending = |(i, state)| Pending {
                request: RequestId::from_u128(i as u128 + 1),
                prompt: "Later".into(),
                state,
            };
            held.live.pending = waits().into_iter().enumerate().map(pending).collect();
        }
        let mut model = Model {
            multiple: true,
            ..Default::default()
        };
        held.live.sessions = (1..=3)
            .filter(|_| dice.roll(2) == 0)
            .map(AccountId)
            .collect();
        model.sessions.clone_from(&held.live.sessions);
        for (id, name, agent) in [
            (1, "personal", "Claude"),
            (2, "Codex client", "Codex"),
            (3, "client", "Claude"),
        ] {
            let both = (name.into(), agent.into());
            model.names.insert(AccountId(id), both);
        }
        for item in &held.page.items {
            if let Content::Text(text) | Content::Thinking(text) = &item.content {
                model
                    .documents
                    .insert(item.id, Document::parse(text, Checkpoint::default()));
            }
        }
        let (turns, items) = (held.page.turns.len(), held.page.items.len());
        for _ in 0..3 {
            let mut rows = model.page(&held.page, 0..turns, 0..items, NOW);
            model.pending(&held, false, &mut rows);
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
    for (before, bytes, total) in [
        (0, 10, 10),
        (0, 1000, 5_000_000),
        (0, 300_000, 400_000),
        (39_737_856, 262_144, 40_000_000),
    ] {
        for file in [None, Some("/tmp/out.txt".to_string())] {
            for format in formats() {
                let part = Part {
                    format,
                    before,
                    bytes,
                    total,
                    file: file.clone(),
                    picture: None,
                };
                // The window shows what is in the file instead.
                let path = file.as_ref().filter(|_| format == Format::Output);
                let path = path.map(|file| format!("Its output is in {file}."));
                let cut = transcript::body::above(&part, before);
                let hint = cut.or(transcript::body::below(&part)).or(path);
                all.push(json!({ "part": part, "hint": hint }));
            }
        }
    }
    all.into()
}
