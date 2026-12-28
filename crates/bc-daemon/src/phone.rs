//! The way in for phones: a small web page over HTTPS, and over a WebSocket the messages that a window speaks too. It
//! is open only inside the person's tailnet, with the certificate that Tailscale gets for this machine.

mod call;
mod door;
#[cfg(test)]
mod fake;
pub mod page;
pub mod push;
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
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::{TcpListener, TcpSocket};
use tokio::task::JoinSet;
use tokio::time::sleep;
use tokio_rustls::TlsAcceptor;

/// Bookmarks hold it, so it never changes.
const PORT: u16 = 7447;
/// How often to ask Tailscale whether the name or certificate changed.
const REFRESH: Duration = Duration::from_secs(3600);
const NO_TAILSCALE: &str =
    "Tailscale is not connected on this computer. Connect it, and this goes on by itself.";

#[derive(Clone)]
pub struct Place {
    /// Instead of the one that Tailscale gave this machine. For tests: no setting leads here.
    pub address: Option<SocketAddr>,
    /// Where Tailscale answers.
    pub tailscale: PathBuf,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            address: None,
            tailscale: PathBuf::from(system::TAILSCALE),
        }
    }
}

/// Until it is aborted, which closes the port and every connection.
pub async fn run(place: Place, hub: Sender, build: String) {
    run_with(place, hub, build, REFRESH).await;
}

async fn run_with(place: Place, hub: Sender, build: String, refresh: Duration) {
    let mut news = place
        .address
        .is_none()
        .then(|| tailnet::News::new().ok())
        .flatten();
    let find = || match place.address {
        None => tailnet::address().map(|(ip, interface)| (SocketAddr::new(ip, PORT), interface)),
        Some(address) => Some((address, 0)),
    };
    let mut was_open = false;
    let mut last = None;
    loop {
        let address = find();
        let Some((addr, interface)) = address else {
            was_open = false;
            if !tell(&hub, &mut last, blocked(NO_TAILSCALE)).await {
                return;
            }
            wait_moved(&mut news, &find, None).await;
            continue;
        };
        if was_open {
            was_open = false;
            if !tell(&hub, &mut last, Access::Opening).await {
                return;
            }
        }
        let own = tokio::select! {
            own = tailnet::own(&place.tailscale) => own,
            () = wait_moved(&mut news, &find, address) => continue,
        };
        let own = match own {
            Ok(own) => own,
            Err(not) => {
                if !tell(&hub, &mut last, blocked(&not.why)).await {
                    return;
                }
                sleep(not.again.min(refresh)).await;
                continue;
            }
        };
        let (listener, bound) = match listen(addr, interface) {
            Ok(opened) => opened,
            Err(why) => {
                if !tell(&hub, &mut last, blocked(&why)).await {
                    return;
                }
                wait_moved(&mut news, &find, address).await;
                continue;
            }
        };
        let url = format!("https://{}:{}", own.name, bound.port());
        if !tell(&hub, &mut last, Access::On { url }).await {
            return;
        }
        was_open = true;
        let door = Door::new(
            hub.clone(),
            build.clone(),
            bound,
            own.name.clone(),
            TlsAcceptor::from(own.tls.clone()),
            place.address.is_none(),
        );
        let mut guests = JoinSet::new();
        tokio::select! {
            () = door.open(&listener, &mut guests) => {}
            () = wait_moved(&mut news, &find, address) => {}
            () = changed(&place.tailscale, &own, refresh) => {}
        }
        guests.shutdown().await;
    }
}

async fn tell(hub: &Sender, last: &mut Option<Access>, access: Access) -> bool {
    if last.as_ref() == Some(&access) {
        return true;
    }
    *last = Some(access.clone());
    hub.send(Input::Phone(AtDoor::Access(access)).into())
        .await
        .is_ok()
}

async fn wait_moved(
    news: &mut Option<tailnet::News>,
    find: impl Fn() -> Option<(SocketAddr, u32)>,
    current: Option<(SocketAddr, u32)>,
) {
    let Some(news) = news else {
        return pending().await;
    };
    loop {
        news.next().await;
        if find() != current {
            return;
        }
    }
}

async fn changed(socket: &Path, current: &tailnet::Own, refresh: Duration) {
    loop {
        sleep(refresh).await;
        if let Ok(next) = tailnet::own(socket).await
            && next != *current
        {
            return;
        }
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
    use fake::{CertReply, Tailscale};
    use rustls_pki_types::ServerName;
    use std::process::Command;
    use std::sync::Arc;
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use tokio::time::timeout;
    use tokio_rustls::TlsConnector;

    const INSIDE: &str = "BATTLECRUISER_TEST_OWN_NETWORK";

    fn own_network(name: &str) -> bool {
        if std::env::var_os(INSIDE).is_some() {
            return true;
        }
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
            return false;
        }
        let mut inside = alone(&std::env::current_exe().unwrap());
        inside
            .args(["--exact", name, "--nocapture"])
            .env(INSIDE, "1");
        let out = inside.output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{out:?}");
        false
    }

    fn ip(what: &str) {
        let done = Command::new("ip").args(what.split(' ')).status();
        assert!(done.unwrap().success(), "{what}");
    }

    async fn next_access(heard: &mut mpsc::Receiver<Incoming>) -> Access {
        match timeout(Duration::from_secs(15), heard.recv()).await {
            Ok(Some(Incoming {
                input: Input::Phone(AtDoor::Access(access)),
                ..
            })) => access,
            _ => panic!("the door says nothing"),
        }
    }

    async fn wait_asked(asked: &std::sync::mpsc::Receiver<String>, wanted: &str) {
        timeout(Duration::from_secs(15), async {
            loop {
                match asked.try_recv() {
                    Ok(path) if path == wanted => return,
                    Ok(_) => {}
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        sleep(Duration::from_millis(5)).await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        panic!("stand-in closed");
                    }
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never asked for {wanted}"));
    }

    async fn tls_connect(address: &str, name: &str, cert_der: &[u8]) -> io::Result<()> {
        let stream = TcpStream::connect((address, PORT)).await?;
        let connector = TlsConnector::from(Arc::new(fake::client_config(cert_der)));
        let server = ServerName::try_from(name.to_owned()).unwrap();
        connector.connect(server, stream).await.map(|_| ())
    }

    /// In a network that only this test has.
    #[tokio::test]
    async fn the_door_follows_the_address() {
        if !own_network("phone::own_network::the_door_follows_the_address") {
            return;
        }
        let ts = Tailscale::start();
        let (hub, mut heard) = mpsc::channel(4);
        let place = Place {
            address: None,
            tailscale: ts.path().to_owned(),
        };
        let door = tokio::spawn(run_with(place, hub, "b1".into(), Duration::from_millis(80)));
        assert!(matches!(
            next_access(&mut heard).await,
            Access::Blocked { .. }
        ));
        ip("link set lo up");
        ip("link add tailscale0 type dummy");
        ip("link set tailscale0 up");
        for address in ["100.64.0.1", "100.64.0.2"] {
            ip(&format!("address add {address}/32 dev tailscale0"));
            let url = format!("https://localhost:{PORT}");
            while next_access(&mut heard).await != (Access::On { url: url.clone() }) {}
            tls_connect(address, "localhost", &fake::localhost().cert_der)
                .await
                .unwrap();
            if address == "100.64.0.1" {
                ip(&format!("address del {address}/32 dev tailscale0"));
                while !matches!(next_access(&mut heard).await, Access::Blocked { .. }) {}
            }
        }

        // A failing hourly look changes nothing.
        let (asked_tx, asked_rx) = std::sync::mpsc::channel();
        ts.set(|s| {
            s.cert = CertReply::Status(500, "temporary".into());
            s.asked = Some(asked_tx);
        });
        wait_asked(&asked_rx, "/localapi/v0/cert/localhost?type=pair").await;
        // The next look starts only after the failing one ended.
        wait_asked(&asked_rx, "/localapi/v0/status?peers=false").await;
        assert!(heard.try_recv().is_err());
        tls_connect("100.64.0.2", "localhost", &fake::localhost().cert_der)
            .await
            .unwrap();

        // A new name and certificate reopen the door, saying Opening first.
        let other = fake::make_pair("other.tail1234.ts.net");
        ts.set(|s| {
            s.asked = None;
            s.domains = Some(vec!["other.tail1234.ts.net".into()]);
            s.cert = CertReply::Pair(other.pem.clone());
        });
        assert_eq!(next_access(&mut heard).await, Access::Opening);
        let url = format!("https://other.tail1234.ts.net:{PORT}");
        assert_eq!(
            next_access(&mut heard).await,
            Access::On { url: url.clone() }
        );
        tls_connect("100.64.0.2", "other.tail1234.ts.net", &other.cert_der)
            .await
            .unwrap();

        // A renewed certificate for the same name also reopens the door.
        let renewed = fake::make_pair("other.tail1234.ts.net");
        ts.set(|s| s.cert = CertReply::Pair(renewed.pem.clone()));
        assert_eq!(next_access(&mut heard).await, Access::Opening);
        assert_eq!(next_access(&mut heard).await, Access::On { url });
        tls_connect("100.64.0.2", "other.tail1234.ts.net", &renewed.cert_der)
            .await
            .unwrap();
        assert!(
            tls_connect("100.64.0.2", "other.tail1234.ts.net", &other.cert_der)
                .await
                .is_err()
        );

        // News about the address interrupt a slow ask.
        let (asked_tx, asked_rx) = std::sync::mpsc::channel();
        ts.set(|s| {
            s.domains = Some(vec!["slow.tail1234.ts.net".into()]);
            s.cert_delay = Duration::from_secs(30);
            s.asked = Some(asked_tx);
        });
        ip("address add 100.64.0.3/32 dev tailscale0");
        ip("address del 100.64.0.2/32 dev tailscale0");
        while next_access(&mut heard).await != Access::Opening {}
        wait_asked(
            &asked_rx,
            "/localapi/v0/cert/slow.tail1234.ts.net?type=pair",
        )
        .await;
        ip("address del 100.64.0.3/32 dev tailscale0");
        assert!(matches!(
            next_access(&mut heard).await,
            Access::Blocked { .. }
        ));
        door.abort();
    }

    #[tokio::test]
    async fn a_failed_certificate_waits_even_if_the_address_moves() {
        if !own_network("phone::own_network::a_failed_certificate_waits_even_if_the_address_moves")
        {
            return;
        }
        ip("link set lo up");
        ip("link add tailscale0 type dummy");
        ip("link set tailscale0 up");
        ip("address add 100.64.0.1/32 dev tailscale0");
        let ts = Tailscale::start();
        let (asked_tx, asked_rx) = std::sync::mpsc::channel();
        ts.set(|s| {
            s.cert = CertReply::Status(500, "rate limited".into());
            s.asked = Some(asked_tx);
        });
        let (hub, mut heard) = mpsc::channel(4);
        let place = Place {
            address: None,
            tailscale: ts.path().to_owned(),
        };
        let door = tokio::spawn(run_with(place, hub, "b1".into(), REFRESH));
        let first = next_access(&mut heard).await;
        assert!(
            matches!(&first, Access::Blocked { why } if why.contains("rate limited")),
            "{first:?}"
        );
        wait_asked(&asked_rx, "/localapi/v0/cert/localhost?type=pair").await;

        ip("address del 100.64.0.1/32 dev tailscale0");
        sleep(Duration::from_millis(50)).await;
        ip("address add 100.64.0.1/32 dev tailscale0");
        sleep(Duration::from_millis(200)).await;
        assert!(asked_rx.try_recv().is_err(), "asked again after reconnect");
        assert!(heard.try_recv().is_err());
        door.abort();
    }

    #[tokio::test]
    async fn a_repeated_look_after_blocked_says_nothing_until_it_knows_more() {
        let ts = Tailscale::start();
        ts.set(|s| s.domains = None);
        let (hub, mut heard) = mpsc::channel(4);
        let place = Place {
            address: Some(([127, 0, 0, 1], 0).into()),
            tailscale: ts.path().to_owned(),
        };
        let door = tokio::spawn(run_with(place, hub, "b1".into(), Duration::from_millis(50)));
        let first = heard.recv().await.unwrap().input;
        assert!(matches!(
            first,
            Input::Phone(AtDoor::Access(Access::Blocked { .. }))
        ));
        sleep(Duration::from_millis(160)).await;
        assert!(heard.try_recv().is_err(), "no Opening while still blocked");
        ts.set(|s| s.domains = Some(vec!["localhost".into()]));
        let next = timeout(Duration::from_secs(5), heard.recv())
            .await
            .unwrap()
            .unwrap()
            .input;
        assert!(matches!(
            next,
            Input::Phone(AtDoor::Access(Access::On { .. }))
        ));
        door.abort();
    }
}
