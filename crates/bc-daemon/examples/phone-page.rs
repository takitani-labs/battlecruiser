//! Shows the page for a phone with the data of the fake daemon, for whoever works on it. Anybody on this machine can
//! open it, so it is not for a real daemon.
//!
//! BATTLECRUISER_HOME=/some/empty/dir cargo run -p bc-ui --example fake-daemon
//! BATTLECRUISER_HOME=/some/empty/dir cargo run -p bc-daemon --example phone-page -- 8080
//!
//! "http://127.0.0.1:8080/" asks for a code first, which is 2222-2222. "/#2222-2222" is what a QR code opens. After that
//! it is the page, and "/#10" is thread 10 of the fake daemon. "/forget" forgets the phone. While the fake daemon does not
//! run, the page has no connection.

use bc_daemon::phone::page::{APP, Answer, PAIR, file, fixed, guard};
use futures_util::{SinkExt as _, StreamExt as _};
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper::header::{CONTENT_TYPE, COOKIE, HOST, HeaderValue, LOCATION, ORIGIN, SET_COOKIE};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, UnixStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;
use tokio_tungstenite::tungstenite::protocol::{Message, Role};

const BUILD: &str = "preview";

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let port = std::env::args().nth(1).and_then(|port| port.parse().ok());
    let home = std::env::var_os(bc_proto::home::HOME_VAR).map(PathBuf::from);
    let (Some(port), Some(home)) = (port, home) else {
        anyhow::bail!("give it a port, and in BATTLECRUISER_HOME where the fake daemon runs");
    };
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    println!("http://{}/", listener.local_addr()?);
    let socket = bc_proto::home::socket(&home);
    loop {
        let (stream, _) = listener.accept().await?;
        let socket = socket.clone();
        tokio::spawn(async move {
            let answer = service_fn(|request| answer(request, socket.clone()));
            hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), answer)
                .with_upgrades()
                .await
        });
    }
}

async fn answer(mut request: Request<Incoming>, socket: PathBuf) -> Result<Answer, Infallible> {
    let head = |name| {
        let value = request.headers().get(name);
        value
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let (host, origin) = (head(HOST), head(ORIGIN));
    let socket_url = format!("ws://{host}");
    let path = request.uri().path().to_owned();
    // No other page in the browser of whoever works on it may speak through it.
    let own =
        host.starts_with("127.0.0.1:") && (origin.is_empty() || origin == format!("http://{host}"));
    if !own {
        let mut answer = Response::new(Full::default());
        *answer.status_mut() = StatusCode::FORBIDDEN;
        return Ok(guard(answer, ""));
    }
    if path == "/talk"
        && let Ok(answer) = create_response_with_body(&request, Full::default)
    {
        let upgrade = hyper::upgrade::on(&mut request);
        tokio::spawn(async move {
            let stream = TokioIo::new(upgrade.await?);
            talk(
                WebSocketStream::from_raw_socket(stream, Role::Server, None).await,
                socket,
            )
            .await
        });
        return Ok(guard(answer, &socket_url));
    }
    if request.method() == Method::GET
        && let Some(answer) = fixed(&path)
    {
        return Ok(guard(answer, &socket_url));
    }
    let paired = head(COOKIE).contains("preview=1");
    let mut answer = Response::new(Full::default());
    if request.method() == Method::POST {
        let code = request.into_body().collect().await;
        if code.is_ok_and(|code| code.to_bytes().eq_ignore_ascii_case(b"2222-2222")) {
            *answer.body_mut() = "secret".into();
            let cookie = HeaderValue::from_static("preview=1; Path=/; SameSite=Strict");
            answer.headers_mut().insert(SET_COOKIE, cookie);
        } else {
            *answer.body_mut() = "This is not the code. Type it again.".into();
            *answer.status_mut() = StatusCode::FORBIDDEN;
        }
    } else if path == "/forget" {
        let cookie = HeaderValue::from_static("preview=; Path=/; Max-Age=0");
        answer.headers_mut().insert(SET_COOKIE, cookie);
        let start = HeaderValue::from_static("/");
        answer.headers_mut().insert(LOCATION, start);
        *answer.status_mut() = StatusCode::SEE_OTHER;
    } else {
        let known = match path.as_str() {
            "/" if paired => Some(&APP),
            "/" | "/pair" => Some(&PAIR),
            _ => path.strip_prefix("/preview/").and_then(file),
        };
        match known {
            None => *answer.status_mut() = StatusCode::NOT_FOUND,
            Some(file) => {
                if std::ptr::eq(file, &PAIR) {
                    *answer.status_mut() = StatusCode::UNAUTHORIZED;
                }
                *answer.body_mut() = file.text(BUILD).into();
                let kind = HeaderValue::from_static(file.kind);
                answer.headers_mut().insert(CONTENT_TYPE, kind);
            }
        }
    }
    Ok(guard(answer, &socket_url))
}

/// The fake daemon speaks the same messages, one in a line.
async fn talk(
    page: WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>,
    socket: PathBuf,
) -> anyhow::Result<()> {
    let (read, mut write) = UnixStream::connect(socket).await?.into_split();
    let mut lines = BufReader::new(read).lines();
    let (mut to, mut from) = page.split();
    let calls = async {
        while let Some(Ok(Message::Text(text))) = from.next().await {
            write.write_all(text.as_bytes()).await?;
            write.write_all(b"\n").await?;
        }
        anyhow::Ok(())
    };
    let news = async {
        while let Some(line) = lines.next_line().await? {
            to.send(Message::text(line)).await?;
        }
        anyhow::Ok(())
    };
    tokio::select! {
        ended = calls => ended,
        ended = news => ended,
    }
}
