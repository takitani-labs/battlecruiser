//! Which phones may come in. What opens the door is given out once and never kept: here are only hashes.

use super::*;
use crate::system;
use sha2::{Digest as _, Sha256};
use std::net::IpAddr;
use tokio::sync::oneshot;

pub type Hash = [u8; 32];

const CODE_LASTS: Millis = 5 * 60 * 1000;
/// From one address, so that nobody else in the tailnet can use up the code of the person.
const GUESSES: u8 = 5;
/// How old the note about a phone may get while it comes and goes.
const DAY: Millis = 24 * 60 * 60 * 1000;
/// Nothing that looks like something else. A byte picks one of these 32 without a bias.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// What the way in for phones says.
pub enum AtDoor {
    /// Whether it is open now. Every connection from before is gone.
    Access(Access),
    /// Another device came as far as the door, for the first time since it opened.
    Reached,
    Who(Hash, oneshot::Sender<Option<Known>>),
    Pair {
        code: Hash,
        name: &'static str,
        from: IpAddr,
        answer: oneshot::Sender<Paired>,
    },
    Hello(Client, PhoneId),
}

/// Whose token somebody showed, and what else to ask for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Known {
    pub phone: PhoneId,
    pub secret: Hash,
}

pub enum Paired {
    /// What the phone shows from now on.
    In {
        token: String,
        secret: String,
    },
    Wrong,
    /// It was used, it is too old, this address guessed too often, or nobody asked for one.
    NoCode,
}

struct Code {
    hash: Hash,
    until: Millis,
    guesses: HashMap<IpAddr, u8>,
}

pub(super) struct Door {
    pub(super) access: Access,
    reached: bool,
    code: Option<Code>,
    /// Windows that want to hear of the next change.
    waiting: HashMap<Client, (Token, Phones)>,
    /// When a phone was last here, or since when it is, if the database does not have that yet.
    seen: HashMap<PhoneId, Millis>,
    due: bool,
}

pub fn hash(secret: &str) -> Hash {
    Sha256::digest(secret).into()
}

/// Of a code as somebody typed it.
pub fn hash_code(typed: &str) -> Hash {
    let mut code: String = typed.chars().filter(char::is_ascii_alphanumeric).collect();
    code.make_ascii_uppercase();
    hash(&code)
}

fn random() -> Result<Hash, CallError> {
    let mut bytes = [0; 32];
    system::random(&mut bytes).map_err(|_| error(ErrorCode::Internal))?;
    Ok(bytes)
}

fn secret() -> Result<String, CallError> {
    Ok(random()?.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Door {
    /// With what has to be done first.
    pub fn new(db: &Connection) -> Sql<(Self, Vec<Out>)> {
        let allowed = allowed(db)?;
        let door = Self {
            access: if allowed {
                Access::Opening
            } else {
                Access::Off
            },
            reached: false,
            code: None,
            waiting: HashMap::new(),
            seen: HashMap::new(),
            due: false,
        };
        let open = allowed.then_some(Out::Phones(true));
        Ok((door, open.into_iter().collect()))
    }
}

fn allowed(db: &Connection) -> Sql<bool> {
    db.query_row("SELECT allowed FROM phone_access", [], |r| r.get(0))
}

impl Core {
    pub(super) fn phone_call(&mut self, token: Token, call: PhoneCall) -> Sql<()> {
        let result = match call {
            PhoneCall::Watch { known } => {
                let phones = self.phones()?;
                if let Some((before, _)) = self.door.waiting.remove(&token.0) {
                    self.reply(before, Ok(Reply::Phones(phones.clone())));
                }
                if known.as_ref() == Some(&phones) {
                    self.door.waiting.insert(token.0, (token, phones));
                    return Ok(());
                }
                Ok(Reply::Phones(phones))
            }
            PhoneCall::Allow { on: true } if db::off(&self.db)?.contains(&Feature::Phone) => {
                Err(error(ErrorCode::Denied))
            }
            PhoneCall::Allow { on } => {
                self.allow_phones(on)?;
                Ok(Reply::Done)
            }
            PhoneCall::Pair if !matches!(self.door.access, Access::On { .. }) => {
                Err(error(ErrorCode::Gone))
            }
            PhoneCall::Pair => random().map(|bytes| {
                let mut code = String::with_capacity(9);
                for (i, byte) in bytes.iter().take(8).enumerate() {
                    if i == 4 {
                        code.push('-');
                    }
                    code.push(char::from(LETTERS[usize::from(byte % 32)]));
                }
                let until = self.now.saturating_add(CODE_LASTS);
                self.door.code = Some(Code {
                    hash: hash_code(&code),
                    until,
                    guesses: HashMap::new(),
                });
                Reply::PairingCode(PairingCode { code, until })
            }),
            PhoneCall::Forget { phone } => {
                self.close_phones(Some(phone));
                match self
                    .db
                    .execute("DELETE FROM phones WHERE id=?", [phone.0])?
                {
                    0 => Err(error(ErrorCode::NotFound)),
                    _ => Ok(Reply::Done),
                }
            }
        };
        self.tell_of_phones()?;
        self.reply(token, result);
        Ok(())
    }

    pub(super) fn allow_phones(&mut self, on: bool) -> Sql<()> {
        let same = match self.door.access {
            Access::Off => !on,
            Access::Opening | Access::On { .. } => on,
            Access::Blocked { .. } => false,
        };
        if !same {
            self.db.execute("UPDATE phone_access SET allowed=?", [on])?;
            self.door.access = if on { Access::Opening } else { Access::Off };
            self.door.code = None;
            if !on {
                self.db.execute("DELETE FROM phone_alerts", [])?;
                // The windows stop looking, and begin with it when phones may come in again.
                self.clients.values_mut().for_each(|c| c.here = false);
            }
            self.close_phones(None);
            self.out.push(Out::Phones(on));
        }
        Ok(())
    }

    pub(super) fn at_door(&mut self, news: AtDoor) -> Sql<()> {
        match news {
            AtDoor::Access(access) => {
                if allowed(&self.db)? {
                    self.close_phones(None);
                    if !matches!(access, Access::On { .. }) {
                        self.door.code = None;
                    }
                    self.door.access = access;
                    self.door.reached = false;
                }
            }
            AtDoor::Reached => self.door.reached = true,
            AtDoor::Who(token, answer) => {
                let known = self
                    .db
                    .prepare_cached("SELECT id,secret FROM phones WHERE token=?")?
                    .query_row([token], |r| {
                        Ok(Known {
                            phone: PhoneId(r.get(0)?),
                            secret: r.get(1)?,
                        })
                    })
                    .optional()?;
                self.out.push(Out::Known(answer, known));
                return Ok(());
            }
            AtDoor::Pair {
                code,
                name,
                from,
                answer,
            } => {
                let paired = self.pair(code, name, from)?;
                self.out.push(Out::Paired(answer, paired));
            }
            AtDoor::Hello(client, phone) => {
                // It may have been forgotten, or the door closed, since it showed its token.
                let open = matches!(self.door.access, Access::On { .. });
                if !open || !self.comes(phone)? {
                    self.out.push(Out::Drop(client));
                    return Ok(());
                }
                self.clients.insert(
                    client,
                    ClientState {
                        phone: Some(phone),
                        ..ClientState::default()
                    },
                );
                self.welcome(client);
            }
        }
        self.tell_of_phones()
    }

    fn pair(&mut self, code: Hash, name: &str, from: IpAddr) -> Sql<Paired> {
        let now = self.now;
        let Some(open) = self.door.code.as_mut().filter(|c| c.until > now) else {
            return Ok(Paired::NoCode);
        };
        let guesses = open.guesses.entry(from).or_default();
        if *guesses >= GUESSES {
            return Ok(Paired::NoCode);
        }
        if open.hash != code {
            *guesses += 1;
            return Ok(Paired::Wrong);
        }
        let (Ok(token), Ok(secret)) = (secret(), secret()) else {
            return Ok(Paired::NoCode);
        };
        self.door.code = None;
        self.db.execute(
            "INSERT INTO phones(token,secret,name,paired,seen) VALUES(?1,?2,?3,?4,?4)",
            params![hash(&token), hash(&secret), name, now],
        )?;
        Ok(Paired::In { token, secret })
    }

    /// `false` when there is no such phone.
    fn comes(&mut self, phone: PhoneId) -> Sql<bool> {
        let old = self
            .db
            .prepare_cached("SELECT seen=paired OR seen<?2 FROM phones WHERE id=?1")?
            .query_row([phone.0, self.now.saturating_sub(DAY)], |r| r.get(0))
            .optional()?;
        self.door.due |= old == Some(true);
        if old.is_some() && !self.is_here(phone) {
            self.door.seen.insert(phone, self.now);
        }
        Ok(old.is_some())
    }

    fn is_here(&self, phone: PhoneId) -> bool {
        self.clients.values().any(|c| c.phone == Some(phone))
    }

    /// A phone came for the first time, or for the first time in a day.
    pub fn phones_due(&mut self) -> bool {
        std::mem::take(&mut self.door.due)
    }

    /// Writes down when each phone was last here, outside of any batch: a phone that only looks must not end the daemon
    /// because the disk is full, nor make every window wait for the disk.
    pub fn note_phones(&self) {
        for (phone, at) in &self.door.seen {
            let at = if self.is_here(*phone) { self.now } else { *at };
            let _ = self
                .db
                .execute("UPDATE phones SET seen=? WHERE id=?", [at, phone.0]);
        }
    }

    pub(super) fn gone(&mut self, client: Client) -> Sql<()> {
        self.door.waiting.remove(&client);
        let Some(state) = self.clients.remove(&client) else {
            return Ok(());
        };
        if state.check.is_some() {
            self.send(
                self.windows(),
                ServerMsg::RemoteChecks(self.remote_checks()),
            );
        }
        if let Some(phone) = state.phone
            && !self.is_here(phone)
        {
            self.door.seen.insert(phone, self.now);
            self.tell_of_phones()?;
        }
        Ok(())
    }

    /// Of one phone or of all.
    fn close_phones(&mut self, only: Option<PhoneId>) {
        let here = self
            .clients
            .iter()
            .filter_map(|(id, c)| Some((*id, c.phone?)));
        let here: Vec<_> = here
            .filter(|(_, phone)| only.is_none_or(|only| *phone == only))
            .collect();
        for (client, phone) in here {
            self.clients.remove(&client);
            self.door.seen.insert(phone, self.now);
            self.out.push(Out::Drop(client));
        }
    }

    fn phones(&self) -> Sql<Phones> {
        let paired = self
            .db
            .prepare_cached("SELECT id,name,paired,seen FROM phones ORDER BY id")?
            .query_map([], |r| {
                let id = PhoneId(r.get(0)?);
                Ok(Phone {
                    id,
                    name: r.get(1)?,
                    paired: r.get(2)?,
                    seen: match self.door.seen.get(&id) {
                        Some(at) => *at,
                        None => r.get(3)?,
                    },
                    here: self.is_here(id),
                })
            })?
            .collect::<Sql<Vec<_>>>()?;
        let code = self.door.code.as_ref().map(|c| c.until);
        Ok(Phones {
            access: self.door.access.clone(),
            code: code.filter(|until| *until > self.now),
            reached: self.door.reached || paired.iter().any(|p| p.seen > p.paired),
            paired,
        })
    }

    pub(super) fn tell_of_phones(&mut self) -> Sql<()> {
        if self.door.waiting.is_empty() {
            return Ok(());
        }
        let phones = self.phones()?;
        let waiting = std::mem::take(&mut self.door.waiting);
        for (client, (token, known)) in waiting {
            if known == phones {
                self.door.waiting.insert(client, (token, known));
            } else {
                self.reply(token, Ok(Reply::Phones(phones.clone())));
            }
        }
        Ok(())
    }
}
