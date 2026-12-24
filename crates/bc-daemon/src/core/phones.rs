//! Which phones may come in. What opens the door is given out once and never kept: here are only hashes.

use super::*;
use sha2::{Digest as _, Sha256};
use std::io::Read as _;
use tokio::sync::oneshot;

pub type Hash = [u8; 32];

const CODE_LASTS: Millis = 5 * 60 * 1000;
const GUESSES: u8 = 5;
/// Nothing that looks like something else. A byte picks one of these 32 without a bias.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// What the way in for phones says.
pub enum AtDoor {
    /// Whether it is open now. Every connection from before is gone.
    Access(Access),
    Who(Hash, oneshot::Sender<Option<PhoneId>>),
    Pair {
        code: Hash,
        name: String,
        answer: oneshot::Sender<Paired>,
    },
    Hello(Client, PhoneId),
}

pub enum Paired {
    /// What the phone shows from now on.
    Token(String),
    Wrong,
    /// It was used, it is too old, somebody guessed too often, or nobody asked for one.
    NoCode,
}

struct Code {
    hash: Hash,
    until: Millis,
    guesses: u8,
}

pub(super) struct Door {
    access: Access,
    code: Option<Code>,
    /// Windows that want to hear of the next change.
    waiting: HashMap<Client, (Token, Phones)>,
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
    let source = std::fs::File::open("/dev/urandom");
    source
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|_| error(ErrorCode::Internal))?;
    Ok(bytes)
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
            code: None,
            waiting: HashMap::new(),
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
            PhoneCall::Allow { on } => {
                let same = match self.door.access {
                    Access::Off => !on,
                    Access::Opening | Access::On { .. } => on,
                    Access::Blocked { .. } => false,
                };
                if !same {
                    self.db.execute("UPDATE phone_access SET allowed=?", [on])?;
                    self.door.access = if on { Access::Opening } else { Access::Off };
                    self.door.code = None;
                    self.close_phones(None)?;
                    self.out.push(Out::Phones(on));
                }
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
                    guesses: 0,
                });
                Reply::PairingCode(PairingCode { code, until })
            }),
            PhoneCall::Forget { phone } => {
                self.close_phones(Some(phone))?;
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

    pub(super) fn at_door(&mut self, news: AtDoor) -> Sql<()> {
        match news {
            AtDoor::Access(access) => {
                if allowed(&self.db)? {
                    self.close_phones(None)?;
                    if !matches!(access, Access::On { .. }) {
                        self.door.code = None;
                    }
                    self.door.access = access;
                }
            }
            AtDoor::Who(token, answer) => {
                let phone = self
                    .db
                    .prepare_cached("SELECT id FROM phones WHERE token=?")?
                    .query_row([token], |r| r.get(0).map(PhoneId))
                    .optional()?;
                self.out.push(Out::Known(answer, phone));
                return Ok(());
            }
            AtDoor::Pair { code, name, answer } => {
                let paired = self.pair(code, &name)?;
                self.out.push(Out::Paired(answer, paired));
            }
            AtDoor::Hello(client, phone) => {
                // It may have been forgotten, or the door closed, since it showed its token.
                let open = matches!(self.door.access, Access::On { .. });
                if !open || !self.saw(phone)? {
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

    fn pair(&mut self, code: Hash, name: &str) -> Sql<Paired> {
        let now = self.now;
        let Some(open) = self.door.code.as_mut().filter(|c| c.until > now) else {
            return Ok(Paired::NoCode);
        };
        if open.hash != code {
            open.guesses += 1;
            if open.guesses >= GUESSES {
                self.door.code = None;
            }
            return Ok(Paired::Wrong);
        }
        let Ok(bytes) = random() else {
            return Ok(Paired::NoCode);
        };
        self.door.code = None;
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        self.db.execute(
            "INSERT INTO phones(token,name,paired,seen) VALUES(?1,?2,?3,?3)",
            params![hash(&token), name, now],
        )?;
        Ok(Paired::Token(token))
    }

    /// `false` when there is no such phone.
    fn saw(&self, phone: PhoneId) -> Sql<bool> {
        let row = self
            .db
            .prepare_cached("UPDATE phones SET seen=? WHERE id=?")?
            .execute([self.now, phone.0])?;
        Ok(row > 0)
    }

    pub(super) fn gone(&mut self, client: Client) -> Sql<()> {
        self.door.waiting.remove(&client);
        if let Some(phone) = self.clients.remove(&client).and_then(|c| c.phone) {
            self.saw(phone)?;
            self.tell_of_phones()?;
        }
        Ok(())
    }

    /// Of one phone or of all.
    fn close_phones(&mut self, only: Option<PhoneId>) -> Sql<()> {
        let here = self
            .clients
            .iter()
            .filter_map(|(id, c)| Some((*id, c.phone?)));
        let here: Vec<_> = here
            .filter(|(_, phone)| only.is_none_or(|only| *phone == only))
            .collect();
        for (client, phone) in here {
            self.clients.remove(&client);
            self.saw(phone)?;
            self.out.push(Out::Drop(client));
        }
        Ok(())
    }

    fn phones(&self) -> Sql<Phones> {
        let here: HashSet<_> = self.clients.values().filter_map(|c| c.phone).collect();
        let paired = self
            .db
            .prepare_cached("SELECT id,name,paired,seen FROM phones ORDER BY id")?
            .query_map([], |r| {
                let id = PhoneId(r.get(0)?);
                Ok(Phone {
                    id,
                    name: r.get(1)?,
                    paired: r.get(2)?,
                    seen: r.get(3)?,
                    here: here.contains(&id),
                })
            })?
            .collect::<Sql<_>>()?;
        let code = self.door.code.as_ref().map(|c| c.until);
        Ok(Phones {
            access: self.door.access.clone(),
            code: code.filter(|until| *until > self.now),
            paired,
        })
    }

    fn tell_of_phones(&mut self) -> Sql<()> {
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
