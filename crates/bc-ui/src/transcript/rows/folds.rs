use super::*;

impl Model {
    pub(super) fn turn(
        &self,
        page: &Page,
        n: usize,
        items: &[Item],
        now: Millis,
        rows: &mut Vec<Row>,
    ) {
        let turn = &page.turns[n];
        let id = turn.id;
        let stopped = matches!(
            turn.end.as_ref().map(|e| &e.outcome),
            Some(Outcome::Stopped)
        );
        if stopped && items.iter().all(empty) {
            return;
        }
        if turn.by_agent && !goes_on(page, n) {
            rows.push(Row {
                key: Key::Agent(id),
                kind: Kind::Divider {
                    text: format!("{} went on by itself", self.who(turn.account)[0]).into(),
                    switched: false,
                    at: turn.at,
                },
            });
        }
        let told = items.iter().any(|i| !notice(i));
        let mut items: Vec<_> = items.iter().filter(|i| !empty(i)).collect();
        let before = items.iter().take_while(|i| notice(i) || message(i)).count();
        if !turn.by_agent && items[..before].iter().any(|i| message(i)) {
            for item in items.drain(..before) {
                self.item(item, rows);
            }
        }
        let answers: Vec<_> = items
            .iter()
            .filter(|i| matches!(i.content, Content::Text(_)))
            .map(|i| i.id)
            .collect();
        let answer = answers.last().copied();
        let calls = items
            .iter()
            .filter(|i| matches!(i.content, Content::Tool(_)))
            .count();
        let failed = items
            .iter()
            .filter(|i| matches!(i.content, Content::Tool(_)) && i.status == Status::Failed)
            .count();
        let mut folded = false;
        if let Some(end) = &turn.end {
            let (label, when) = match end.outcome {
                Outcome::Completed => ("Worked", "for"),
                Outcome::Stopped => ("Stopped", "after"),
                Outcome::Failed(_) => ("Failed", "after"),
            };
            let completed = matches!(end.outcome, Outcome::Completed);
            let work = answers.len() > 1
                || items.iter().any(|i| match i.content {
                    Content::Thinking(_) => !completed || answer.is_none(),
                    Content::Tool(_) => {
                        completed || (regular_call(i) && i.status != Status::Running)
                    }
                    _ => false,
                });
            let key = Key::Work(id);
            let duration = || {
                if turn.at == 0 || end.at == 0 {
                    label.into()
                } else {
                    format!("{label} {when} {}", took(end.at.saturating_sub(turn.at))).into()
                }
            };
            if work {
                let pictures = items.iter().map(|i| looks(i).count()).sum::<usize>();
                let detail = [(calls, "call"), (pictures, "picture")]
                    .into_iter()
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, one)| counted(n as u64, one))
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into();
                rows.push(Row {
                    key,
                    kind: Kind::Fold {
                        label: duration(),
                        detail,
                        failed,
                    },
                });
                folded = !self.open.contains(&key);
            } else if stopped {
                rows.push(Row {
                    key,
                    kind: Kind::Said {
                        text: duration(),
                        warning: false,
                        continued: false,
                    },
                });
            }
        }
        let mut rest = items.as_slice();
        while let Some((item, tail)) = rest.split_first() {
            if regular_call(item) {
                let n = 1 + tail.iter().take_while(|i| regular_call(i)).count();
                let (group, next) = rest.split_at(n);
                let mut closed = false;
                if !folded && n >= 3 && (turn.end.is_some() || !next.is_empty()) {
                    let key = Key::Group(item.id);
                    rows.push(Row {
                        key,
                        kind: summary(group),
                    });
                    closed = !self.open.contains(&key);
                }
                for call in group {
                    if (!folded && (!closed || call.status == Status::Failed))
                        || (call.status == Status::Running && (turn.end.is_some() || agent(call)))
                    {
                        self.item(call, rows);
                    }
                }
                rest = next;
            } else {
                if !folded
                    || answer == Some(item.id)
                    || matches!(
                        item.content,
                        Content::User(_) | Content::Notice(_) | Content::Tool(_)
                    )
                {
                    self.item(item, rows);
                }
                rest = tail;
            }
        }
        if let Some(end) = &turn.end {
            let failure = matches!(end.outcome, Outcome::Failed(_));
            if answer.is_some()
                || (!failure && (end.at != 0 || (self.multiple && turn.account.is_some())))
            {
                rows.push(Row {
                    key: Key::Footer(id),
                    kind: Kind::Footer {
                        at: end.at,
                        account: turn.account,
                        answer,
                    },
                });
            }
            if let Outcome::Failed(failure) = &end.outcome {
                let [agent, name] = self.who(turn.account);
                let mut others = (self.sessions.iter()).filter(|id| Some(**id) != turn.account);
                let had = others.find(|id| self.agent(**id) == agent);
                let had = had.map_or("Another account", |id| self.name(*id));
                let sign_in = turn.account.and_then(|id| self.sign_ins.get(&id));
                let sign_in = match sign_in {
                    // It ran out again since.
                    Some(SignIn::Done(at)) if *at < end.at => &SignIn::Here,
                    other => other.unwrap_or(&SignIn::InTerminal),
                };
                let info = explain(
                    failure,
                    sign_in,
                    [agent, name, had],
                    (turn.at != 0 && end.at != 0).then(|| end.at.saturating_sub(turn.at)),
                    now,
                    n + 1 == page.turns.len(),
                    told,
                );
                let refresh = match failure {
                    Failure::Limit {
                        until: Some(at), ..
                    } if *at > now => {
                        let remaining = at.saturating_sub(now);
                        let unit = match remaining {
                            86_400_000.. => 3_600_000,
                            3_600_000.. => 60_000,
                            _ => 1_000,
                        };
                        Some((now.saturating_add(remaining % unit + 1)).min(*at))
                    }
                    _ => None,
                };
                let title = info.title.len();
                let mut full = format!("{}\n{}", info.title, info.text);
                let mono = full.len() + 1;
                if !info.detail.is_empty() {
                    full.push('\n');
                    full.push_str(&info.detail);
                }
                for (i, (r, continued)) in chunks(&full, 12).enumerate() {
                    let last = r.end == full.len();
                    rows.push(Row {
                        key: Key::Failure(id, i),
                        kind: Kind::Failure {
                            title: title.saturating_sub(r.start).min(r.len()),
                            mono: mono.saturating_sub(r.start).min(r.len()),
                            text: full[r].into(),
                            limit: info.limit,
                            refresh,
                            last,
                            choose: info.choose && last,
                            command: info.command.clone(),
                            sign_in: turn
                                .account
                                .filter(|_| info.sign_in)
                                .map(|id| (id, matches!(sign_in, SignIn::Waiting))),
                            continued,
                        },
                    });
                }
            }
        }
    }
}

/// Some agents do one piece of work by themselves in several turns, and the first names them.
fn goes_on(page: &Page, n: usize) -> bool {
    let Some(before) = n.checked_sub(1).map(|n| &page.turns[n]) else {
        return false;
    };
    let turn = &page.turns[n];
    let between = page.items.partition_point(|i| i.id.0 < before.id.0)
        ..page.items.partition_point(|i| i.id.0 < turn.id.0);
    before.by_agent
        && matches!(&before.end, Some(End { at, outcome: Outcome::Completed })
            if turn.at != 0 && *at != 0 && turn.at.saturating_sub(*at) < 60_000)
        && !(page.items[between].iter()).any(|i| matches!(i.content, Content::User(_)))
}

fn empty(item: &Item) -> bool {
    matches!(&item.content,Content::Thinking(text)|Content::Text(text) if text.trim().is_empty())
}

fn message(item: &Item) -> bool {
    matches!(item.content, Content::User(_))
}

fn notice(item: &Item) -> bool {
    matches!(item.content, Content::Notice(_))
}

fn regular_call(item: &Item) -> bool {
    matches!(&item.content,Content::Tool(tool) if tool.kind!=ToolKind::Question)
}

fn agent(item: &Item) -> bool {
    matches!(&item.content, Content::Tool(tool) if tool.kind == ToolKind::Agent)
}

fn summary(group: &[&Item]) -> Kind {
    let mut counts = [0u64; 8];
    for item in group {
        let pictures = looks(item).count();
        counts[7] += pictures as u64;
        if let Content::Tool(tool) = &item.content {
            counts[match tool.kind {
                // It is one of the pictures.
                ToolKind::Read if pictures > 0 => continue,
                ToolKind::Command => 0,
                ToolKind::Read => 1,
                ToolKind::Edit => 2,
                ToolKind::Search => 3,
                ToolKind::Fetch => 4,
                ToolKind::Agent => 5,
                _ => 6,
            }] += 1;
        }
    }
    let mut kinds = vec![];
    for (n, one) in counts.into_iter().zip([
        "command",
        "file",
        "edit",
        "search",
        "page",
        "agent",
        "other call",
        "picture",
    ]) {
        if n == 0 {
            continue;
        }
        kinds.push(match one {
            "file" => format!("{} read", counted(n, one)),
            "search" if n > 1 => format!("{} searches", count(n)),
            _ => counted(n, one),
        });
    }
    Kind::Fold {
        label: format!("Ran {} calls", count(group.len() as u64)).into(),
        detail: kinds.join(", ").into(),
        failed: group.iter().filter(|i| i.status == Status::Failed).count(),
    }
}

impl Model {
    /// Opens a call or a message, and all that it is folded into.
    pub fn unfold(&mut self, page: &Page, item: &Item) {
        if matches!(item.content, Content::Tool(_)) {
            self.open.insert(Key::Call(item.id));
        }
        let Some(turn) = item.turn else {
            return;
        };
        self.open.insert(Key::Work(turn));
        let items = page.items.iter().filter(|i| i.turn == Some(turn));
        let items: Vec<_> = items.filter(|i| !empty(i)).collect();
        let mut groups = items.split(|i| !regular_call(i));
        if let Some(group) = groups.find(|calls| calls.iter().any(|i| i.id == item.id)) {
            self.open.insert(Key::Group(group[0].id));
        }
    }

    pub fn protect(&mut self, page: &Page, previous: &[Row], following: bool) {
        if following && !self.open.iter().any(|key| matches!(key, Key::Call(_))) {
            return;
        }
        let shown: HashMap<_, _> = previous.iter().map(|r| (r.key, &r.kind)).collect();
        let mut keep = Vec::new();
        let reading = |id| {
            shown.contains_key(&Key::Call(id)) && (!following || self.open.contains(&Key::Call(id)))
        };
        let finished = |item: &&Item| {
            let key = Key::Call(item.id);
            item.status != Status::Running
                && self.open.contains(&key)
                && matches!(
                    shown.get(&key),
                    Some(Kind::Call {
                        status: Status::Running,
                        ..
                    })
                )
        };
        for turn in &page.turns {
            let from = page.items.partition_point(|item| item.id.0 < turn.id.0);
            let items: Vec<_> = page.items[from..]
                .iter()
                .take_while(|i| i.turn == Some(turn.id))
                .filter(|i| !empty(i))
                .collect();
            let work = Key::Work(turn.id);
            if turn.end.is_some()
                && !shown.contains_key(&work)
                && !shown.contains_key(&Key::Footer(turn.id))
                && !shown.contains_key(&Key::Failure(turn.id, 0))
                && items.iter().any(|i| {
                    reading(i.id)
                        || (!following
                            && (shown.contains_key(&Key::Answer(i.id, 0))
                                || shown.contains_key(&Key::Thinking(i.id))
                                || shown.contains_key(&Key::Message(i.id, 0))))
                })
            {
                keep.push(work);
            }
            for calls in items.split(|i| !regular_call(i)) {
                let background = turn.end.is_some() && calls.iter().any(finished);
                if background {
                    keep.push(work);
                }
                if calls.len() < 3
                    || (turn.end.is_none()
                        && calls.last().map(|i| i.id) == items.last().map(|i| i.id))
                {
                    continue;
                }
                let key = Key::Group(calls[0].id);
                if background || (!shown.contains_key(&key) && calls.iter().any(|i| reading(i.id)))
                {
                    keep.push(key);
                }
            }
        }
        self.open.extend(keep);
    }
}
