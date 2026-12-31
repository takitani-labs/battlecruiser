//! The launcher owns the relay for as long as the local app-server lives, including across daemon reloads.
#[cfg(target_os = "linux")]
mod worker;

use anyhow::{Context as _, Result, bail, ensure};
use bc_engine::{Session, Spec};
use bc_proto::{
    Failure, PROTO, RequestId,
    machines::{Machines, Teleport},
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::time::timeout;
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Callback, ErrorResponse, Request, Response},
        http::StatusCode,
    },
};

#[derive(Serialize, Deserialize)]
struct Checkout {
    proto: u32,
    project: String,
    workspace: RequestId,
}

pub fn session(exe: &Path, home: &Path, route: Teleport, spec: Spec) -> Result<Session, Failure> {
    let failed = |message: &str| Failure::Agent {
        message: message.into(),
    };
    let machines =
        Machines::read(home).map_err(|_| failed("Teleport cannot read Machines settings."))?;
    let local = spec.cwd.to_string_lossy();
    if !machines.hosts.iter().any(|h| route.matches(h, &local)) {
        return Err(failed(
            "The Teleport destination or mapping changed. Check Settings > Machines.",
        ));
    }
    let mut session = bc_engine_codex::Codex::native(spec, true)?;
    let launch = &mut session.launch;
    let program = std::mem::replace(&mut launch.program, exe.into());
    launch.args.splice(
        ..0,
        [
            "teleport".into(),
            route.ssh.into(),
            route.project.into(),
            route.workspace.to_string().into(),
            program.into_os_string(),
        ],
    );
    Ok(session)
}

pub fn launch(args: &[OsString]) -> Result<()> {
    let [ssh, project, workspace, program, args @ ..] = args else {
        bail!("Missing Teleport arguments")
    };
    let ssh = ssh.to_str().context("Invalid SSH destination")?;
    bc_proto::machines::check_target(ssh, None)?;
    let checkout = Checkout {
        proto: PROTO,
        project: project.to_str().context("Invalid remote path")?.into(),
        workspace: workspace.to_string_lossy().parse()?,
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
            let port = listener.local_addr()?.port();
            let token = RequestId::new_v4().to_string();
            // The child inherits both pipes. Send the endpoint before its first response.
            {
                let mut out = io::stdout().lock();
                writeln!(
                    out,
                    "{}",
                    serde_json::json!({"battlecruiserTeleport":[port, token]})
                )?;
                out.flush()?;
            }
            let mut codex = Command::new(program)
                .args(args)
                .kill_on_drop(true)
                .spawn()?;
            tokio::select! {
                status = codex.wait() => {
                    ensure!(status?.success(), "Local Codex exited");
                    Ok(())
                }
                result = connect(listener, &token, ssh, checkout) => result,
            }
        })
}

struct Bearer<'a>(&'a str);

impl Callback for Bearer<'_> {
    fn on_request(self, request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        if request
            .headers()
            .get("Authorization")
            .is_some_and(|h| h == self.0)
        {
            return Ok(response);
        }
        let mut error = ErrorResponse::new(None);
        *error.status_mut() = StatusCode::UNAUTHORIZED;
        Err(error)
    }
}

async fn accept(listener: TcpListener, token: &str) -> Result<WebSocketStream<TcpStream>> {
    let expected = format!("Bearer {token}");
    loop {
        let (socket, _) = listener.accept().await?;
        let upgrade = accept_hdr_async(socket, Bearer(&expected));
        if let Ok(Ok(ws)) = timeout(Duration::from_secs(2), upgrade).await {
            return Ok(ws);
        }
    }
}

async fn connect(listener: TcpListener, token: &str, ssh: &str, checkout: Checkout) -> Result<()> {
    let ws = accept(listener, token).await?;
    let mut command = Command::new("ssh");
    command.env_clear();
    for key in ["PATH", "HOME", "USER", "SSH_AUTH_SOCK"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let mut worker = command
        .args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "ForkAfterAuthentication=no",
            "-o",
            "ClearAllForwardings=yes",
            "--",
            ssh,
            "battlecruiserd teleport-worker",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = worker.stdin.take().context("Missing SSH stdin")?;
    let output = worker.stdout.take().context("Missing SSH stdout")?;
    let bytes = serde_json::to_vec(&checkout)?;
    input.write_u16(u16::try_from(bytes.len())?).await?;
    input.write_all(&bytes).await?;
    relay(ws, input, output).await?;
    bail!("Teleport disconnected. Check the destination and retry.")
}

async fn relay(
    ws: WebSocketStream<TcpStream>,
    mut input: ChildStdin,
    output: ChildStdout,
) -> Result<()> {
    let (mut send, mut receive) = ws.split();
    let requests = async {
        while let Some(frame) = receive.next().await {
            match frame? {
                Message::Text(raw) => {
                    let mut line = bc_engine_codex::exec_request(&raw)?;
                    line.push(b'\n');
                    input.write_all(&line).await?;
                }
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) => {}
                _ => bail!("Expected a Teleport text frame"),
            }
        }
        Ok(())
    };
    let replies = async {
        let mut output = BufReader::new(output);
        loop {
            let mut line = Vec::new();
            if (&mut output)
                .take(64 * 1024 * 1024)
                .read_until(b'\n', &mut line)
                .await?
                == 0
            {
                return Ok(());
            }
            ensure!(
                line.pop() == Some(b'\n'),
                "Incomplete or oversized Teleport frame"
            );
            send.send(Message::Text(String::from_utf8(line)?.into()))
                .await?;
        }
    };
    tokio::select! {
        result = requests => result,
        result = replies => result,
    }
}

pub fn receive() -> Result<()> {
    #[cfg(target_os = "linux")]
    return worker::run();
    #[cfg(not(target_os = "linux"))]
    bail!("Teleport requires a Linux destination with Bubblewrap")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_local_client_with_this_launch_token_can_attach() {
        for value in [None, Some("Bearer other"), Some("Bearer this-launch")] {
            let mut request = Request::default();
            if let Some(value) = value {
                request
                    .headers_mut()
                    .insert("Authorization", value.parse().unwrap());
            }
            let reply = Bearer("Bearer this-launch").on_request(&request, Response::new(()));
            match value {
                Some("Bearer this-launch") => assert!(reply.is_ok()),
                _ => assert_eq!(reply.unwrap_err().status(), StatusCode::UNAUTHORIZED),
            }
        }
    }
}
