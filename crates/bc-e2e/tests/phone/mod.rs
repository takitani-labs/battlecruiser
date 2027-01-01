//! What a phone can do, over real TLS sockets. The daemon of these tests listens on 127.0.0.1 instead of a tailnet.

mod access;
mod agents;
mod disk;
#[path = "../../../bc-daemon/src/phone/fake.rs"]
pub mod fake;
mod follow;
mod here;
mod limits;
mod pairing;
mod push;

use super::*;
use rustls_pki_types::ServerName;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

pub type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

pub trait Stream: Read + Write {
    fn handshake(&mut self) {}
    fn nonblocking(&self, on: bool) -> io::Result<()>;
    fn write_part(&mut self, buf: &[u8]) -> io::Result<usize>;
    fn read_part(&mut self, buf: &mut [u8]) -> io::Result<usize>;
}

impl Stream for TcpStream {
    fn nonblocking(&self, on: bool) -> io::Result<()> {
        self.set_nonblocking(on)
    }

    fn write_part(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write(buf)
    }

    fn read_part(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read(buf)
    }
}

impl Stream for TlsStream {
    fn handshake(&mut self) {
        let _ = self.conn.complete_io(&mut self.sock);
    }

    fn nonblocking(&self, on: bool) -> io::Result<()> {
        self.sock.set_nonblocking(on)
    }

    fn write_part(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = if self.conn.wants_write() {
            0
        } else {
            self.conn.writer().write(buf)?
        };
        let _ = self.conn.write_tls(&mut self.sock)?;
        Ok(n)
    }

    fn read_part(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.conn.reader().read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
            match self.conn.read_tls(&mut self.sock) {
                Ok(0) => return Ok(0),
                Ok(_) => {
                    self.conn
                        .process_new_packets()
                        .map_err(|e| io::Error::other(e.to_string()))?;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

pub fn home(script: &str) -> Home {
    let mut home = Home::new(script);
    home.tailscale = Some(fake::Tailscale::start());
    home
}

#[test]
fn home_drops_its_tailscale_socket() {
    let home = home("");
    let socket = home.tailscale.as_ref().unwrap().path().to_owned();
    let dir = socket.parent().unwrap().to_owned();
    assert!(socket.exists());
    drop(home);
    assert!(!dir.exists(), "left {dir:?} behind");
}

pub struct Site {
    pub name: String,
    pub port: u16,
    pub address: SocketAddr,
    build: String,
    tls: Arc<rustls::ClientConfig>,
}

/// An answer of the web server.
pub struct Page {
    pub status: u16,
    pub head: String,
    pub body: String,
    pub bytes: Vec<u8>,
}

impl Page {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut lines = self.head.lines().filter_map(|line| line.split_once(": "));
        lines
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    /// What a phone keeps of the answer to its code.
    pub fn pass(&self) -> Pass {
        let cookie = self.header("set-cookie").unwrap();
        Pass {
            cookie: cookie.split(';').next().unwrap().into(),
            secret: self.body.clone(),
        }
    }
}

/// What a phone shows from then on.
pub struct Pass {
    pub cookie: String,
    pub secret: String,
}

/// One whole answer on a connection that stays open.
pub fn one_answer(stream: &mut impl Read) {
    let mut all = vec![];
    loop {
        let mut part = [0; 4096];
        let n = read(stream, &mut part).unwrap();
        assert!(n > 0, "{}", String::from_utf8_lossy(&all));
        all.extend_from_slice(&part[..n]);
        let text = String::from_utf8_lossy(&all);
        if let Some((head, _)) = text.split_once("\r\n\r\n") {
            let mut lines = head.lines();
            let length = lines.find_map(|line| line.strip_prefix("content-length: "));
            if all.len() == head.len() + 4 + length.unwrap().parse::<usize>().unwrap() {
                return;
            }
        }
    }
}

pub fn ask(call: PhoneCall) -> Call {
    Call::Phone { call }
}

pub fn phones(window: &mut Window, until: impl Fn(&Phones) -> bool) -> Phones {
    let mut known = None;
    loop {
        let call = ask(PhoneCall::Watch { known });
        let Reply::Phones(phones) = window.call(call) else {
            panic!()
        };
        if until(&phones) {
            return phones;
        }
        known = Some(phones);
    }
}

impl Site {
    /// Switches it on.
    pub fn open(window: &mut Window) -> Self {
        let allow = ask(PhoneCall::Allow { on: true });
        assert_eq!(window.call(allow), Reply::Done);
        Self::find(window)
    }

    pub fn find(window: &mut Window) -> Self {
        let phones = phones(window, |phones| matches!(phones.access, Access::On { .. }));
        let Access::On { url } = phones.access else {
            panic!()
        };
        let rest = url.strip_prefix("https://").unwrap();
        let (name, port) = rest.rsplit_once(':').unwrap();
        let port: u16 = port.parse().unwrap();
        Self {
            name: name.into(),
            port,
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            build: home::build_of(Path::new(DAEMON)).unwrap(),
            tls: Arc::new(fake::client_config(&fake::localhost().cert_der)),
        }
    }

    pub fn host(&self) -> String {
        format!("{}:{}", self.name, self.port)
    }

    pub fn origin(&self) -> String {
        format!("https://{}", self.host())
    }

    pub fn raw(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.set_write_timeout(Some(WAIT)).unwrap();
        stream
    }

    pub fn tls_over(&self, stream: TcpStream) -> TlsStream {
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.set_write_timeout(Some(WAIT)).unwrap();
        let name = ServerName::try_from(self.name.clone()).unwrap();
        let conn = rustls::ClientConnection::new(self.tls.clone(), name).unwrap();
        rustls::StreamOwned::new(conn, stream)
    }

    pub fn stream(&self) -> TlsStream {
        self.tls_over(self.raw())
    }

    /// `head` holds whole lines. A request without a host gets the right one.
    pub fn ask(&self, first: &str, head: &str, body: &str) -> Page {
        self.ask_over(self.stream(), first, head, body)
    }

    pub fn ask_over(&self, mut stream: impl Stream, first: &str, head: &str, body: &str) -> Page {
        let has_host = head
            .lines()
            .any(|line| line.to_ascii_lowercase().starts_with("host:"));
        let host = match has_host {
            true => String::new(),
            false => format!("Host: {}\r\n", self.host()),
        };
        let length = body.len();
        let request = format!(
            "{first} HTTP/1.1\r\n{host}{head}Connection: close\r\nContent-Length: {length}\r\n\r\n{body}"
        );
        stream.handshake();
        stream.nonblocking(true).unwrap();
        let bytes = request.as_bytes();
        let mut written = 0;
        let mut answer = vec![];
        let deadline = Instant::now() + WAIT;
        // Read while writing so a server that refuses a large request early does not reset before we read its answer.
        loop {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for answer: {:?}",
                String::from_utf8_lossy(&answer)
            );
            if written < bytes.len() {
                let end = (written + 4096).min(bytes.len());
                match stream.write_part(&bytes[written..end]) {
                    Ok(n) => written += n,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => written = bytes.len(),
                }
            }
            let mut buf = [0u8; 4096];
            match stream.read_part(&mut buf) {
                Ok(0) => break,
                Ok(n) => answer.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let end = answer
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or_else(|| panic!("no headers in {:?}", String::from_utf8_lossy(&answer)));
        let head = String::from_utf8(answer[..end].to_vec()).unwrap();
        let bytes = answer[end + 4..].to_vec();
        let body = String::from_utf8_lossy(&bytes).into_owned();
        Page {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head,
            body,
            bytes,
        }
    }

    pub fn get(&self, path: &str, cookie: &str) -> Page {
        let cookie = match cookie {
            "" => String::new(),
            cookie => format!("Cookie: {cookie}\r\n"),
        };
        self.ask(&format!("GET {path}"), &cookie, "")
    }

    /// The path of one of its files.
    pub fn file(&self, name: &str) -> String {
        format!("/{}/{name}", self.build)
    }

    pub fn try_code(&self, code: &str) -> Page {
        self.try_code_over(self.stream(), code)
    }

    pub fn try_code_over(&self, stream: impl Stream, code: &str) -> Page {
        let origin = format!("Origin: {}\r\n", self.origin());
        self.ask_over(stream, "POST /pair", &origin, code)
    }

    pub fn pair(&self, window: &mut Window) -> Pass {
        let page = self.try_code(&code(window));
        assert_eq!(page.status, 200, "{}", page.body);
        // What comes after this is later by the clock too, which counts milliseconds.
        std::thread::sleep(Duration::from_millis(2));
        page.pass()
    }

    pub fn try_talk(&self, head: &[(&'static str, &str)]) -> Result<Phone, Option<u16>> {
        let mut request = format!("wss://{}/talk", self.host())
            .into_client_request()
            .unwrap();
        for (name, value) in head {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        match tungstenite::client(request, self.stream()) {
            Ok((socket, _)) => Ok(Phone { socket, next: 0 }),
            Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(answer))) => {
                Err(Some(answer.status().as_u16()))
            }
            Err(_) => Err(None),
        }
    }

    /// A phone that said hello, whatever comes of it.
    pub fn hello(&self, cookie: &str, proto: u32, secret: Option<&str>) -> Phone {
        let origin = self.origin();
        let mut phone = self
            .try_talk(&[("Origin", &origin), ("Cookie", cookie)])
            .unwrap();
        let hello = self.words(proto, secret);
        phone.socket.send(Message::text(hello)).unwrap();
        phone
    }

    /// Its hello.
    pub fn words(&self, proto: u32, secret: Option<&str>) -> String {
        let hello = PhoneMsg::Hello {
            proto,
            build: self.build.clone(),
            secret: secret.map(str::to_owned),
        };
        serde_json::to_string(&hello).unwrap()
    }

    pub fn talk(&self, pass: &Pass) -> Phone {
        let mut phone = self.hello(&pass.cookie, PROTO, Some(&pass.secret));
        let welcome = ServerMsg::Welcome {
            proto: PROTO,
            build: self.build.clone(),
        };
        assert_eq!(phone.message(), welcome);
        phone
    }
}

pub fn code(window: &mut Window) -> String {
    let Reply::PairingCode(code) = window.call(ask(PhoneCall::Pair)) else {
        panic!()
    };
    code.code
}

pub struct Phone {
    pub socket: WebSocket<TlsStream>,
    next: u64,
}

impl Phone {
    pub fn say(&mut self, message: &ClientMsg) {
        let line = String::from_utf8(encode(message)).unwrap();
        self.socket.send(Message::text(line)).unwrap();
    }

    /// `None` when the connection is over.
    pub fn next(&mut self) -> Option<ServerMsg> {
        match self.socket.read() {
            Ok(Message::Text(text)) => {
                let message = serde_json::from_str(&text).unwrap();
                let inside = matches!(message, ServerMsg::Subagents(_));
                assert!(!inside, "Only a window sees into a subagent");
                Some(message)
            }
            Ok(Message::Close(_)) => None,
            Err(tungstenite::Error::Io(error))
                if error.kind() == std::io::ErrorKind::WouldBlock =>
            {
                panic!("The daemon says nothing")
            }
            Err(_) => None,
            Ok(other) => panic!("{other:?}"),
        }
    }

    pub fn message(&mut self) -> ServerMsg {
        self.next().expect("The daemon closed")
    }

    pub fn result(&mut self, call: Call) -> Result<Reply, CallError> {
        self.next += 1;
        let id = self.next;
        self.say(&ClientMsg::Call { id, call });
        loop {
            if let ServerMsg::Reply { id: of, result } = self.message()
                && of == id
            {
                return result;
            }
        }
    }

    pub fn call(&mut self, call: Call) -> Reply {
        self.result(call).unwrap()
    }

    pub fn open(&mut self, thread: ThreadId) -> Transcript {
        let Reply::Opened(transcript) = self.call(Call::Open { thread }) else {
            panic!()
        };
        transcript
    }

    pub fn fold(&mut self, t: &mut Transcript, condition: impl Fn(&Transcript) -> bool) {
        while !condition(t) {
            match self.message() {
                ServerMsg::Change(change) => t.apply(change),
                ServerMsg::Append(append) => t.append(&append).unwrap(),
                _ => {}
            }
        }
    }

    /// The daemon ends the connection by itself.
    pub fn is_closed(&mut self) {
        while self.next().is_some() {}
    }

    /// Returns the code with which the daemon ends it, and it says nothing before that.
    pub fn ends(&mut self) -> Option<u16> {
        match self.socket.read() {
            Ok(Message::Close(frame)) => frame.map(|frame| frame.code.into()),
            other => panic!("{other:?}"),
        }
    }
}
