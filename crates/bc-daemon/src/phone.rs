//! The way in for phones: a small web page, and over a WebSocket the messages that a window speaks too. It is open
//! only inside the person's tailnet, which encrypts it.

mod call;
mod door;
pub mod page;
mod tailnet;

use crate::core::Input;
use crate::core::phones::AtDoor;
use crate::hub::Sender;
use bc_proto::Access;
use door::Door;
use std::future::pending;
use std::net::SocketAddr;
use tokio::net::TcpListener;
use tokio::task::JoinSet;

/// Bookmarks hold it, so it never changes.
const PORT: u16 = 7447;

#[derive(Clone, Copy)]
pub enum Place {
    /// The address that Tailscale gave this machine.
    Tailnet,
    /// For tests. No setting leads here.
    At(SocketAddr),
}

/// Until it is aborted, which closes the port and every connection.
pub async fn run(place: Place, hub: Sender, build: String) {
    let mut news = match place {
        Place::Tailnet => tailnet::News::new().ok(),
        Place::At(_) => None,
    };
    let find = || match place {
        Place::Tailnet => tailnet::address().map(|ip| SocketAddr::new(ip, PORT)),
        Place::At(address) => Some(address),
    };
    loop {
        let address = find();
        let (listener, access) = match address {
            None => (
                None,
                blocked("Tailscale is not connected on this computer."),
            ),
            Some(address) => match listen(address).await {
                Ok((listener, address)) => {
                    let url = format!("http://{address}");
                    (Some((listener, address)), Access::On { url })
                }
                Err(why) => (None, blocked(&why)),
            },
        };
        let told = hub.send(Input::Phone(AtDoor::Access(access)).into());
        if told.await.is_err() {
            return;
        }
        let moved = async {
            let Some(news) = &mut news else {
                return pending().await;
            };
            loop {
                news.next().await;
                if listener.is_none() || find() != address {
                    return;
                }
            }
        };
        let mut guests = JoinSet::new();
        match &listener {
            Some((listener, address)) => {
                let door = Door::new(hub.clone(), build.clone(), *address, place);
                tokio::select! {
                    () = door.open(listener, &mut guests) => {}
                    () = moved => {}
                }
            }
            None => moved.await,
        }
        guests.shutdown().await;
    }
}

fn blocked(why: &str) -> Access {
    Access::Blocked { why: why.into() }
}

async fn listen(address: SocketAddr) -> Result<(TcpListener, SocketAddr), String> {
    let open = async {
        let listener = TcpListener::bind(address).await?;
        let address = listener.local_addr()?;
        Ok((listener, address))
    };
    open.await.map_err(|error: std::io::Error| {
        if error.kind() == std::io::ErrorKind::AddrInUse {
            return format!("Another program uses port {}.", address.port());
        }
        format!("Port {} can't be opened: {error}", address.port())
    })
}
