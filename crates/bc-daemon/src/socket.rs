use crate::core::{Client, Input, Token};
use crate::hub::{Incoming, Sender};
use crate::system::Stream;
use crate::system::{Listener, OwnedWriteHalf};
use crate::terminal::{Caller, Terminals, Window};
use bc_proto::{Call, ClientMsg, MAX_CALL_BYTES, PROTO};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot};

pub enum Peer {
    Request(OwnedWriteHalf),
    Window {
        tx: mpsc::UnboundedSender<Arc<Vec<u8>>>,
        queued: Arc<AtomicUsize>,
        cancel: oneshot::Sender<()>,
    },
}

pub async fn accept(mut listener: Listener, hub: Sender, terminals: Arc<Terminals>) {
    for id in 1..=u64::MAX {
        match listener.accept().await {
            Ok(stream) => {
                let (hub, terminals) = (hub.clone(), terminals.clone());
                tokio::spawn(async move {
                    let _ = client(stream, id, hub.clone(), &terminals).await;
                    terminals.leave(id);
                    let _ = hub.send(Input::Gone(id).into()).await;
                });
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                log!("Refused a client with another uid")
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

async fn message(
    reader: &mut BufReader<impl AsyncRead + Unpin>,
    buf: &mut Vec<u8>,
    first: bool,
) -> io::Result<ClientMsg> {
    buf.clear();
    buf.shrink_to(64 * 1024);
    let n = reader
        .take((MAX_CALL_BYTES + 1) as u64)
        .read_until(b'\n', buf)
        .await?;
    if n > 0
        && n <= MAX_CALL_BYTES
        && buf.last() == Some(&b'\n')
        && let Ok(m) = serde_json::from_slice::<ClientMsg>(buf)
        && first != matches!(m, ClientMsg::Call { .. })
    {
        return Ok(m);
    }
    if n > 0 {
        let kind = if n > MAX_CALL_BYTES {
            "oversized line"
        } else if first {
            "invalid greeting"
        } else {
            "invalid call"
        };
        log!("Dropped client with {kind} ({n} bytes)");
    }
    Err(io::ErrorKind::InvalidData.into())
}

async fn client(
    stream: Stream,
    id: Client,
    hub: Sender,
    terminals: &Arc<Terminals>,
) -> io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let mut buf = vec![];
    let input = match message(&mut reader, &mut buf, true).await? {
        ClientMsg::Stop { if_idle } => Input::Stop(Some(id), if_idle),
        ClientMsg::HandOver { program } => Input::HandOver(id, program.into()),
        ClientMsg::Hello { proto, .. } => Input::Hello(id, proto),
        _ => return Ok(()),
    };
    if !matches!(input, Input::Hello(_, PROTO)) {
        let _ = hub
            .send(Incoming {
                input,
                peer: Some((id, Peer::Request(write))),
            })
            .await;
        return Ok(());
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<Arc<Vec<u8>>>();
    let queued = Arc::new(AtomicUsize::new(0));
    let (cancel, closed) = oneshot::channel();
    let peer = Peer::Window {
        tx: tx.clone(),
        queued: queued.clone(),
        cancel,
    };
    if hub
        .send(Incoming {
            input,
            peer: Some((id, peer)),
        })
        .await
        .is_err()
    {
        return Ok(());
    }
    let full = Arc::new(Notify::new());
    let window = Window {
        tx,
        queued: queued.clone(),
        full: full.clone(),
    };
    let reading = async {
        while let Ok(ClientMsg::Call { id: call_id, call }) =
            message(&mut reader, &mut buf, false).await
        {
            // Past the hub, which can wait for the disk.
            if let Call::ReturnToNative { instance } = call {
                let caller = Caller::new(Token(id, call_id), window.clone());
                terminals.return_to_native(caller, instance);
                continue;
            }
            if let Call::AgentTerminal { instance, call } = call {
                let caller = Caller::new(Token(id, call_id), window.clone());
                terminals.agent_call(caller, instance, call);
                continue;
            }
            if let Call::Terminal { thread, call } = call {
                let caller = Caller::new(Token(id, call_id), window.clone());
                terminals.call(caller, thread, call).await;
                continue;
            }
            if hub
                .send(Input::Call(Token(id, call_id), call).into())
                .await
                .is_err()
            {
                break;
            }
        }
    };
    let writing = async {
        while let Some(line) = rx.recv().await {
            if write.write_all(&line).await.is_err() {
                break;
            }
            queued.fetch_sub(line.len(), Relaxed);
        }
    };
    let closed = async {
        let _ = closed.await;
        // What was said before still goes out.
        tokio::task::yield_now().await;
    };
    tokio::select! {
        _ = closed => {},
        _ = full.notified() => log!("Dropped client {id}"),
        _ = reading => {},
        _ = writing => {},
    }
    Ok(())
}

#[cfg(test)]
mod tests;
