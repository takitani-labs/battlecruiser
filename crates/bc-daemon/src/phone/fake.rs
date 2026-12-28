//! Stand-in for Tailscale's LocalAPI over a Unix socket, for tests.

#![allow(dead_code)]

use base64::Engine as _;
use rustls::RootCertStore;
use rustls_pki_types::CertificateDer;
use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub struct Pair {
    /// SEC1 private key followed by the certificate, as PEM.
    pub pem: Vec<u8>,
    pub key_pem: String,
    pub cert_pem: String,
    pub cert_der: Vec<u8>,
}

pub fn make_pair(name: &str) -> Pair {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
    let cert = params.self_signed(&key).unwrap();
    let key_pem = pkcs8_to_sec1_pem(key.serialized_der());
    let cert_pem = cert.pem();
    let cert_der = cert.der().to_vec();
    let mut pem = key_pem.as_bytes().to_vec();
    pem.extend_from_slice(cert_pem.as_bytes());
    Pair {
        pem,
        key_pem,
        cert_pem,
        cert_der,
    }
}

pub fn localhost() -> &'static Pair {
    static PAIR: OnceLock<Pair> = OnceLock::new();
    PAIR.get_or_init(|| make_pair("localhost"))
}

pub fn client_config(cert_der: &[u8]) -> rustls::ClientConfig {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(cert_der.to_vec())).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

fn der_item(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & 0x7f);
        let (bytes, rest) = rest.split_at_checked(count)?;
        let mut len = 0usize;
        for &b in bytes {
            len = (len << 8) | usize::from(b);
        }
        (len, rest)
    };
    let (body, rest) = rest.split_at_checked(len)?;
    Some((tag, body, rest))
}

fn pkcs8_to_sec1_pem(pkcs8: &[u8]) -> String {
    let (0x30, body, _) = der_item(pkcs8).unwrap() else {
        panic!("expected PKCS#8 sequence");
    };
    let (0x02, _, rest) = der_item(body).unwrap() else {
        panic!("expected PKCS#8 version");
    };
    let (0x30, _, rest) = der_item(rest).unwrap() else {
        panic!("expected PKCS#8 algorithm");
    };
    let (0x04, sec1, _) = der_item(rest).unwrap() else {
        panic!("expected PKCS#8 private key");
    };
    let encoded = base64::engine::general_purpose::STANDARD.encode(sec1);
    let mut pem = String::from("-----BEGIN EC PRIVATE KEY-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).unwrap());
        pem.push('\n');
    }
    pem.push_str("-----END EC PRIVATE KEY-----\n");
    pem
}

#[derive(Clone)]
pub enum CertReply {
    Pair(Vec<u8>),
    Status(u16, String),
    Raw(Vec<u8>),
}

#[derive(Clone)]
pub struct State {
    pub backend_state: String,
    pub domains: Option<Vec<String>>,
    pub cert: CertReply,
    pub status_raw: Option<Vec<u8>>,
    pub status_delay: Duration,
    pub cert_delay: Duration,
    pub asked: Option<std::sync::mpsc::Sender<String>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            backend_state: "Running".into(),
            domains: Some(vec!["localhost".into()]),
            cert: CertReply::Pair(localhost().pem.clone()),
            status_raw: None,
            status_delay: Duration::ZERO,
            cert_delay: Duration::ZERO,
            asked: None,
        }
    }
}

struct Shared {
    state: State,
    stopped: bool,
}

pub struct Tailscale {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Tailscale {
    pub fn start() -> Self {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let socket = dir.path().join("tailscaled.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let shared = Arc::new((
            Mutex::new(Shared {
                state: State::default(),
                stopped: false,
            }),
            Condvar::new(),
        ));
        let bg = shared.clone();
        let thread = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if bg.0.lock().unwrap().stopped {
                    break;
                }
                let bg = bg.clone();
                thread::spawn(move || handle(stream, bg));
            }
        });
        Self {
            _dir: dir,
            socket,
            shared,
            thread: Some(thread),
        }
    }

    pub fn path(&self) -> &Path {
        &self.socket
    }

    pub fn set(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.shared.0.lock().unwrap().state);
    }

    pub fn cert_pem(&self) -> &str {
        &localhost().cert_pem
    }

    pub fn key_pem(&self) -> &str {
        &localhost().key_pem
    }

    pub fn client_config(&self) -> rustls::ClientConfig {
        client_config(&localhost().cert_der)
    }
}

impl Drop for Tailscale {
    fn drop(&mut self) {
        {
            let mut guard = self.shared.0.lock().unwrap();
            guard.stopped = true;
            self.shared.1.notify_all();
        }
        let _ = UnixStream::connect(&self.socket);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wait(shared: &(Mutex<Shared>, Condvar), delay: Duration) -> bool {
    if delay.is_zero() {
        return true;
    }
    let guard = shared.0.lock().unwrap();
    let (guard, _) = shared
        .1
        .wait_timeout_while(guard, delay, |s| !s.stopped)
        .unwrap();
    !guard.stopped
}

fn handle(mut stream: UnixStream, shared: Arc<(Mutex<Shared>, Condvar)>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let mut read = 0;
    while read < buf.len() {
        match stream.read(&mut buf[read..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                read += n;
                if buf[..read].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
        }
    }
    let request = String::from_utf8_lossy(&buf[..read]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("")
        .to_owned();
    let state = shared.0.lock().unwrap().state.clone();
    if let Some(asked) = &state.asked {
        let _ = asked.send(path.clone());
    }
    if path.starts_with("/localapi/v0/status") {
        if !wait(&shared, state.status_delay) {
            return;
        }
        let response = match state.status_raw {
            Some(raw) => raw,
            None => {
                let body = serde_json::json!({
                    "BackendState": state.backend_state,
                    "CertDomains": state.domains,
                })
                .to_string();
                format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
                    .into_bytes()
            }
        };
        let _ = stream.write_all(&response);
    } else if path.starts_with("/localapi/v0/cert/") {
        if !wait(&shared, state.cert_delay) {
            return;
        }
        let response = match state.cert {
            CertReply::Pair(pem) => {
                let mut out = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
                out.extend_from_slice(&pem);
                out
            }
            CertReply::Status(code, body) => {
                format!("HTTP/1.0 {code} Error\r\n\r\n{body}").into_bytes()
            }
            CertReply::Raw(raw) => raw,
        };
        let _ = stream.write_all(&response);
    }
}
