//! Which notifications go to which phones, and what they say.

use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _};
use std::fmt;

const WINDOW: Millis = 5 * 60 * 1000;
const MAX_TITLE: usize = 100;
const MAX_TEXT: usize = 300;
const MAX_ENDPOINT: usize = 2048;

const WELCOME_TITLE: &str = "Battlecruiser";
const WELCOME_TEXT: &str =
    "Notifications are on. You hear from your agents here when nobody is at the computer.";

/// One notification for one phone, ready to encrypt and send. Leaves out secrets and text in `Debug`.
pub struct Delivery {
    pub phone: PhoneId,
    pub address: Address,
    pub key: Vec<u8>,
    pub thread: Option<ThreadId>,
    pub title: String,
    pub text: String,
    pub at: Millis,
    pub quiet: bool,
}

impl fmt::Debug for Delivery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Delivery")
            .field("phone", &self.phone)
            .field("thread", &self.thread)
            .field("at", &self.at)
            .field("quiet", &self.quiet)
            .finish_non_exhaustive()
    }
}

pub(crate) fn public_key(pkcs8: &[u8]) -> Option<String> {
    let pair = EcdsaKeyPair::from_pkcs8(
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        pkcs8,
        &SystemRandom::new(),
    )
    .ok()?;
    Some(URL_SAFE_NO_PAD.encode(pair.public_key().as_ref()))
}

fn validate_address(address: &Address) -> bool {
    if address.endpoint.len() > MAX_ENDPOINT
        || address.endpoint.contains('#')
        || !address.endpoint.bytes().all(|b| b > 0x20 && b < 0x7f)
    {
        return false;
    }
    let Ok(uri) = address.endpoint.parse::<hyper::Uri>() else {
        return false;
    };
    if uri.scheme_str() != Some("https") {
        return false;
    }
    let Some(authority) = uri.authority() else {
        return false;
    };
    if authority.as_str().contains('@') || authority.host().is_empty() {
        return false;
    }
    let Ok(p256dh) = URL_SAFE_NO_PAD.decode(&address.p256dh) else {
        return false;
    };
    if p256dh.len() != 65 || p256dh[0] != 4 {
        return false;
    }
    let Ok(auth) = URL_SAFE_NO_PAD.decode(&address.auth) else {
        return false;
    };
    auth.len() == 16
}

fn bad_address() -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: "This browser gave no address that works.".into(),
    }
}

fn dropped(c: char) -> bool {
    (!c.is_whitespace() && c.is_control())
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn strip_dropped(text: &str) -> String {
    text.chars().filter(|&c| !dropped(c)).collect()
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out
}

fn clean(text: &str) -> String {
    collapse_whitespace(&strip_dropped(text))
}

fn clean_agent(text: &str) -> String {
    let filtered = strip_dropped(text);
    let mut out = String::with_capacity(filtered.len());
    for line in filtered.lines() {
        let mut rest = line.trim_start();
        loop {
            if let Some(after) = rest.strip_prefix('#') {
                rest = after.trim_start_matches('#').trim_start();
            } else if let Some(after) = rest.strip_prefix('>') {
                rest = after.trim_start();
            } else {
                break;
            }
        }
        if !rest.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(rest);
        }
    }
    let plain = out.replace("**", "").replace('`', "");
    collapse_whitespace(&plain)
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('…');
    out
}

fn with_word(word: &str, extra: &str) -> String {
    let full = if extra.is_empty() {
        word.to_owned()
    } else {
        format!("{word}: {extra}")
    };
    cut(&full, MAX_TEXT)
}

struct LastTurn {
    id: TurnId,
    by_agent: bool,
    outcome: Outcome,
}

fn last_ended_turn(db: &Connection, thread: ThreadId) -> Sql<Option<LastTurn>> {
    db.prepare_cached(
        "SELECT id,by_agent,outcome FROM turns WHERE thread=? AND ended IS NOT NULL
         ORDER BY id DESC LIMIT 1",
    )?
    .query_row([thread.0], |r| {
        Ok(LastTurn {
            id: TurnId(r.get(0)?),
            by_agent: r.get(1)?,
            outcome: db::read(r, 2)?,
        })
    })
    .optional()
}

fn last_agent_text(
    db: &Connection,
    thread: ThreadId,
    turn: TurnId,
    run: Option<&Run>,
) -> Sql<String> {
    let streaming = run.and_then(|run| {
        run.streaming.values().rev().find_map(|item| {
            if item.turn != Some(turn) || run.hidden.contains_key(&item.id) {
                return None;
            }
            let Content::Text(text) = &item.content else {
                return None;
            };
            let cleaned = clean_agent(text);
            (!cleaned.is_empty()).then_some((item.id, cleaned))
        })
    });
    let floor = streaming.as_ref().map_or(turn.0, |(id, _)| id.0);
    let mut stmt = db.prepare_cached(
        "SELECT id,content FROM items
         WHERE thread=?1 AND turn=?2 AND parent IS NULL AND id>?3 AND content LIKE '{\"text\":%'
         ORDER BY id DESC",
    )?;
    let mut rows = stmt.query(params![thread.0, turn.0, floor])?;
    while let Some(row) = rows.next()? {
        if let Ok(Content::Text(text)) = db::read::<Content>(row, 1) {
            let cleaned = clean_agent(&text);
            if !cleaned.is_empty() {
                return Ok(cleaned);
            }
        }
    }
    Ok(streaming.map_or_else(String::new, |(_, text)| text))
}

fn body_text(
    db: &Connection,
    row: &Thread,
    run: Option<&Run>,
    last: Option<&LastTurn>,
) -> Sql<String> {
    let asks = run.map_or(&[][..], |r| &r.live.asks);
    Ok(match row.state {
        State::Question => {
            let extra = asks
                .iter()
                .find_map(|open| match &open.ask {
                    Ask::Questions(questions) => questions.first().map(|q| clean(&q.text)),
                    _ => None,
                })
                .unwrap_or_default();
            with_word("Question", &extra)
        }
        State::Approval => {
            let extra = asks
                .iter()
                .find_map(|open| match &open.ask {
                    Ask::Approval { title, subject, .. } => {
                        let title = clean(title);
                        let subject = clean(subject);
                        Some(match (title.is_empty(), subject.is_empty()) {
                            (false, false) => format!("{title}: {subject}"),
                            (false, true) => title,
                            (true, false) => subject,
                            (true, true) => String::new(),
                        })
                    }
                    _ => None,
                })
                .unwrap_or_default();
            with_word("Approval", &extra)
        }
        State::Idle | State::Background => {
            let word = if row.state == State::Background {
                "Background"
            } else {
                "Done"
            };
            let extra = match last {
                Some(turn) => last_agent_text(db, row.id, turn.id, run)?,
                None => String::new(),
            };
            with_word(word, &extra)
        }
        State::Limited { .. } => {
            let extra = match last.map(|t| &t.outcome) {
                Some(Outcome::Failed(Failure::Limit { name, .. })) => clean(name),
                _ => String::new(),
            };
            with_word("Limit", &extra)
        }
        State::Failed => {
            let extra = match last.map(|t| &t.outcome) {
                Some(Outcome::Failed(Failure::Agent { message })) => message
                    .lines()
                    .map(clean)
                    .find(|line| !line.is_empty())
                    .unwrap_or_default(),
                Some(Outcome::Failed(Failure::SignedOut { .. })) => "It is signed out.".into(),
                Some(Outcome::Failed(Failure::NoProgram { .. })) => {
                    "Its program is not there.".into()
                }
                Some(Outcome::Failed(Failure::NoFolder { .. })) => "The folder is gone.".into(),
                Some(Outcome::Failed(Failure::NoSession | Failure::SessionLost)) => {
                    "Its conversation is gone.".into()
                }
                Some(Outcome::Failed(Failure::Exited { .. })) => "It stopped unexpectedly.".into(),
                Some(Outcome::Failed(Failure::DaemonStopped)) => "The daemon stopped.".into(),
                Some(Outcome::Failed(Failure::Limit { name, .. })) => clean(name),
                _ => String::new(),
            };
            with_word("Failed", &extra)
        }
        State::Working => String::new(),
    })
}

impl Core {
    fn anyone_here(&self) -> bool {
        self.clients.values().any(|c| c.here)
    }

    fn push_disabled(&self) -> bool {
        (self.stopping && self.next_program.is_none()) || self.door.access == Access::Off
    }

    fn push_key(&self) -> Sql<Option<Vec<u8>>> {
        let existing: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT key FROM phone_access")?
            .query_row([], |r| r.get(0))?;
        if let Some(key) = existing {
            return Ok(Some(key));
        }
        let Ok(doc) =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
        else {
            return Ok(None);
        };
        let key = doc.as_ref().to_vec();
        self.db
            .prepare_cached("UPDATE phone_access SET key=?")?
            .execute([&key])?;
        Ok(Some(key))
    }

    pub(super) fn push_call(&mut self, token: Token, call: PushCall) -> Sql<()> {
        let Some(phone) = self.clients.get(&token.0).and_then(|c| c.phone) else {
            self.reply(token, Err(error(ErrorCode::Denied)));
            return Ok(());
        };
        let result = match call {
            PushCall::Read => {
                let Some(key) = self.push_key()?.and_then(|pkcs8| public_key(&pkcs8)) else {
                    self.reply(token, Err(error(ErrorCode::Internal)));
                    return Ok(());
                };
                let (wants, lost) = self
                    .db
                    .prepare_cached(
                        "SELECT asks,ends,address IS NULL FROM phone_push WHERE phone=?",
                    )?
                    .query_row([phone.0], |r| {
                        Ok((
                            Wants {
                                asks: r.get(0)?,
                                ends: r.get(1)?,
                            },
                            r.get(2)?,
                        ))
                    })
                    .optional()?
                    .unwrap_or_default();
                Ok(Reply::Push(Push { key, wants, lost }))
            }
            PushCall::Set { wants, to } => {
                if !wants.asks && !wants.ends {
                    self.db
                        .prepare_cached("DELETE FROM phone_push WHERE phone=?")?
                        .execute([phone.0])?;
                    Ok(Reply::Done)
                } else if let Some(address) = to.filter(validate_address) {
                    let stored = db::json(&address)?;
                    let existing: Option<(bool, bool, Option<String>)> = self
                        .db
                        .prepare_cached("SELECT asks,ends,address FROM phone_push WHERE phone=?")?
                        .query_row([phone.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                        .optional()?;
                    let same = existing.as_ref().is_some_and(|(a, e, s)| {
                        *a == wants.asks
                            && *e == wants.ends
                            && s.as_deref() == Some(stored.as_str())
                    });
                    if !same {
                        self.db
                            .prepare_cached(
                                "INSERT INTO phone_push(phone,asks,ends,address) VALUES(?1,?2,?3,?4)
                                 ON CONFLICT(phone) DO UPDATE SET asks=excluded.asks,ends=excluded.ends,address=excluded.address",
                            )?
                            .execute(params![phone.0, wants.asks, wants.ends, stored])?;
                        if existing.is_none()
                            && !self.push_disabled()
                            && let Some(key) = self.push_key()?
                        {
                            self.out.push(Out::Push(Delivery {
                                phone,
                                address,
                                key,
                                thread: None,
                                title: WELCOME_TITLE.into(),
                                text: WELCOME_TEXT.into(),
                                at: self.now,
                                quiet: false,
                            }));
                        }
                    }
                    Ok(Reply::Done)
                } else {
                    Err(bad_address())
                }
            }
        };
        self.reply(token, result);
        Ok(())
    }

    pub(super) fn away(&mut self, token: Token, since: Option<Millis>) -> Sql<()> {
        if let Some(client) = self.clients.get_mut(&token.0) {
            client.here = since.is_none();
        }
        if let Some(since) = since
            && !self.anyone_here()
        {
            self.flush_alerts(since)?;
        }
        self.reply(token, Ok(Reply::Done));
        Ok(())
    }

    pub(super) fn push_dead(&mut self, phone: PhoneId, address: &Address) -> Sql<()> {
        let stored = db::json(address)?;
        self.db
            .prepare_cached("UPDATE phone_push SET address=NULL WHERE phone=?1 AND address=?2")?
            .execute(params![phone.0, stored])?;
        Ok(())
    }

    pub(super) fn on_publish(&mut self, run: &Run, before: &Thread, ended: bool) -> Sql<()> {
        if self.push_disabled() || run.row.closed.is_some() || run.row.snoozed.is_some() {
            return Ok(());
        }
        let needs = run.row.needs_you() && !before.needs_you();
        let finished = ended && run.turn.is_none() && run.row.unseen && !run.row.needs_you();
        if !needs && !finished {
            return Ok(());
        }
        if self.anyone_here() {
            self.db
                .prepare_cached("INSERT OR REPLACE INTO phone_alerts(thread,at) VALUES(?1,?2)")?
                .execute(params![run.row.id.0, self.now])?;
        } else {
            self.db
                .prepare_cached("DELETE FROM phone_alerts WHERE thread=?")?
                .execute([run.row.id.0])?;
            let deliveries = self.build_deliveries(&run.row, Some(run), self.now)?;
            self.out.extend(deliveries.into_iter().map(Out::Push));
        }
        Ok(())
    }

    fn flush_alerts(&mut self, since: Millis) -> Sql<()> {
        if self.push_disabled() {
            return Ok(());
        }
        let alerts: Vec<(ThreadId, Millis)> = {
            let mut stmt = self
                .db
                .prepare_cached("SELECT thread,at FROM phone_alerts ORDER BY thread")?;
            let rows = stmt.query_map([], |r| Ok((ThreadId(r.get(0)?), r.get(1)?)))?;
            rows.collect::<Sql<_>>()?
        };
        if alerts.is_empty() {
            return Ok(());
        }
        self.db
            .prepare_cached("DELETE FROM phone_alerts")?
            .execute([])?;
        let mut all = vec![];
        for (id, at) in alerts {
            let active = self.active.get(&id);
            let loaded;
            let row = match active {
                Some(run) => &run.row,
                None => match db::thread(&self.db, id)? {
                    Some(row) => {
                        loaded = row;
                        &loaded
                    }
                    None => continue,
                },
            };
            if row.closed.is_some() || row.snoozed.is_some() {
                continue;
            }
            if !row.needs_you() {
                let runs = match active {
                    Some(run) => run.turn.is_some(),
                    None => self
                        .db
                        .prepare_cached(
                            "SELECT EXISTS(SELECT 1 FROM turns WHERE thread=? AND ended IS NULL)",
                        )?
                        .query_row([id.0], |r| r.get(0))?,
                };
                if runs {
                    continue;
                }
                let recent_unseen = row.unseen && since.saturating_sub(at) < WINDOW;
                if !(at >= since || recent_unseen) {
                    continue;
                }
            }
            all.extend(self.build_deliveries(row, active, at)?);
        }
        self.out.extend(all.into_iter().map(Out::Push));
        Ok(())
    }

    fn build_deliveries(&self, row: &Thread, run: Option<&Run>, at: Millis) -> Sql<Vec<Delivery>> {
        let last = last_ended_turn(&self.db, row.id)?;
        if !row.needs_you()
            && last
                .as_ref()
                .is_none_or(|turn| turn.outcome == Outcome::Stopped)
        {
            return Ok(vec![]);
        }
        let column = if row.needs_you() { "asks" } else { "ends" };
        let sql = format!(
            "SELECT phone,address FROM phone_push WHERE {column}=1 AND address IS NOT NULL ORDER BY phone"
        );
        let recipients: Vec<(PhoneId, Address)> = {
            let mut stmt = self.db.prepare_cached(&sql)?;
            let rows = stmt.query_map([], |r| {
                let phone = PhoneId(r.get(0)?);
                Ok(db::read::<Address>(r, 1)
                    .ok()
                    .map(|address| (phone, address)))
            })?;
            rows.collect::<Sql<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect()
        };
        if recipients.is_empty() {
            return Ok(vec![]);
        }
        let Some(key) = self.push_key()? else {
            return Ok(vec![]);
        };
        let title = cut(&clean(&row.title), MAX_TITLE);
        let text = body_text(&self.db, row, run, last.as_ref())?;
        if text.is_empty() {
            return Ok(vec![]);
        }
        let quiet = row.state == State::Background && last.is_some_and(|t| t.by_agent);
        Ok(recipients
            .into_iter()
            .map(|(phone, address)| Delivery {
                phone,
                address,
                key: key.clone(),
                thread: Some(row.id),
                title: title.clone(),
                text: text.clone(),
                at,
                quiet,
            })
            .collect())
    }
}
