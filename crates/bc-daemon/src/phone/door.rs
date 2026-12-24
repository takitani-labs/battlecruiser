//! Who gets in, and what they get. Whoever is in can make agents run commands, so everything is refused unless it is
//! known to be right.

use super::{Place, call, page, tailnet};
use crate::core::phones::{AtDoor, Paired, hash, hash_code};
use crate::core::{Client, Input, Token, error};
use crate::hub::{Incoming, Sender};
use crate::socket::Peer;
use bc_proto::{ClientMsg, ErrorCode, PROTO, PhoneId, ServerMsg, encode};
use futures_util::{SinkExt as _, StreamExt as _};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::{Bytes, Incoming as Body};
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::collections::HashMap;
use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::os::fd::AsRawFd as _;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;
use tokio_tungstenite::tungstenite::protocol::{Message, Role, WebSocketConfig};

/// How long somebody who is not paired may stay, and how long a request may take to arrive.
const PATIENCE: Duration = Duration::from_secs(10);
/// Connections of those who are not paired: from one address, which is enough for a browser, and from all.
const FROM_ONE: usize = 16;
const FROM_ALL: usize = 64;
/// A page may hold two texts of the largest size, and JSON makes them longer.
const MAX_CALL_BYTES: usize = 8 * 1024 * 1024;
/// A phone that sleeps acknowledges nothing. Without this, what it misses would pile up here.
const SILENCE: Duration = Duration::from_secs(30);

/// Windows count from 1.
static NEXT: AtomicU64 = AtomicU64::new(1 << 63);

type Answer = Response<Full<Bytes>>;

#[derive(Clone)]
pub struct Door {
    hub: Sender,
    build: String,
    address: SocketAddr,
    place: Place,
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
    /// Until it showed the token of a phone.
    stranger: Mutex<Option<Stranger>>,
    /// It becomes a WebSocket when its answer is written.
    talk: Mutex<Option<(OnUpgrade, PhoneId)>>,
}

impl Door {
    pub fn new(hub: Sender, build: String, address: SocketAddr, place: Place) -> Self {
        Self {
            hub,
            build,
            address,
            place,
            strangers: Strangers::default(),
        }
    }

    pub async fn open(self, listener: &TcpListener, guests: &mut JoinSet<()>) {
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
            // Linux takes what comes from any network for any address it has.
            if matches!(self.place, Place::Tailnet) && !tailnet::contains(from.ip()) {
                continue;
            }
            if let Some(stranger) = Stranger::new(from.ip(), &self.strangers) {
                guests.spawn(self.clone().serve(stream, stranger));
            }
        }
    }

    async fn serve(self, stream: TcpStream, stranger: Stranger) {
        if set_up(&stream).is_err() {
            return;
        }
        let guest = Guest {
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
                () = sleep(PATIENCE) => false,
            };
            if !ended {
                if lock(&guest.stranger).is_some() {
                    return;
                }
                let _ = http.await;
            }
        }
        let talk = lock(&guest.talk).take();
        if let Some((upgrade, phone)) = talk
            && let Ok(stream) = upgrade.await
        {
            self.talk(stream, phone).await;
        }
    }

    async fn answer(&self, guest: &Guest, request: Request<Body>) -> Answer {
        let Some(host) = self.host(request.headers()).await else {
            let why = "This is not the address of this computer in your tailnet.";
            return guard(say(StatusCode::MISDIRECTED_REQUEST, why), "");
        };
        guard(self.route(guest, &host, request).await, &host)
    }

    async fn route(&self, guest: &Guest, host: &str, mut request: Request<Body>) -> Answer {
        let path = request.uri().path().to_owned();
        let (pair, talk) = (path == "/pair", path == "/talk");
        if pair || talk {
            let own = format!("http://{host}");
            let origin = one(request.headers(), header::ORIGIN);
            if origin.is_none_or(|origin| origin.as_bytes() != own.as_bytes()) {
                return say(StatusCode::FORBIDDEN, "Open the page itself.");
            }
        }
        let method = if pair { Method::POST } else { Method::GET };
        if *request.method() != method {
            return say(StatusCode::METHOD_NOT_ALLOWED, "This does not work here.");
        }
        if pair {
            return self.pair(request).await;
        }
        let phone = self.phone(request.headers()).await;
        if phone.is_some() {
            lock(&guest.stranger).take();
        }
        if path == "/" {
            return match phone {
                Some(_) => file(&page::APP, &self.build),
                None => {
                    let mut answer = file(&page::PAIR, &self.build);
                    *answer.status_mut() = StatusCode::UNAUTHORIZED;
                    answer
                }
            };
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
                *lock(&guest.talk) = Some((upgrade, phone));
                answer
            }
            (Some(_), Some(known)) => kept(known, &self.build),
            (None, Some(known)) if known.public => kept(known, &self.build),
            (Some(_), None) => say(StatusCode::NOT_FOUND, "There is nothing here."),
            (None, _) => say(StatusCode::UNAUTHORIZED, "This phone is not paired."),
        }
    }

    /// The host that the request is for, if it is this machine. Otherwise any website could point a name of its own
    /// here and speak through the phone.
    async fn host(&self, headers: &HeaderMap) -> Option<String> {
        let host = one(headers, header::HOST)?.to_str().ok()?;
        if host == self.address.to_string() {
            return Some(host.into());
        }
        let (asked, port) = host.rsplit_once(':')?;
        if port != self.address.port().to_string() || asked.parse::<IpAddr>().is_ok() {
            return None;
        }
        let asked = asked.trim_end_matches('.').to_ascii_lowercase();
        let name = tailnet::name().await?;
        let short = name.split('.').next();
        (asked == name || Some(asked.as_str()) == short).then(|| host.into())
    }

    /// Whose token the request shows.
    async fn phone(&self, headers: &HeaderMap) -> Option<PhoneId> {
        let name = self.cookie();
        let mut cookies = headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|all| all.to_str().ok())
            .flat_map(|all| all.split(';'))
            .filter_map(|cookie| cookie.trim().split_once('='));
        let (_, token) = cookies.find(|(key, _)| *key == name)?;
        let (answer, known) = oneshot::channel();
        let ask = Input::Phone(AtDoor::Who(hash(token), answer));
        self.hub.send(ask.into()).await.ok()?;
        known.await.ok()?
    }

    /// A browser sends the cookies of a host to all of its ports.
    fn cookie(&self) -> String {
        format!("battlecruiser-{}", self.address.port())
    }

    async fn pair(&self, request: Request<Body>) -> Answer {
        let agent = one(request.headers(), header::USER_AGENT);
        let name = called(agent.and_then(|agent| agent.to_str().ok()).unwrap_or(""));
        let Ok(body) = Limited::new(request.into_body(), 64).collect().await else {
            return say(StatusCode::PAYLOAD_TOO_LARGE, "This is not a code.");
        };
        let code = hash_code(&String::from_utf8_lossy(&body.to_bytes()));
        let (answer, paired) = oneshot::channel();
        let ask = Input::Phone(AtDoor::Pair { code, name, answer });
        let _ = self.hub.send(ask.into()).await;
        let token = match paired.await {
            Ok(Paired::Token(token)) => token,
            Ok(Paired::Wrong) => {
                return say(StatusCode::FORBIDDEN, "This is not the code. Look again.");
            }
            Ok(Paired::NoCode) => {
                let why = "This code does not work any more. Ask for a new one on your computer.";
                return say(StatusCode::GONE, why);
            }
            Err(_) => return say(StatusCode::SERVICE_UNAVAILABLE, "Try again in a moment."),
        };
        // 400 days is as long as browsers keep one.
        let cookie = format!(
            "{}={token}; Path=/; Max-Age=34560000; HttpOnly; SameSite=Strict",
            self.cookie()
        );
        let Ok(mut cookie) = HeaderValue::try_from(cookie) else {
            return say(StatusCode::INTERNAL_SERVER_ERROR, "Try again in a moment.");
        };
        cookie.set_sensitive(true);
        let mut answer = say(StatusCode::OK, "Paired.");
        answer.headers_mut().insert(header::SET_COOKIE, cookie);
        answer
    }

    /// The same as `socket::client`, for a phone.
    async fn talk(&self, stream: Upgraded, phone: PhoneId) {
        let config = WebSocketConfig::default()
            .read_buffer_size(8 * 1024)
            .write_buffer_size(0)
            .max_message_size(Some(MAX_CALL_BYTES))
            .max_frame_size(Some(MAX_CALL_BYTES));
        let io = TokioIo::new(stream);
        let socket = WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await;
        let (mut write, mut read) = socket.split();
        let mut next = async || loop {
            match read.next().await? {
                Ok(Message::Text(text)) => return serde_json::from_str::<ClientMsg>(&text).ok(),
                Ok(Message::Ping(_) | Message::Pong(_)) => {}
                _ => return None,
            }
        };
        let Ok(Some(ClientMsg::Hello { proto, .. })) = timeout(PATIENCE, next()).await else {
            return;
        };
        if proto != PROTO {
            // Its page is from another version. It loads itself again when it hears this.
            let refused = encode(&ServerMsg::Refused {
                proto: PROTO,
                build: self.build.clone(),
                running: 0,
            });
            let _ = write.send(text(&refused)).await;
            return;
        }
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
            input: Input::Phone(AtDoor::Hello(id, phone)),
            peer: Some((id, peer)),
        };
        if self.hub.send(hello).await.is_err() {
            return;
        }
        let reading = async {
            while let Some(ClientMsg::Call { id: call_id, call }) = next().await {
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

fn text(line: &[u8]) -> Message {
    Message::text(String::from_utf8_lossy(line).into_owned())
}

/// The header if it is there exactly once.
fn one(headers: &HeaderMap, name: header::HeaderName) -> Option<&HeaderValue> {
    let mut all = headers.get_all(name).iter();
    all.next().filter(|_| all.next().is_none())
}

fn say(status: StatusCode, text: &'static str) -> Answer {
    let mut answer = Response::new(Full::from(text));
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

/// What every answer says to the browser. `host` is ours, or empty.
fn guard(mut answer: Answer, host: &str) -> Answer {
    // Some browsers do not count a WebSocket as 'self'.
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; \
         connect-src 'self' ws://{host}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; \
         require-trusted-types-for 'script'; trusted-types 'none'"
    );
    let headers = answer.headers_mut();
    if let Ok(policy) = HeaderValue::try_from(policy) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    for (name, value) in [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (
            header::HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    let nothing = HeaderValue::from_static("no-store");
    headers.entry(header::CACHE_CONTROL).or_insert(nothing);
    answer
}

/// What the person knows the phone by. The browser can say anything, so these are only words of our own.
fn called(agent: &str) -> String {
    let find = |names: &[(&str, &'static str)]| {
        let mut names = names.iter();
        names.find(|(sign, _)| agent.contains(sign)).map(|n| n.1)
    };
    let device = find(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Macintosh", "Mac"),
        ("Windows", "Windows"),
        ("Linux", "Linux"),
    ]);
    // Most of them also claim to be the ones further down.
    let browser = find(&[
        ("Firefox/", "Firefox"),
        ("FxiOS/", "Firefox"),
        ("SamsungBrowser/", "Samsung Internet"),
        ("Edg", "Edge"),
        ("CriOS/", "Chrome"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    match (device, browser) {
        (Some(device), Some(browser)) => format!("{device}, {browser}"),
        (Some(one), None) | (None, Some(one)) => one.into(),
        (None, None) => "Unknown device".into(),
    }
}

/// The kernel ends a connection whose other side is silent although something was sent to it, and looks after a quarter
/// of an hour whether one that nobody uses is still there.
fn set_up(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    for (level, name, value) in [
        (
            libc::IPPROTO_TCP,
            libc::TCP_USER_TIMEOUT,
            SILENCE.as_millis() as i32,
        ),
        (libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1),
        (libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, 900),
    ] {
        let size = size_of::<i32>() as libc::socklen_t;
        let set = unsafe {
            let value = (&raw const value).cast();
            libc::setsockopt(stream.as_raw_fd(), level, name, value, size)
        };
        if set != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_is_called_by_what_it_is() {
        for (agent, name) in [
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) \
                 Version/19.1 Mobile/15E148 Safari/604.1",
                "iPhone, Safari",
            ),
            (
                "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile \
                 Safari/537.36",
                "Android, Chrome",
            ),
            (
                "Mozilla/5.0 (Android 16; Mobile; rv:146.0) Gecko/146.0 Firefox/146.0",
                "Android, Firefox",
            ),
            ("curl/8", "Unknown device"),
            ("<script>iPad</script>", "iPad"),
        ] {
            assert_eq!(called(agent), name);
        }
    }

    #[test]
    fn strangers_are_counted_until_they_go() {
        let all = Strangers::default();
        let ip = |n: u8| IpAddr::from([100, 64, 0, n]);
        let mut here: Vec<_> = (0..FROM_ONE).map(|_| Stranger::new(ip(1), &all)).collect();
        assert!(here.iter().all(Option::is_some));
        assert!(Stranger::new(ip(1), &all).is_none());
        for n in 2.. {
            let Some(next) = Stranger::new(ip(n), &all) else {
                break;
            };
            here.push(Some(next));
        }
        assert_eq!(here.len(), FROM_ALL);
        here.clear();
        assert!(lock(&all).is_empty());
    }
}
