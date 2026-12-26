//! What a phone can do, over real sockets. The daemon of these tests listens on 127.0.0.1 instead of a tailnet.

mod access;
mod agents;
mod disk;
mod follow;
mod here;
mod limits;
mod secrets;

use super::*;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

pub struct Site {
    pub address: SocketAddr,
    build: String,
}

/// An answer of the web server.
pub struct Page {
    pub status: u16,
    pub head: String,
    pub body: String,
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
        Self {
            address: url.strip_prefix("http://").unwrap().parse().unwrap(),
            build: home::build_of(Path::new(DAEMON)).unwrap(),
        }
    }

    pub fn stream(&self) -> TcpStream {
        let stream = TcpStream::connect(self.address).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.set_write_timeout(Some(WAIT)).unwrap();
        stream
    }

    /// `head` holds whole lines. A request without a host gets the right one.
    pub fn ask(&self, first: &str, head: &str, body: &str) -> Page {
        self.ask_over(self.stream(), first, head, body)
    }

    fn ask_over(&self, mut stream: TcpStream, first: &str, head: &str, body: &str) -> Page {
        let host = match head.to_ascii_lowercase().contains("host:") {
            true => String::new(),
            false => format!("Host: {}\r\n", self.address),
        };
        let length = body.len();
        let request = format!(
            "{first} HTTP/1.1\r\n{host}{head}Connection: close\r\nContent-Length: {length}\r\n\r\n{body}"
        );
        // A server that has heard enough may close before all of it is written.
        let _ = stream.write_all(request.as_bytes());
        let mut answer = vec![];
        let _ = stream.read_to_end(&mut answer);
        let answer = String::from_utf8(answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        Page {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head: head.into(),
            body: body.into(),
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

    pub fn try_code_over(&self, stream: TcpStream, code: &str) -> Page {
        let origin = format!("Origin: http://{}\r\n", self.address);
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
        let mut request = format!("ws://{}/talk", self.address)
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

    pub fn origin(&self) -> String {
        format!("http://{}", self.address)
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
    pub socket: WebSocket<TcpStream>,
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
