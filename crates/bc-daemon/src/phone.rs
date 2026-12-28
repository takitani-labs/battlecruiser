//! The way in for phones: a small web page, and over a WebSocket the messages that a window speaks too. It is open
//! only inside the person's tailnet, which encrypts it.

mod call;
mod door;
pub mod page;
mod tailnet;

use crate::core::Input;
use crate::core::phones::AtDoor;
use crate::hub::Sender;
use crate::system;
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
                blocked(
                    "Tailscale is not connected on this computer. Connect it, and this goes on by itself.",
                ),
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

/// The system takes what comes in anywhere for any address it has, unless the socket belongs to one interface. 0 is all.
fn listen(address: SocketAddr, interface: u32) -> Result<(TcpListener, SocketAddr), String> {
    let open = || {
        let socket = match address {
            SocketAddr::V4(_) => TcpSocket::new_v4(),
            SocketAddr::V6(_) => TcpSocket::new_v6(),
        }?;
        socket.set_reuseaddr(true)?;
        let only = interface as i32;
        let (level, name) = system::one_interface(address.ip());
        set(&socket, level, name, only)?;
        socket.bind(address)?;
        let listener = socket.listen(128)?;
        let address = listener.local_addr()?;
        Ok((listener, address))
    };
    open().map_err(|error: io::Error| {
        let port = address.port();
        if error.kind() == io::ErrorKind::AddrInUse {
            return format!("Another program uses port {port}. Close it, then try again.");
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

#[cfg(test)]
fn read(socket: &impl AsRawFd, level: i32, name: i32) -> i32 {
    let mut value = 0;
    let mut size = size_of::<i32>() as libc::socklen_t;
    let to = (&raw mut value).cast();
    let read = unsafe { libc::getsockopt(socket.as_raw_fd(), level, name, to, &mut size) };
    assert_eq!(read, 0);
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[tokio::test]
    async fn the_port_is_open_on_one_interface_only() {
        let lo = [c"lo", c"lo0"].map(|name| unsafe { libc::if_nametoindex(name.as_ptr()) });
        let lo = lo.into_iter().max().filter(|lo| *lo > 0).unwrap();
        let (level, name) = system::one_interface(Ipv4Addr::LOCALHOST.into());
        for interface in [lo, 0] {
            let (listener, _) = listen("127.0.0.1:0".parse().unwrap(), interface).unwrap();
            let bound = read(&listener, level, name);
            assert_eq!(bound, interface as i32);
        }
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod own_network {
    use super::*;
    use crate::hub::Incoming;
    use std::path::Path;
    use std::process::Command;
    use std::time::Duration;
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use tokio::time::timeout;

    const NAME: &str = "phone::own_network::the_door_follows_the_address";
    const INSIDE: &str = "BATTLECRUISER_TEST_OWN_NETWORK";

    fn ip(what: &str) {
        let done = Command::new("ip").args(what.split(' ')).status();
        assert!(done.unwrap().success(), "{what}");
    }

    /// In a network that only this test has.
    #[tokio::test]
    async fn the_door_follows_the_address() {
        if std::env::var_os(INSIDE).is_none() {
            let alone = |program: &Path| {
                let mut command = Command::new("unshare");
                command.args(["--map-root-user", "--net"]).arg(program);
                command
            };
            if !alone(Path::new("true"))
                .output()
                .is_ok_and(|probe| probe.status.success())
            {
                eprintln!("SKIPPED: this machine does not let a test have a network of its own");
                return;
            }
            let mut inside = alone(&std::env::current_exe().unwrap());
            inside
                .args(["--exact", NAME, "--nocapture"])
                .env(INSIDE, "1");
            let out = inside.output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{out:?}");
            return;
        }
        let (hub, mut heard) = mpsc::channel(1);
        let door = tokio::spawn(run(Place::Tailnet, hub, "b1".into()));
        let mut access = async || match timeout(Duration::from_secs(15), heard.recv()).await {
            Ok(Some(Incoming {
                input: Input::Phone(AtDoor::Access(access)),
                ..
            })) => access,
            _ => panic!("the door says nothing"),
        };
        assert!(matches!(access().await, Access::Blocked { .. }));
        ip("link set lo up");
        ip("link add tailscale0 type dummy");
        ip("link set tailscale0 up");
        for address in ["100.64.0.1", "100.64.0.2"] {
            ip(&format!("address add {address}/32 dev tailscale0"));
            let url = format!("http://{address}:7447");
            // It looks again for every address that comes or goes, also on its way there.
            while access().await != (Access::On { url: url.clone() }) {}
            TcpStream::connect((address, PORT)).await.unwrap();
            ip(&format!("address del {address}/32 dev tailscale0"));
            while !matches!(access().await, Access::Blocked { .. }) {}
        }
        door.abort();
    }
}
