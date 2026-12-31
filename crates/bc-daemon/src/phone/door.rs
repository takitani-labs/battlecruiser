//! Who gets in, and what they get. Whoever is in can make agents run commands, so everything is refused unless it is
//! known to be right.

use super::page::{self, Answer, guard};
use super::{call, set, tailnet};
use crate::core::phones::{AtDoor, Known, Paired, hash, hash_code};
use crate::core::{Client, Input, Token, error};
use crate::hub::{Incoming, Sender};
use crate::socket::Peer;
use crate::system;
use bc_proto::{ClientMsg, ErrorCode, PROTO, PhoneMsg, ServerMsg, WRONG_SECRET, encode};
use futures_util::{SinkExt as _, Stream, StreamExt as _};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::{Bytes, Incoming as Body};
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::sync::oneshot::{self, error::RecvError};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until, timeout, timeout_at};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Error;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Message, Role, WebSocketConfig};

/// How long somebody who is not paired may stay, and how long a request may take to arrive.
const PATIENCE: Duration = Duration::from_secs(10);
/// Connections of those who are not paired: from one address, which is enough for a browser, and from all.
const FROM_ONE: usize = 16;
const FROM_ALL: usize = 64;
/// All that a phone may say before its secret was right.
const MAX_HELLO_BYTES: u64 = 4 * 1024;
/// A page may hold two texts of the largest size, and JSON makes them longer.
const MAX_CALL_BYTES: usize = 8 * 1024 * 1024;
/// A phone that sleeps acknowledges nothing. Without this, what it misses would pile up here.
const SILENCE: Duration = Duration::from_secs(30);

/// Windows count from 1.
static NEXT: AtomicU64 = AtomicU64::new(1 << 63);

#[derive(Clone)]
pub struct Door {
    hub: Sender,
    build: String,
    address: SocketAddr,
    host: String,
    tls: TlsAcceptor,
    tailnet_only: bool,
    strangers: Strangers,
}

type Strangers = Arc<Mutex<HashMap<IpAddr, usize>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Counts as long as it exists.
struct Stranger(IpAddr, Strangers);

impl Stranger {
    fn new(ip: IpAddr, all: &Strangers) -> Option<Self> {
        let mut count = lock(all);
        if count.values().sum::<usize>() >= FROM_ALL {
            return None;
        }
        let here = count.entry(ip).or_default();
        if *here >= FROM_ONE {
            return None;
        }
        *here += 1;
        Some(Self(ip, all.clone()))
    }
}

impl Drop for Stranger {
    fn drop(&mut self) {
        let mut count = lock(&self.1);
        if let Some(here) = count.get_mut(&self.0) {
            *here -= 1;
            if *here == 0 {
                count.remove(&self.0);
            }
        }
    }
}

/// What a connection has come to.
struct Guest {
    from: IpAddr,
    /// Until it showed the token of a phone.
    stranger: Mutex<Option<Stranger>>,
    /// It becomes a WebSocket when its answer is written, and counts again until its secret was right.
    talk: Mutex<Option<(OnUpgrade, Known, Stranger)>>,
}

impl Door {
    pub fn new(
        hub: Sender,
        build: String,
        address: SocketAddr,
        name: String,
        tls: TlsAcceptor,
        tailnet_only: bool,
    ) -> Self {
        Self {
            hub,
            build,
            host: format!("{name}:{}", address.port()),
            address,
            tls,
            tailnet_only,
            strangers: Strangers::default(),
        }
    }

    pub async fn open(self, listener: &TcpListener, guests: &mut JoinSet<()>) {
        let mut reached = false;
        loop {
            let (stream, from) = match listener.accept().await {
                Ok(accepted) => accepted,
                // Such as too many open files.
                Err(_) => {
                    sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            while guests.try_join_next().is_some() {}
            if !may_come(self.tailnet_only, from.ip()) {
                continue;
            }
            if !reached && from.ip() != self.address.ip() {
                reached = true;
                let _ = self.hub.send(Input::Phone(AtDoor::Reached).into()).await;
            }
            if let Some(stranger) = Stranger::new(from.ip(), &self.strangers) {
                guests.spawn(self.clone().serve(stream, stranger));
            }
        }
    }

    async fn serve(self, mut stream: TcpStream, stranger: Stranger) {
        if set_up(&stream).is_err() {
            return;
        }
        let deadline = Instant::now() + PATIENCE;
        let mut first = [0u8; 1];
        let Ok(Ok(1)) = timeout_at(deadline, stream.peek(&mut first)).await else {
            return;
        };
        if first[0] != 0x16 {
            let _ = timeout_at(deadline, self.redirect(&mut stream)).await;
            return;
        }
        let Ok(Ok(stream)) = timeout_at(deadline, self.tls.accept(stream)).await else {
            return;
        };
        let guest = Guest {
            from: stranger.0,
            stranger: Mutex::new(Some(stranger)),
            talk: Mutex::default(),
        };
        {
            let answer = service_fn(|request| async {
                Ok::<_, Infallible>(self.answer(&guest, request).await)
            });
            let http = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(PATIENCE)
                .max_buf_size(16 * 1024)
                .serve_connection(TokioIo::new(stream), answer)
                .with_upgrades();
            tokio::pin!(http);
            let ended = tokio::select! {
                _ = &mut http => true,
                () = sleep_until(deadline) => false,
            };
            if !ended {
                if lock(&guest.stranger).is_some() {
                    return;
                }
                let _ = http.await;
            }
        }
        let talk = lock(&guest.talk).take();
        if let Some((upgrade, known, counted)) = talk
            && let Ok(stream) = upgrade.await
        {
            self.talk(stream, known, counted).await;
        }
    }

    /// Plain HTTP on the port gets one 307 to HTTPS, without reading cookies or sending a page.
    async fn redirect(&self, stream: &mut TcpStream) {
        let mut junk = [0u8; 4096];
        let _ = stream.read(&mut junk).await;
        let answer = format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://{}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            self.host
        );
        if stream.write_all(answer.as_bytes()).await.is_ok() {
            let _ = stream.shutdown().await;
            let drain = async {
                while let Ok(n) = stream.read(&mut junk).await {
                    if n == 0 {
                        break;
                    }
                }
            };
            let _ = timeout(Duration::from_millis(100), drain).await;
        }
    }

    async fn answer(&self, guest: &Guest, request: Request<Body>) -> Answer {
        let pairs = request.method() == Method::POST;
        let (socket, answer) = if self.host(request.headers()) {
            let answer = self.route(guest, request).await;
            (format!("wss://{}", self.host), answer)
        } else {
            let why = "This is not the address of this computer in your tailnet.";
            (String::new(), say(StatusCode::MISDIRECTED_REQUEST, why))
        };
        let mut answer = guard(answer, &socket);
        // Whoever is not paired asks once per connection, so that the limits on connections limit what they can ask. A
        // phone that was forgotten is not counted any more.
        let status = answer.status();
        let wrong = status.is_client_error() || status.is_server_error();
        if wrong || pairs || lock(&guest.stranger).is_some() {
            let close = HeaderValue::from_static("close");
            answer.headers_mut().insert(header::CONNECTION, close);
        }
        answer
    }

    async fn route(&self, guest: &Guest, mut request: Request<Body>) -> Answer {
        let path = request.uri().path().to_owned();
        let (pair, talk) = (path == "/pair", path == "/talk");
        let code = pair && *request.method() == Method::POST;
        if code || talk {
            let own = format!("https://{}", self.host);
            let origin = one(request.headers(), header::ORIGIN);
            if origin.is_none_or(|origin| origin.as_bytes() != own.as_bytes()) {
                return say(StatusCode::FORBIDDEN, "Open the page itself.");
            }
        }
        if code {
            return self.pair(guest, request).await;
        }
        if *request.method() != Method::GET {
            return say(StatusCode::METHOD_NOT_ALLOWED, "This does not work here.");
        }
        let Ok(phone) = self.phone(request.headers()).await else {
            return say(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment.");
        };
        if phone.is_some() {
            lock(&guest.stranger).take();
        }
        if let Some(answer) = page::fixed(&path) {
            return answer;
        }
        let is_app = path == "/" || path == "/share";
        if is_app && phone.is_some() {
            return file(&page::APP, &self.build);
        }
        // The second is for a phone that lost its secret and still has its cookie.
        if is_app || pair {
            let mut answer = file(&page::PAIR, &self.build);
            *answer.status_mut() = StatusCode::UNAUTHORIZED;
            return answer;
        }
        let known = path
            .strip_prefix('/')
            .and_then(|path| path.strip_prefix(self.build.as_str()))
            .and_then(|path| path.strip_prefix('/'))
            .and_then(page::file);
        match (phone, known) {
            (Some(phone), _) if talk => {
                let upgrade = hyper::upgrade::on(&mut request);
                let Ok(answer) = create_response_with_body(&request, Full::default) else {
                    return say(StatusCode::BAD_REQUEST, "This is not a WebSocket.");
                };
                let Some(counted) = Stranger::new(guest.from, &self.strangers) else {
                    return say(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment.");
                };
                *lock(&guest.talk) = Some((upgrade, phone, counted));
                answer
            }
            (Some(_), Some(known)) => kept(known, &self.build),
            (None, Some(known)) if known.public => kept(known, &self.build),
            (Some(_), None) => say(StatusCode::NOT_FOUND, "There is nothing here."),
            (None, _) => say(StatusCode::UNAUTHORIZED, "This phone is not paired."),
        }
    }

    /// Whether the request is for this machine's exact host. Otherwise any website could point a name of its own here
    /// and speak through the phone.
    fn host(&self, headers: &HeaderMap) -> bool {
        one(headers, header::HOST)
            .and_then(|host| host.to_str().ok())
            .is_some_and(|host| host.eq_ignore_ascii_case(&self.host))
    }

    /// Whose token the request shows. A daemon that is ending cannot say.
    async fn phone(&self, headers: &HeaderMap) -> Result<Option<Known>, RecvError> {
        let name = self.cookie();
        let mut cookies = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|all| all.to_str().ok())
            .flat_map(|all| all.split(';'))
            .filter_map(|cookie| cookie.trim().split_once('='));
        let Some((_, token)) = cookies.find(|(key, _)| *key == name) else {
            return Ok(None);
        };
        let (answer, known) = oneshot::channel();
        let ask = Input::Phone(AtDoor::Who(hash(token), answer));
        let _ = self.hub.send(ask.into()).await;
        known.await
    }

    /// A browser sends the cookies of a host to all of its ports.
    fn cookie(&self) -> String {
        format!("__Host-battlecruiser-{}", self.address.port())
    }

    async fn pair(&self, guest: &Guest, request: Request<Body>) -> Answer {
        let agent = one(request.headers(), header::USER_AGENT);
        let name = called(agent.and_then(|agent| agent.to_str().ok()).unwrap_or(""));
        let Ok(body) = Limited::new(request.into_body(), 64).collect().await else {
            return say(StatusCode::PAYLOAD_TOO_LARGE, "This is not a code.");
        };
        let code = hash_code(&String::from_utf8_lossy(&body.to_bytes()));
        // A code works once, so from here on nobody cuts off the answer. It still counts.
        let _counted = lock(&guest.stranger).take();
        let (answer, paired) = oneshot::channel();
        let ask = Input::Phone(AtDoor::Pair {
            code,
            name,
            from: guest.from,
            answer,
        });
        let _ = self.hub.send(ask.into()).await;
        let (token, secret) = match paired.await {
            Ok(Paired::In { token, secret }) => (token, secret),
            Ok(Paired::Wrong) => {
                return say(
                    StatusCode::FORBIDDEN,
                    "This is not the code. Type it again.",
                );
            }
            Ok(Paired::NoCode) => {
                let why = "This code no longer works. Ask for a new one in the window.";
                return say(StatusCode::GONE, why);
            }
            Err(_) => return say(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment."),
        };
        // 400 days is as long as browsers keep one.
        let cookie = format!(
            "{}={token}; Path=/; Max-Age=34560000; Secure; HttpOnly; SameSite=Strict",
            self.cookie()
        );
        let Ok(mut cookie) = HeaderValue::try_from(cookie) else {
            return say(StatusCode::INTERNAL_SERVER_ERROR, "Try again in a moment.");
        };
        cookie.set_sensitive(true);
        let mut answer = say(StatusCode::OK, secret);
        answer.headers_mut().insert(header::SET_COOKIE, cookie);
        answer
    }

    /// The same as `socket::client`, for a phone.
    async fn talk(&self, stream: Upgraded, known: Known, counted: Stranger) {
        let config = WebSocketConfig::default()
            .read_buffer_size(8 * 1024)
            .write_buffer_size(0)
            .max_message_size(Some(MAX_CALL_BYTES))
            .max_frame_size(Some(MAX_CALL_BYTES));
        let (read, write) = tokio::io::split(TokioIo::new(stream));
        let io = tokio::io::join(read.take(MAX_HELLO_BYTES), write);
        let mut socket = WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await;
        let first = timeout(PATIENCE, next::<PhoneMsg>(&mut socket)).await;
        let Ok(Some(PhoneMsg::Hello { proto, secret, .. })) = first else {
            return;
        };
        let refusal = if proto != PROTO {
            // Its page is from another version. It loads itself again when it hears this.
            Some(text(&encode(&ServerMsg::Refused {
                proto: PROTO,
                build: self.build.clone(),
                running: 0,
            })))
        } else if secret.is_none_or(|secret| hash(&secret) != known.secret) {
            Some(Message::Close(Some(CloseFrame {
                code: WRONG_SECRET.into(),
                reason: "".into(),
            })))
        } else {
            None
        };
        if let Some(refusal) = refusal {
            let _ = socket.send(refusal).await;
            let _ = socket.close(None).await;
            let io = socket.get_mut();
            let _ = io.shutdown().await;
            // It did not wait for this, and what it said meanwhile has to be read. Otherwise this may never reach it.
            let mut nowhere = tokio::io::sink();
            let rest = tokio::io::copy(io.reader_mut().get_mut(), &mut nowhere);
            let _ = timeout(PATIENCE, rest).await;
            return;
        }
        drop(counted);
        socket.get_mut().reader_mut().set_limit(u64::MAX);
        let (mut write, mut read) = socket.split();
        let id: Client = NEXT.fetch_add(1, Relaxed);
        let (tx, mut rx) = mpsc::unbounded_channel::<Arc<Vec<u8>>>();
        let queued = Arc::new(AtomicUsize::new(0));
        let (cancel, closed) = oneshot::channel();
        let peer = Peer::Window {
            tx,
            queued: queued.clone(),
            cancel,
        };
        let hello = Incoming {
            input: Input::Phone(AtDoor::Hello(id, known.phone)),
            peer: Some((id, peer)),
        };
        if self.hub.send(hello).await.is_err() {
            return;
        }
        let reading = async {
            while let Some(ClientMsg::Call { id: call_id, call }) = next(&mut read).await {
                let token = Token(id, call_id);
                let input = if call::may(&call) {
                    Input::Call(token, call)
                } else {
                    Input::Answer(token, Err(error(ErrorCode::Denied)))
                };
                if self.hub.send(input.into()).await.is_err() {
                    break;
                }
            }
        };
        let writing = async {
            while let Some(line) = rx.recv().await {
                if write.send(text(&line)).await.is_err() {
                    break;
                }
                queued.fetch_sub(line.len(), Relaxed);
            }
        };
        tokio::select! {
            _ = closed => {},
            () = reading => {},
            () = writing => {},
        }
        let _ = self.hub.send(Input::Gone(id).into()).await;
    }
}

/// Tailscale can also pass on what comes from other networks.
fn may_come(tailnet_only: bool, from: IpAddr) -> bool {
    !tailnet_only || tailnet::contains(from)
}

/// `None` when the connection is over, or should be.
async fn next<T: DeserializeOwned>(
    read: &mut (impl Stream<Item = Result<Message, Error>> + Unpin),
) -> Option<T> {
    loop {
        match read.next().await? {
            Ok(Message::Text(text)) => return serde_json::from_slice(text.as_bytes()).ok(),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

fn text(line: &[u8]) -> Message {
    Message::text(String::from_utf8_lossy(line).into_owned())
}

/// The header if it is there exactly once.
fn one(headers: &HeaderMap, name: header::HeaderName) -> Option<&HeaderValue> {
    let mut all = headers.get_all(name).iter();
    all.next().filter(|_| all.next().is_none())
}

fn say(status: StatusCode, text: impl Into<Bytes>) -> Answer {
    let mut answer = Response::new(Full::new(text.into()));
    *answer.status_mut() = status;
    let kind = HeaderValue::from_static("text/plain; charset=utf-8");
    answer.headers_mut().insert(header::CONTENT_TYPE, kind);
    answer
}

fn file(file: &page::File, build: &str) -> Answer {
    let mut answer = Response::new(Full::from(file.text(build)));
    let kind = HeaderValue::from_static(file.kind);
    answer.headers_mut().insert(header::CONTENT_TYPE, kind);
    answer
}

/// Another build has other addresses for its files, so a phone may keep them. They are the same for everybody.
fn kept(known: &page::File, build: &str) -> Answer {
    let mut answer = file(known, build);
    let keep = HeaderValue::from_static("private, max-age=31536000, immutable");
    answer.headers_mut().insert(header::CACHE_CONTROL, keep);
    answer
}

/// What the person knows the phone by. The browser can say anything, so these are only words of our own.
fn called(agent: &str) -> &'static str {
    if agent.contains("Battlecruiser-Android") {
        return "Android app";
    }
    let mut known = ["iPhone", "iPad", "Android"].into_iter();
    known
        .find(|name| agent.contains(name))
        .unwrap_or("Another device")
}

/// The kernel ends a connection whose other side does not acknowledge what was sent to it within `SILENCE`. One that
/// nobody uses is asked after a minute whether it is still there, and has the same time to answer.
fn set_up(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let (unanswered, silence) = system::unanswered(SILENCE);
    set(stream, libc::IPPROTO_TCP, unanswered, silence)?;
    set(stream, libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1)?;
    set(stream, libc::IPPROTO_TCP, system::TCP_IDLE, 60)?;
    let seconds = SILENCE.as_secs() as i32;
    set(stream, libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, seconds)
}

#[cfg(test)]
mod tests;
