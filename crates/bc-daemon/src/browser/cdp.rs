use super::{Answer, ENDED, GONE, NO_CHROME, REFUSED, SLOW, fault};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{Error, Message, protocol::WebSocketConfig};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};

#[derive(Clone)]
pub struct Connection {
    calls: mpsc::UnboundedSender<Command>,
    /// Whether the windows of a browser context are private. That never changes.
    pub(super) private: Arc<Mutex<HashMap<String, bool>>>,
}

struct Command {
    method: &'static str,
    params: Value,
    session: Option<String>,
    answer: oneshot::Sender<Answer<Value>>,
    crashed: bool,
}

pub fn directory() -> Option<PathBuf> {
    let set = |name| {
        std::env::var_os(name)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    set(bc_proto::home::CHROME_VAR).or_else(|| {
        let config = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))?;
        Some(config.join("google-chrome"))
    })
}

pub async fn connect(dir: Option<PathBuf>) -> Answer<Connection> {
    let (port, path) = tokio::task::spawn_blocking(move || {
        let file = std::fs::read_to_string(dir?.join("DevToolsActivePort")).ok()?;
        let mut lines = file.lines();
        let port = lines.next()?.parse::<u16>().ok()?;
        let path = lines.next()?;
        path.starts_with('/').then(|| (port, path.to_owned()))
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| fault(NO_CHROME))?;
    let stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|_| fault(NO_CHROME))?;
    handshake(stream, &format!("ws://127.0.0.1:{port}{path}")).await
}

pub(super) async fn handshake<S>(stream: S, url: &str) -> Answer<Connection>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let limit = Some(128 * 1024 * 1024);
    let config = WebSocketConfig::default()
        .max_frame_size(limit)
        .max_message_size(limit);
    // No Origin and no timeout here. Chrome waits for the person to answer.
    let (socket, _) = client_async_with_config(url, stream, Some(config))
        .await
        .map_err(|e| match e {
            Error::Http(response) if response.status() == 403 => fault(REFUSED),
            _ => fault(NO_CHROME),
        })?;
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(run(socket, rx));
    Ok(Connection {
        calls: tx,
        private: Arc::default(),
    })
}

impl Connection {
    pub fn closed(&self) -> bool {
        self.calls.is_closed()
    }

    pub async fn command(
        &self,
        session: Option<&str>,
        method: &'static str,
        params: Value,
    ) -> Answer<Value> {
        let seconds = if method == "Runtime.evaluate" && params["contextId"].is_number() {
            10
        } else {
            5
        };
        let (answer, wait) = oneshot::channel();
        self.calls
            .send(Command {
                method,
                params,
                session: session.map(str::to_owned),
                answer,
                crashed: false,
            })
            .map_err(|_| fault(ENDED))?;
        timeout(Duration::from_secs(seconds), wait)
            .await
            .map_err(|_| fault(SLOW))?
            .map_err(|_| fault(ENDED))?
    }
}

async fn run<S: AsyncRead + AsyncWrite + Unpin>(
    mut socket: WebSocketStream<S>,
    mut calls: mpsc::UnboundedReceiver<Command>,
) {
    let mut pending = HashMap::new();
    let mut id = 0u64;
    loop {
        tokio::select! {
            next = calls.recv() => {
                let Some(mut call) = next else { break };
                pending.retain(|_, c: &mut Command| !c.answer.is_closed());
                if call.answer.is_closed() { continue }
                id += 1;
                let mut message = json!({"id":id, "method":call.method, "params":call.params.take()});
                if let Some(session) = &call.session {
                    message["sessionId"] = json!(session);
                }
                if socket.send(Message::text(message.to_string())).await.is_err() { break }
                pending.insert(id, call);
            }
            next = socket.next() => {
                let text = match next {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => continue,
                };
                let parsed = if text.len() > 64 * 1024 {
                    tokio::task::spawn_blocking(move || serde_json::from_str(&text).ok()).await.ok().flatten()
                } else {
                    serde_json::from_str(&text).ok()
                };
                if let Some(message) = parsed {
                    receive(message, &mut pending);
                }
            }
        }
    }
}

fn receive(mut message: Value, pending: &mut HashMap<u64, Command>) {
    let session = message["sessionId"].as_str();
    if message["method"] == "Inspector.targetCrashed" && session.is_some() {
        for call in pending.values_mut() {
            if call.method == "Inspector.enable" && call.session.as_deref() == session {
                call.crashed = true;
            }
        }
        return;
    }
    let Some(id) = message["id"].as_u64() else {
        return;
    };
    let result = if let Some(error) = message["error"]["message"].as_str() {
        let gone =
            message["error"]["code"] == -32001 || error.contains("No target with given id found");
        Err(fault(if gone { GONE } else { SLOW }))
    } else if message["result"].is_object() {
        Ok(message["result"].take())
    } else {
        return;
    };
    if let Some(call) = pending.remove(&id) {
        let _ = call.answer.send(if call.method == "Inspector.enable" {
            result.map(|_| Value::Bool(call.crashed))
        } else {
            result
        });
    }
}
