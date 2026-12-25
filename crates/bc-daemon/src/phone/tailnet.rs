//! What Tailscale gave this machine. All of it comes from the kernel and from Tailscale's own socket.

use serde::Deserialize;
use std::ffi::{CStr, CString};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;
use tokio::sync::Mutex;
use tokio::time::timeout;

const NAME_LASTS: Duration = Duration::from_secs(10);

/// Tailscale's ranges: `100.64.0.0/10` and `fd7a:115c:a1e0::/48`.
pub fn contains(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => matches!(ip.octets(), [100, 64..128, ..]),
        IpAddr::V6(ip) => matches!(ip.segments(), [0xfd7a, 0x115c, 0xa1e0, ..]),
    }
}

/// With the number of its interface. `None` while Tailscale is not connected.
pub fn address() -> Option<(IpAddr, u32)> {
    let all = addresses().unwrap_or_default();
    let (name, ip) = pick(&all)?;
    let name = CString::new(name.as_str()).ok()?;
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    (index > 0).then_some((*ip, index))
}

/// Providers give customers addresses from the IPv4 range too, so that alone does not make an interface Tailscale's.
fn pick(all: &[(String, IpAddr)]) -> Option<&(String, IpAddr)> {
    let mut own = all.iter().filter(|(name, ip)| {
        let v6 = |(other, ip): &(String, IpAddr)| other == name && ip.is_ipv6() && contains(*ip);
        contains(*ip) && (name.starts_with("tailscale") || all.iter().any(v6))
    });
    let v4 = own.clone().find(|(_, ip)| ip.is_ipv4());
    v4.or_else(|| own.next())
}

/// Of every interface, with its name.
fn addresses() -> io::Result<Vec<(String, IpAddr)>> {
    let mut first = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found = vec![];
    let mut next = first;
    while let Some(entry) = unsafe { next.as_ref() } {
        next = entry.ifa_next;
        let Some(address) = (unsafe { entry.ifa_addr.as_ref() }) else {
            continue;
        };
        let ip = match i32::from(address.sa_family) {
            libc::AF_INET => {
                let v4 = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in>() };
                IpAddr::from(Ipv4Addr::from(u32::from_be(v4.sin_addr.s_addr)))
            }
            libc::AF_INET6 => {
                let v6 = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in6>() };
                IpAddr::from(Ipv6Addr::from(v6.sin6_addr.s6_addr))
            }
            _ => continue,
        };
        let name = unsafe { CStr::from_ptr(entry.ifa_name) };
        found.push((name.to_string_lossy().into_owned(), ip));
    }
    unsafe { libc::freeifaddrs(first) };
    Ok(found)
}

/// Says when an interface got an address or lost one.
pub struct News(AsyncFd<OwnedFd>);

impl News {
    pub fn new() -> io::Result<Self> {
        let kind = libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        let fd = unsafe { libc::socket(libc::AF_NETLINK, kind, libc::NETLINK_ROUTE) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut to: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        to.nl_family = libc::AF_NETLINK as u16;
        to.nl_groups = (libc::RTMGRP_IPV4_IFADDR | libc::RTMGRP_IPV6_IFADDR) as u32;
        let size = size_of_val(&to) as libc::socklen_t;
        if unsafe { libc::bind(fd.as_raw_fd(), (&raw const to).cast(), size) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(AsyncFd::new(fd)?))
    }

    /// All that came until now is one piece of news. What it says does not matter: `address` looks again.
    pub async fn next(&mut self) {
        let Ok(mut ready) = self.0.readable().await else {
            return std::future::pending().await;
        };
        let mut message = [0u8; 4096];
        loop {
            let read = ready.try_io(|fd| {
                let (to, size) = (message.as_mut_ptr().cast(), message.len());
                match unsafe { libc::recv(fd.as_raw_fd(), to, size, 0) } {
                    0.. => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                }
            });
            match read {
                Err(_) => return,
                // More news came than the kernel keeps.
                Ok(Err(error)) if error.raw_os_error() == Some(libc::ENOBUFS) => {}
                Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                Ok(Err(_)) => return std::future::pending().await,
                Ok(Ok(())) => {}
            }
        }
    }
}

/// The last answer of `name`. It can be another one at any time, and anybody in the tailnet can make the daemon ask.
#[derive(Clone, Default)]
pub struct Name(Arc<Mutex<Option<Asked>>>);

type Asked = (Instant, Option<String>);

impl Name {
    pub async fn get(
        &self,
        ask: impl Future<Output = Option<String>> + Send + 'static,
    ) -> Option<String> {
        let mut known = self.0.clone().lock_owned().await;
        if let Some((asked, name)) = &*known
            && asked.elapsed() < NAME_LASTS
        {
            return name.clone();
        }
        // Whoever wants to know may hang up. The answer is for the next one too.
        let asking = tokio::spawn(async move {
            let name = timeout(NAME_LASTS, ask).await.ok().flatten();
            *known = Some((Instant::now(), name.clone()));
            name
        });
        asking.await.ok()?
    }
}

/// Such as `desk.tail1234.ts.net`.
pub async fn name() -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Status {
        #[serde(rename = "Self")]
        own: Own,
    }
    #[derive(Deserialize)]
    struct Own {
        #[serde(rename = "DNSName")]
        name: String,
    }
    let mut socket = UnixStream::connect("/run/tailscale/tailscaled.sock")
        .await
        .ok()?;
    // In this version of HTTP an answer ends with its connection.
    let ask = "GET /localapi/v0/status?peers=false HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n";
    socket.write_all(ask.as_bytes()).await.ok()?;
    let mut answer = vec![];
    socket
        .take(256 * 1024)
        .read_to_end(&mut answer)
        .await
        .ok()?;
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut head = httparse::Response::new(&mut headers);
    let httparse::Status::Complete(length) = head.parse(&answer).ok()? else {
        return None;
    };
    let status: Status = serde_json::from_slice(answer.get(length..)?).ok()?;
    let name = status.own.name.trim_end_matches('.').to_ascii_lowercase();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use tokio::sync::watch;

    #[test]
    fn only_the_interface_of_tailscale_counts() {
        let find = |all: &[(&str, &str)]| {
            let all: Vec<_> = all
                .iter()
                .map(|(name, ip)| (name.to_string(), ip.parse().unwrap()))
                .collect();
            pick(&all).map(|(_, ip)| ip.to_string())
        };
        let local = [
            ("lo", "127.0.0.1"),
            ("lan0", "192.168.1.2"),
            ("lan0", "fe80::1"),
            ("wan0", "100.70.0.1"),
            ("vpn0", "fd00::1"),
        ];
        let with = |more: &[(&str, &str)]| find(&[&local, more].concat());
        assert_eq!(with(&[]), None);
        assert_eq!(with(&[("tailscale0", "fe80::2")]), None);
        assert_eq!(
            with(&[("tailscale0", "100.64.0.1")]).as_deref(),
            Some("100.64.0.1")
        );
        let v6 = "fd7a:115c:a1e0::5";
        assert_eq!(with(&[("ts0", v6)]).as_deref(), Some(v6));
        assert_eq!(
            with(&[("ts0", v6), ("ts0", "100.127.255.254")]).as_deref(),
            Some("100.127.255.254")
        );
        assert_eq!(with(&[("tailscale0", "100.128.0.1")]), None);
        assert_eq!(with(&[("tailscale0", "100.63.0.1")]), None);
    }

    #[tokio::test]
    async fn the_name_is_asked_for_once_in_a_while() {
        let name = Name::default();
        let asked = Arc::new(AtomicUsize::new(0));
        let (answers, waits) = watch::channel(false);
        let get = || {
            let (asked, mut waits) = (asked.clone(), waits.clone());
            name.get(async move {
                asked.fetch_add(1, Relaxed);
                waits.wait_for(|answers| *answers).await.ok()?;
                Some("desk.tail1234.ts.net".into())
            })
        };
        for _ in 0..100 {
            let hangs_up = timeout(Duration::from_millis(1), get());
            assert!(hangs_up.await.is_err());
        }
        answers.send(true).unwrap();
        for _ in 0..1000 {
            assert_eq!(get().await.as_deref(), Some("desk.tail1234.ts.net"));
        }
        assert_eq!(asked.load(Relaxed), 1);
        if let Some((at, _)) = &mut *name.0.lock().await {
            *at = at.checked_sub(NAME_LASTS).unwrap();
        }
        let other = name.get(async { Some("other.tail1234.ts.net".into()) });
        assert_eq!(other.await.as_deref(), Some("other.tail1234.ts.net"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_tailscale_that_does_not_answer_holds_nobody_up_for_ever() {
        let name = Name::default();
        let found = timeout(NAME_LASTS * 2, name.get(std::future::pending()));
        assert_eq!(found.await, Ok(None));
    }

    #[test]
    fn this_machine_has_a_loopback_address() {
        let all = addresses().unwrap();
        assert!(
            all.contains(&("lo".into(), Ipv4Addr::LOCALHOST.into())),
            "{all:?}"
        );
    }
}
