//! End-to-end Web Push delivery over real TLS sockets to a push service in the test process.

use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use ring::{aead, hkdf};
use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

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

#[derive(Clone)]
enum Mode {
    Status(u16),
    Hang,
    Endless,
}

struct Received {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

struct PushServer {
    port: u16,
    modes: Arc<Mutex<HashMap<String, VecDeque<Mode>>>>,
    delay_ms: Arc<AtomicU64>,
    rx: mpsc::Receiver<Received>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl PushServer {
    fn start() -> Self {
        let pem = &fake::localhost().pem;
        let key = PrivateKeyDer::from_pem_slice(pem).unwrap();
        let certs: Vec<_> = CertificateDer::pem_slice_iter(pem)
            .map(Result::unwrap)
            .collect();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .unwrap(),
        );
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let modes: Arc<Mutex<HashMap<String, VecDeque<Mode>>>> = Arc::default();
        let delay_ms = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));

        let (m, d, s) = (modes.clone(), delay_ms.clone(), stop.clone());
        let thread = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                let (tls, modes, delay_ms, tx, stop) =
                    (tls.clone(), m.clone(), d.clone(), tx.clone(), s.clone());
                thread::spawn(move || serve_push(stream, tls, modes, delay_ms, tx, stop));
            }
        });
        Self {
            port,
            modes,
            delay_ms,
            rx,
            stop,
            thread: Some(thread),
        }
    }

    fn set_delay(&self, delay: Duration) {
        self.delay_ms
            .store(delay.as_millis() as u64, Ordering::Relaxed);
    }

    fn endpoint(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.port)
    }

    fn set_modes(&self, path: &str, queue: impl IntoIterator<Item = Mode>) {
        self.modes
            .lock()
            .unwrap()
            .insert(path.into(), queue.into_iter().collect());
    }

    fn recv(&self, limit: Duration) -> Received {
        self.rx
            .recv_timeout(limit)
            .expect("expected a push notification")
    }

    fn try_recv(&self, limit: Duration) -> Option<Received> {
        self.rx.recv_timeout(limit).ok()
    }
}

impl Drop for PushServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve_push(
    stream: TcpStream,
    tls: Arc<rustls::ServerConfig>,
    modes: Arc<Mutex<HashMap<String, VecDeque<Mode>>>>,
    delay_ms: Arc<AtomicU64>,
    tx: mpsc::Sender<Received>,
    stop: Arc<AtomicBool>,
) {
    let delay = delay_ms.load(Ordering::Relaxed);
    if delay > 0 {
        thread::sleep(Duration::from_millis(delay));
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let conn = rustls::ServerConnection::new(tls).unwrap();
    let mut io = rustls::StreamOwned::new(conn, stream);

    let mut raw = vec![];
    let mut buf = [0u8; 4096];
    let head_end = loop {
        match io.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
            }
        }
    };
    let head_str = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let mut lines = head_str.lines();
    let first = lines.next().unwrap_or("");
    let path = first.split_whitespace().nth(1).unwrap_or("").to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = raw[head_end + 4..].to_vec();
    while body.len() < content_len {
        match io.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }
    body.truncate(content_len);

    let mode = {
        let mut map = modes.lock().unwrap();
        map.get_mut(&path)
            .and_then(|q| {
                if q.len() > 1 {
                    q.pop_front()
                } else {
                    q.front().cloned()
                }
            })
            .unwrap_or(Mode::Status(201))
    };

    let _ = tx.send(Received {
        path,
        headers,
        body,
    });

    match mode {
        Mode::Status(code) => {
            let reply =
                format!("HTTP/1.1 {code} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = io.write_all(reply.as_bytes());
            let _ = io.flush();
        }
        Mode::Hang => {
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(50));
            }
        }
        Mode::Endless => {
            let head = b"HTTP/1.1 200 OK\r\nContent-Length: 1000000000\r\n\r\n";
            if io.write_all(head).is_ok() {
                let chunk = [b'x'; 4096];
                while !stop.load(Ordering::Relaxed) && io.write_all(&chunk).is_ok() {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}

fn push_home(script: &str) -> Home {
    let mut home = home(script);
    let cert_path = home.path("ca.pem");
    fs::write(&cert_path, &fake::localhost().cert_pem).unwrap();
    home.ssl_cert_file = Some(cert_path);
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
