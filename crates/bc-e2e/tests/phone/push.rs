//! End-to-end Web Push delivery over real TLS sockets to a push service in the test process.

use super::*;
use crate::support::https::{self, Mode, Received, Server as PushServer};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use ring::{aead, hkdf};
use std::collections::HashSet;

/// Uncompressed P-256 generator G (private scalar = 1), so ECDH(1, as_public) = as_public.x.
const P256_G: [u8; 65] = [
    0x04, 0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40,
    0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45, 0xd8, 0x98, 0xc2,
    0x96, 0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e,
    0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68, 0x37, 0xbf, 0x51,
    0xf5,
];

struct KeyLen(usize);

impl hkdf::KeyType for KeyLen {
    fn len(&self) -> usize {
        self.0
    }
}

fn decrypt_rfc8291(body: &[u8], auth: &[u8; 16]) -> serde_json::Value {
    assert!(body.len() > 16 + 4 + 1 + 65 + 16);
    let salt = &body[0..16];
    let rs = u32::from_be_bytes(body[16..20].try_into().unwrap());
    assert_eq!(rs, 4096);
    assert_eq!(body[20], 65);
    let as_public = &body[21..86];
    assert_eq!(as_public[0], 4);
    let ecdh_secret = &as_public[1..33];

    let prk_key = hkdf::Salt::new(hkdf::HKDF_SHA256, auth).extract(ecdh_secret);
    let mut ikm = [0u8; 32];
    prk_key
        .expand(&[b"WebPush: info\0", &P256_G, as_public], KeyLen(32))
        .unwrap()
        .fill(&mut ikm)
        .unwrap();
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(&ikm);
    let mut cek = [0u8; 16];
    prk.expand(&[b"Content-Encoding: aes128gcm\0"], KeyLen(16))
        .unwrap()
        .fill(&mut cek)
        .unwrap();
    let mut nonce = [0u8; 12];
    prk.expand(&[b"Content-Encoding: nonce\0"], KeyLen(12))
        .unwrap()
        .fill(&mut nonce)
        .unwrap();

    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
    let mut plaintext = body[86..].to_vec();
    let plain = key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::empty(),
            &mut plaintext,
        )
        .unwrap();
    let trimmed = plain.iter().rposition(|&b| b != 0).unwrap();
    assert_eq!(plain[trimmed], 2, "missing RFC 8188 final delimiter");
    serde_json::from_slice(&plain[..trimmed]).unwrap()
}

fn push_home(script: &str) -> Home {
    let mut home = home(script);
    https::trust(&mut home);
    home
}

fn address(server: &PushServer, path: &str, auth: [u8; 16]) -> Address {
    Address {
        endpoint: server.endpoint(path),
        p256dh: URL_SAFE_NO_PAD.encode(P256_G),
        auth: URL_SAFE_NO_PAD.encode(auth),
    }
}

fn verify_vapid(received: &Received, expected_key: &str) {
    let auth = received.headers.get("authorization").unwrap();
    let rest = auth.strip_prefix("vapid t=").unwrap();
    let (jwt, key) = rest.split_once(", k=").unwrap();
    assert_eq!(key, expected_key);
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);
    let pub_bytes = URL_SAFE_NO_PAD.decode(key).unwrap();
    let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    let input = format!("{}.{}", parts[0], parts[1]);
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_bytes)
        .verify(input.as_bytes(), &sig)
        .unwrap();
}

#[test]
fn welcome_deferred_while_here_flushed_when_away_and_question_at_once() {
    let server = PushServer::start();
    let script = concat!(
        "in m1\nout begin\nout read\nout text\nout All done here\nout finish\nout done\n",
        "in m2\nout begin\nout read\nout choose\ngate next\nout done\neof"
    );
    let mut home = push_home(script);
    let mut window = home.start();
    let site = Site::open(&mut window);
    let mut phone = site.talk(&site.pair(&mut window));

    let Reply::Push(info) = phone.call(Call::Push {
        call: PushCall::Read,
    }) else {
        panic!()
    };
    let auth = [11u8; 16];
    let addr = address(&server, "/phone1", auth);
    assert_eq!(
        phone.call(Call::Push {
            call: PushCall::Set {
                wants: Wants {
                    asks: true,
                    ends: true
                },
                to: Some(addr),
            }
        }),
        Reply::Done
    );

    // 1) Welcome notification arrives at once.
    let first = server.recv(WAIT);
    assert_eq!(first.path, "/phone1");
    assert_eq!(first.headers.get("ttl").map(String::as_str), Some("86400"));
    assert_eq!(
        first.headers.get("urgency").map(String::as_str),
        Some("high")
    );
    assert!(!first.headers.contains_key("topic"));
    verify_vapid(&first, &info.key);
    let json = decrypt_rfc8291(&first.body, &auth);
    assert_eq!(json["thread"], serde_json::Value::Null);
    assert_eq!(json["title"], "Battlecruiser");
    assert_eq!(
        json["text"],
        "Notifications are on. You hear from your agents here when nobody is at the computer."
    );

    // 2) Window says somebody is here; turn ends -> nothing arrives.
    assert_eq!(window.call(Call::Away { since: None }), Reply::Done);
    window.start(&home);
    window.ended();
    assert!(server.try_recv(Duration::from_millis(300)).is_none());

    // 3) Window says they went -> turn-ended notification arrives!
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as Millis;
    assert_eq!(window.call(Call::Away { since: Some(since) }), Reply::Done);
    let ended = server.recv(WAIT);
    assert_eq!(
        ended.headers.get("topic").map(String::as_str),
        Some("0000000000000001")
    );
    verify_vapid(&ended, &info.key);
    let json = decrypt_rfc8291(&ended.body, &auth);
    assert_eq!(json["thread"], 1);
    assert_eq!(json["text"], "Done: All done here");
    assert_eq!(json["quiet"], false);

    // 4) Question arrives at once while nobody is here.
    assert_eq!(window.call(send(2, 1)), Reply::Done);
    let asked = server.recv(WAIT);
    let json = decrypt_rfc8291(&asked.body, &auth);
    assert_eq!(json["thread"], 1);
    assert_eq!(json["text"], "Question: Which one?");

    home.gate("next");
    home.stop(false);
}

#[test]
fn retry_on_500_and_dead_on_410_heals_with_new_address() {
    let server = PushServer::start();
    server.set_modes("/retry", [Mode::Status(500), Mode::Status(201)]);
    server.set_modes("/dead", [Mode::Status(410)]);
    server.set_modes("/alive", [Mode::Status(201)]);

    let script = concat!(
        "in m1\nout begin\nout read\nout text\nout First\nout finish\nout done\n",
        "in m2\nout begin\nout read\nout text\nout Second\nout finish\nout done\n",
        "in m3\nout begin\nout read\nout text\nout Third\nout finish\nout done\neof"
    );
    let mut home = push_home(script);
    let mut window = home.start();
    let site = Site::open(&mut window);
    let mut phone1 = site.talk(&site.pair(&mut window));
    let mut phone2 = site.talk(&site.pair(&mut window));

    let auth1 = [21u8; 16];
    let auth2 = [22u8; 16];
    phone1.call(Call::Push {
        call: PushCall::Read,
    });
    phone2.call(Call::Push {
        call: PushCall::Read,
    });

    // Phone 1 hits 500 first, retries after 5 s and succeeds with 201!
    assert_eq!(
        phone1.call(Call::Push {
            call: PushCall::Set {
                wants: Wants {
                    asks: false,
                    ends: true
                },
                to: Some(address(&server, "/retry", auth1)),
            }
        }),
        Reply::Done
    );
    let first_try = server.recv(WAIT);
    assert_eq!(first_try.path, "/retry");
    let second_try = server.recv(WAIT);
    assert_eq!(second_try.path, "/retry");
    assert_eq!(
        decrypt_rfc8291(&second_try.body, &auth1)["title"],
        "Battlecruiser"
    );

    // Phone 2 gets 410 on welcome -> address is forgotten while wishes stay.
    assert_eq!(
        phone2.call(Call::Push {
            call: PushCall::Set {
                wants: Wants {
                    asks: false,
                    ends: true
                },
                to: Some(address(&server, "/dead", auth2)),
            }
        }),
        Reply::Done
    );
    let dead = server.recv(WAIT);
    assert_eq!(dead.path, "/dead");

    // Wait until the daemon forgets phone2's address, then trigger a turn: only phone1 gets it.
    let db_path = home.path("state/state.db");
    until(WAIT, || {
        let db = rusqlite::Connection::open(&db_path).ok()?;
        let stored: Option<String> = db
            .query_row("SELECT address FROM phone_push WHERE phone=2", [], |r| {
                r.get(0)
            })
            .ok()?;
        stored.is_none().then_some(())
    });

    window.start(&home);
    window.ended();
    let got = server.recv(WAIT);
    assert_eq!(got.path, "/retry");
    assert!(
        server.try_recv(Duration::from_millis(300)).is_none(),
        "dead phone gets nothing"
    );

    // Phone 2 heals by calling Set with a new address -> next turn goes to /alive too!
    let Reply::Push(info) = phone2.call(Call::Push {
        call: PushCall::Read,
    }) else {
        panic!()
    };
    assert_eq!(
        info.wants,
        Wants {
            asks: false,
            ends: true
        }
    );
    assert!(info.lost);
    assert_eq!(
        phone2.call(Call::Push {
            call: PushCall::Set {
                wants: info.wants,
                to: Some(address(&server, "/alive", auth2)),
            }
        }),
        Reply::Done
    );
    let Reply::Push(healed) = phone2.call(Call::Push {
        call: PushCall::Read,
    }) else {
        panic!()
    };
    assert!(!healed.lost);
    assert!(
        server.try_recv(Duration::from_millis(200)).is_none(),
        "no second welcome"
    );

    assert_eq!(window.call(send(2, 1)), Reply::Done);
    let mut paths = vec![server.recv(WAIT).path, server.recv(WAIT).path];
    paths.sort();
    assert_eq!(paths, vec!["/alive", "/retry"]);

    home.stop(false);
}

#[test]
fn slow_and_endless_push_services_do_not_block_another_phone() {
    let server = PushServer::start();
    server.set_modes("/hang", [Mode::Hang]);
    server.set_modes("/endless", [Mode::Endless]);
    server.set_modes("/fast", [Mode::Status(201)]);

    let script = "in m1\nout begin\nout read\nout text\nout Quick reply\nout finish\nout done\neof";
    let mut home = push_home(script);
    let mut window = home.start();
    let site = Site::open(&mut window);

    let mut p_hang = site.talk(&site.pair(&mut window));
    let mut p_endless = site.talk(&site.pair(&mut window));
    let mut p_fast = site.talk(&site.pair(&mut window));

    let auth = [33u8; 16];
    for (phone, path) in [
        (&mut p_hang, "/hang"),
        (&mut p_endless, "/endless"),
        (&mut p_fast, "/fast"),
    ] {
        phone.call(Call::Push {
            call: PushCall::Read,
        });
        phone.call(Call::Push {
            call: PushCall::Set {
                wants: Wants {
                    asks: false,
                    ends: true,
                },
                to: Some(address(&server, path, auth)),
            },
        });
    }

    // Wait until all three welcomes arrive so /hang and /endless hold open connections when the turn begins.
    let mut welcomes = HashSet::new();
    let deadline = Instant::now() + WAIT;
    while welcomes.len() < 3 && Instant::now() < deadline {
        let msg = server.recv(Duration::from_secs(5));
        welcomes.insert(msg.path);
    }
    assert_eq!(
        welcomes,
        HashSet::from(["/hang".into(), "/endless".into(), "/fast".into()])
    );

    // Now finish a turn: fast phone receives it promptly even while /hang and /endless are active.
    let start = Instant::now();
    window.start(&home);
    window.ended();
    let mut got_done = false;
    while start.elapsed() < Duration::from_secs(5) {
        if let Some(msg) = server.try_recv(Duration::from_secs(5))
            && msg.path == "/fast"
        {
            let json = decrypt_rfc8291(&msg.body, &auth);
            if json["text"] == "Done: Quick reply" {
                got_done = true;
                break;
            }
        }
    }
    assert!(got_done, "fast phone notification was delayed or blocked");
    home.stop(true);
}

#[test]
fn daemon_log_never_contains_endpoint_keys_or_notification_text() {
    let server = PushServer::start();
    server.set_modes("/secret-endpoint-xyz", [Mode::Status(400)]);

    let script = "in m1\nout begin\nout read\nout text\nout SecretAgentReplyToken999\nout finish\nout done\neof";
    let mut home = push_home(script);
    let mut window = home.start();
    let site = Site::open(&mut window);
    let mut phone = site.talk(&site.pair(&mut window));

    let Reply::Push(info) = phone.call(Call::Push {
        call: PushCall::Read,
    }) else {
        panic!()
    };
    let auth = [44u8; 16];
    let addr = address(&server, "/secret-endpoint-xyz", auth);
    phone.call(Call::Push {
        call: PushCall::Set {
            wants: Wants {
                asks: true,
                ends: true,
            },
            to: Some(addr.clone()),
        },
    });
    // Wait for the 400 failure to be logged.
    server.recv(WAIT);
    window.start(&home);
    window.ended();
    server.recv(WAIT);

    // Wait until both failure log lines have been written.
    until(WAIT, || {
        (home.read("log").matches("Push failed: 400").count() >= 2).then_some(())
    });
    home.stop(true);

    let log = home.read("log");
    assert_eq!(log.matches("Push failed: 400").count(), 2, "{log}");
    for secret in [
        "secret-endpoint-xyz",
        &addr.endpoint,
        &addr.p256dh[..16],
        &addr.auth,
        &info.key[..16],
        "SecretAgentReplyToken999",
        "Notifications are on",
    ] {
        assert!(!log.contains(secret), "leaked {secret:?} in log:\n{log}");
    }
}

#[test]
fn a_notification_at_the_end_of_the_last_turn_survives_an_idle_stop() {
    let server = PushServer::start();
    let script = "in m1\nout begin\nout read\nout text\nout Last words\nout finish\nout done\neof";
    let mut home = push_home(script);
    let mut window = home.start();
    let site = Site::open(&mut window);
    let mut phone = site.talk(&site.pair(&mut window));

    let Reply::Push(info) = phone.call(Call::Push {
        call: PushCall::Read,
    }) else {
        panic!()
    };
    let auth = [55u8; 16];
    assert_eq!(
        phone.call(Call::Push {
            call: PushCall::Set {
                wants: Wants {
                    asks: false,
                    ends: true,
                },
                to: Some(address(&server, "/slow-tls", auth)),
            }
        }),
        Reply::Done
    );
    assert_eq!(server.recv(WAIT).path, "/slow-tls");

    server.set_delay(Duration::from_millis(300));
    window.start(&home);
    window.ended();
    home.stop(true);

    let ended = server.recv(WAIT);
    assert_eq!(ended.path, "/slow-tls");
    verify_vapid(&ended, &info.key);
    let json = decrypt_rfc8291(&ended.body, &auth);
    assert_eq!(json["thread"], 1);
    assert_eq!(json["text"], "Done: Last words");
}
