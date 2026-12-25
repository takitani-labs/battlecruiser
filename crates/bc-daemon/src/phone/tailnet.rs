//! What Tailscale gave this machine. All of it comes from the kernel and from Tailscale's own socket.

use http_body_util::{BodyExt as _, Empty, Limited};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::header::HOST;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use std::ffi::{CStr, CString};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use tokio::io::unix::AsyncFd;
use tokio::net::UnixStream;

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

/// Such as `desk.tail1234.ts.net`. Asked each time, because it can be changed at any time.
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
    let socket = UnixStream::connect("/run/tailscale/tailscaled.sock").await;
    let (mut tailscale, connection) = http1::handshake(TokioIo::new(socket.ok()?)).await.ok()?;
    let ask = async {
        let request = Request::builder()
            .method(Method::GET)
            .uri("/localapi/v0/status?peers=false")
            .header(HOST, "local-tailscaled.sock")
            .body(Empty::<Bytes>::new());
        let answer = tailscale.send_request(request.ok()?).await.ok()?;
        let body = Limited::new(answer.into_body(), 256 * 1024).collect().await;
        let status: Status = serde_json::from_slice(&body.ok()?.to_bytes()).ok()?;
        let name = status.own.name.trim_end_matches('.').to_ascii_lowercase();
        (!name.is_empty()).then_some(name)
    };
    tokio::select! {
        name = ask => name,
        _ = connection => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn this_machine_has_a_loopback_address() {
        let all = addresses().unwrap();
        assert!(
            all.contains(&("lo".into(), Ipv4Addr::LOCALHOST.into())),
            "{all:?}"
        );
    }
}
