use crate::phone::fake;
use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::collections::{HashMap, VecDeque};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone)]
pub enum Mode {
    Body(String),
    UntilClosed(mpsc::Sender<()>),
    Status(u16),
    Hang,
    Endless,
}

pub struct Received {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub struct Server {
    port: u16,
    modes: Arc<Mutex<HashMap<String, VecDeque<Mode>>>>,
    delay_ms: Arc<AtomicU64>,
    rx: mpsc::Receiver<Received>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start() -> Self {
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
                thread::spawn(move || serve(stream, tls, modes, delay_ms, tx, stop));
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

    pub fn set_delay(&self, delay: Duration) {
        self.delay_ms
            .store(delay.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn address(&self) -> String {
        format!("localhost:{}", self.port)
    }

    pub fn endpoint(&self, path: &str) -> String {
        format!("https://{}{path}", self.address())
    }

    pub fn set_modes(&self, path: &str, queue: impl IntoIterator<Item = Mode>) {
        self.modes
            .lock()
            .unwrap()
            .insert(path.into(), queue.into_iter().collect());
    }

    pub fn recv(&self, limit: Duration) -> Received {
        self.rx
            .recv_timeout(limit)
            .expect("expected an HTTPS request")
    }

    pub fn try_recv(&self, limit: Duration) -> Option<Received> {
        self.rx.recv_timeout(limit).ok()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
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
        method: first.split_whitespace().next().unwrap_or_default().into(),
        path,
        headers,
        body,
    });

    match mode {
        Mode::Body(body) => {
            let _ = write!(
                io,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = io.flush();
        }
        Mode::UntilClosed(closed) => {
            io.sock.set_read_timeout(None).unwrap();
            if !matches!(io.read(&mut buf), Ok(1..)) {
                let _ = closed.send(());
            }
        }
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

pub fn trust(home: &mut super::Home) {
    let cert_path = home.path("ca.pem");
    std::fs::write(&cert_path, &fake::localhost().cert_pem).unwrap();
    home.ssl_cert_file = Some(cert_path);
}
