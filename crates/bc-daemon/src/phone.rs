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
use std::io;
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use tokio::net::{TcpListener, TcpSocket};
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
        Place::Tailnet => {
            tailnet::address().map(|(ip, interface)| (SocketAddr::new(ip, PORT), interface))
        }
        Place::At(address) => Some((address, 0)),
    };
    loop {
        let address = find();
        let (listener, access) = match address {
            None => (
                None,
                blocked("Tailscale is not connected on this computer."),
            ),
            Some((address, interface)) => match listen(address, interface) {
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

/// Linux takes what comes in anywhere for any address it has, unless the socket belongs to one interface. 0 is all.
fn listen(address: SocketAddr, interface: u32) -> Result<(TcpListener, SocketAddr), String> {
    let open = || {
        let socket = match address {
            SocketAddr::V4(_) => TcpSocket::new_v4(),
            SocketAddr::V6(_) => TcpSocket::new_v6(),
        }?;
        socket.set_reuseaddr(true)?;
        let only = interface as i32;
        set(&socket, libc::SOL_SOCKET, libc::SO_BINDTOIFINDEX, only)?;
        socket.bind(address)?;
        let listener = socket.listen(128)?;
        let address = listener.local_addr()?;
        Ok((listener, address))
    };
    open().map_err(|error: io::Error| {
        let port = address.port();
        if error.kind() == io::ErrorKind::AddrInUse {
            return format!("Another program uses port {port}. Close it and switch this on again.");
        }
        format!("Port {port} can't be opened: {error}")
    })
}

fn set(socket: &impl AsRawFd, level: i32, name: i32, value: i32) -> io::Result<()> {
    let size = size_of::<i32>() as libc::socklen_t;
    let value = (&raw const value).cast();
    match unsafe { libc::setsockopt(socket.as_raw_fd(), level, name, value, size) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
