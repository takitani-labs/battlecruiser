use crate::Millis;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(transparent)]
pub struct PhoneId(pub i64);

/// What a window asks about phones. A phone may not.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PhoneCall {
    /// `Phones`, as soon as they are something else than `known`: at once for `None`, and for the call before this one of
    /// the same client.
    Watch { known: Option<Phones> },
    /// `Done`. It stays like this after a restart. Off closes the port and every connection at once, and keeps who is
    /// paired. On tries again when it is blocked.
    Allow { on: bool },
    /// `PairingCode`, which takes the place of the one before. `Gone` while no phone can reach the daemon.
    Pair,
    /// `Done`. It loses its connection at once, and can only come back with a new code.
    Forget { phone: PhoneId },
}

/// Who may follow and answer from elsewhere.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Phones {
    pub access: Access,
    /// The last code works until then. `None` once a phone used it.
    pub code: Option<Millis>,
    /// In the order in which they were paired.
    pub paired: Vec<Phone>,
    /// Another device got through to the address. Until then a firewall on this computer may keep every phone out.
    pub reached: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Off,
    /// Switched on a moment ago.
    Opening,
    /// What to open on the phone, such as "https://desk.tail1234.ts.net:7447". Followed by "/#" and a code it pairs by
    /// itself, which is what a QR code should hold.
    On {
        url: String,
    },
    /// Switched on, but no phone can reach it. When Tailscale was the reason, it works by itself as soon as that is
    /// connected. After any other one, `Allow` tries again.
    Blocked {
        why: String,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Phone {
    pub id: PhoneId,
    /// What it said it is, as in "iPhone".
    pub name: String,
    pub paired: Millis,
    /// When it was last connected, or since when it is. The same as `paired`: never, so it may not know that it is paired.
    pub seen: Millis,
    /// It is connected now.
    pub here: bool,
}

/// What a phone says first: `ClientMsg::Hello` and one field more. After `Welcome` it speaks like a window.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum PhoneMsg {
    /// `secret` is what its page got when it was paired and keeps for itself, because a browser sends the cookie to every
    /// port of a machine.
    Hello {
        proto: u32,
        build: String,
        secret: Option<String>,
    },
}

/// How a WebSocket ends when that is not the right secret. The phone has to be paired again.
pub const WRONG_SECRET: u16 = 4001;

/// Lets one phone in. It is shown to the person and nowhere else, so `Debug` leaves it out.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct PairingCode {
    /// As in "7KQ2-MX4P". Capital letters and the dash do not matter.
    pub code: String,
    pub until: Millis,
}

impl fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingCode")
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PushCall {
    /// `Push`
    Read,
    /// `Done`. `to` is where they go; who wants nothing needs none. One comes at once when something is wanted for the
    /// first time, so that the person sees that it works.
    Set { wants: Wants, to: Option<Address> },
}

/// `Default` is nothing.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wants {
    /// An agent asks something.
    pub asks: bool,
    /// The turn of an agent ended, and the person did not stop it.
    pub ends: bool,
}

/// Where the browser of a phone takes notifications, as its `PushSubscription` says it, in base64url without padding.
/// Whoever has it can send to the phone, so `Debug` leaves it out.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Address {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Address").finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Push {
    /// The public half of the daemon's key, for `PushManager.subscribe`: 65 bytes in base64url.
    pub key: String,
    pub wants: Wants,
    /// The push service refused the address of this phone, so its browser needs another one.
    pub lost: bool,
}
