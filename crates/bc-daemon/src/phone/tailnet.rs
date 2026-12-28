//! What Tailscale gave this machine. All of it comes from the kernel and from Tailscale's own socket.

use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use serde::Deserialize;
use std::ffi::{CStr, CString};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::UnixStream;
use tokio::time::timeout;

pub const SOCKET: &str = "/run/tailscale/tailscaled.sock";

const STATUS_WAIT: Duration = Duration::from_secs(10);
const CERT_WAIT: Duration = Duration::from_secs(120);
const SHORT: Duration = Duration::from_secs(15);
const LONG: Duration = Duration::from_secs(15 * 60);
const MAX_ANSWER: usize = 256 * 1024;

/// Who this machine is in the tailnet, and what proves it.
pub struct Own {
    /// Such as `desk.tail1234.ts.net`.
    pub name: String,
    /// The private key and the certificates, as PEM. It is never written down.
    pub pem: Vec<u8>,
    pub tls: Arc<ServerConfig>,
}

impl PartialEq for Own {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.pem == other.pem
    }
}

/// Why Tailscale could not say who this machine is, and when to ask again.
#[derive(Debug, PartialEq)]
pub struct Not {
    pub why: String,
    pub again: Duration,
}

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

/// Asks Tailscale for this machine's name and HTTPS certificate.
pub async fn own(socket: &Path) -> Result<Own, Not> {
    own_with(socket, STATUS_WAIT, CERT_WAIT).await
}

async fn own_with(socket: &Path, status_wait: Duration, cert_wait: Duration) -> Result<Own, Not> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Status {
        backend_state: Option<String>,
        cert_domains: Option<Vec<String>>,
    }
    let no_answer = || Not {
        why: "Tailscale does not answer yet. This goes on by itself.".into(),
        again: SHORT,
    };
    let (code, body) = ask(socket, "/localapi/v0/status?peers=false", status_wait)
        .await
        .map_err(|_| no_answer())?;
    if code != 200 {
        return Err(no_answer());
    }
    let status: Status = serde_json::from_slice(&body).map_err(|_| no_answer())?;
    if status.backend_state.as_deref() != Some("Running") {
        return Err(no_answer());
    }
    let domains = status.cert_domains.unwrap_or_default();
    let Some(domain) = domains.first() else {
        return Err(Not {
            why:
                "The phone needs HTTPS, and it is off in your tailnet. Turn on HTTPS certificates \
                  on the DNS page of Tailscale's admin console. This then goes on by itself."
                    .into(),
            again: SHORT,
        });
    };
    let name = domain.to_ascii_lowercase();
    if !valid_name(&name) {
        return Err(no_answer());
    }
    let path = format!("/localapi/v0/cert/{name}?type=pair");
    let (code, pem) = ask(socket, &path, cert_wait)
        .await
        .map_err(|why| cert_failed(&why))?;
    if code == 403 {
        return Err(Not {
            why: "Tailscale gives the certificate only to its operator. Run \
                  \"sudo tailscale set --operator=$USER\" in a terminal, then try again."
                .into(),
            again: LONG,
        });
    }
    if code != 200 {
        let said = String::from_utf8_lossy(&pem);
        let said = first_line(&said);
        let said = if said.is_empty() {
            format!("HTTP {code}")
        } else {
            said
        };
        return Err(cert_failed(&said));
    }
    let tls = tls(&pem).map_err(|why| cert_failed(&why))?;
    Ok(Own { name, pem, tls })
}

/// TLS 1.3 only, ALPN `http/1.1`, no early data, with the `ring` provider given explicitly.
pub fn tls(pem: &[u8]) -> Result<Arc<ServerConfig>, String> {
    let key = PrivateKeyDer::from_pem_slice(pem).map_err(|e| e.to_string())?;
    let certs = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if certs.is_empty() {
        return Err("no certificate".into());
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| e.to_string())?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.max_early_data_size = 0;
    Ok(Arc::new(config))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
}

fn first_line(text: &str) -> String {
    text.trim_start()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(200)
        .collect()
}

fn cert_failed(said: &str) -> Not {
    let said = first_line(said);
    Not {
        why: format!("Tailscale has no certificate for this computer: {said}. Try again later."),
        again: LONG,
    }
}

async fn ask(socket: &Path, path: &str, limit: Duration) -> Result<(u16, Vec<u8>), String> {
    let work = async {
        let mut stream = UnixStream::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        // In this version of HTTP an answer ends with its connection.
        let request = format!("GET {path} HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n");
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut answer = vec![];
        stream
            .take((MAX_ANSWER + 1) as u64)
            .read_to_end(&mut answer)
            .await
            .map_err(|e| e.to_string())?;
        if answer.len() > MAX_ANSWER {
            return Err("the answer is too large".into());
        }
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut head = httparse::Response::new(&mut headers);
        let httparse::Status::Complete(length) = head.parse(&answer).map_err(|e| e.to_string())?
        else {
            return Err("incomplete response".into());
        };
        let code = head.code.ok_or_else(|| "missing status".to_owned())?;
        let body = answer
            .get(length..)
            .ok_or_else(|| "missing body".to_owned())?;
        Ok((code, body.to_vec()))
    };
    timeout(limit, work)
        .await
        .map_err(|_| "timed out".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phone::fake::{self, CertReply, Tailscale};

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

    #[tokio::test]
    async fn own_returns_name_and_sec1_pair() {
        let ts = Tailscale::start();
        assert!(ts.key_pem().starts_with("-----BEGIN EC PRIVATE KEY-----"));
        assert!(matches!(
            PrivateKeyDer::from_pem_slice(ts.key_pem().as_bytes()),
            Ok(PrivateKeyDer::Sec1(_))
        ));
        let got = own(ts.path()).await.unwrap();
        assert_eq!(got.name, "localhost");
        assert_eq!(got.pem, fake::localhost().pem);
    }

    #[tokio::test]
    async fn own_reports_every_failure_case() {
        let missing = Path::new("/tmp/battlecruiser-no-such-tailscaled.sock");
        let not = own(missing).await.err().unwrap();
        assert_eq!(
            not,
            Not {
                why: "Tailscale does not answer yet. This goes on by itself.".into(),
                again: SHORT,
            }
        );

        let ts = Tailscale::start();
        ts.set(|s| s.status_raw = Some(b"not http at all".to_vec()));
        assert_eq!(own(ts.path()).await.err().unwrap(), not);

        ts.set(|s| {
            let mut big = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
            big.resize(MAX_ANSWER + 10, b' ');
            s.status_raw = Some(big);
        });
        assert_eq!(own(ts.path()).await.err().unwrap(), not);

        ts.set(|s| {
            s.status_raw = None;
            s.backend_state = "Stopped".into();
        });
        assert_eq!(own(ts.path()).await.err().unwrap(), not);

        for domains in [None, Some(vec![])] {
            ts.set(|s| {
                s.backend_state = "Running".into();
                s.domains = domains;
            });
            assert_eq!(
                own(ts.path()).await.err().unwrap(),
                Not {
                    why: "The phone needs HTTPS, and it is off in your tailnet. Turn on HTTPS \
                          certificates on the DNS page of Tailscale's admin console. This then \
                          goes on by itself."
                        .into(),
                    again: SHORT,
                }
            );
        }

        let (tx, rx) = std::sync::mpsc::channel();
        ts.set(|s| {
            s.domains = Some(vec!["desk/evil.ts.net".into()]);
            s.asked = Some(tx);
        });
        assert_eq!(own(ts.path()).await.err().unwrap(), not);
        assert_eq!(rx.recv().unwrap(), "/localapi/v0/status?peers=false");
        assert!(rx.try_recv().is_err(), "never asks for a bad name");

        ts.set(|s| {
            s.asked = None;
            s.domains = Some(vec!["localhost".into()]);
            s.cert = CertReply::Status(403, "cert access denied\n".into());
        });
        assert_eq!(
            own(ts.path()).await.err().unwrap(),
            Not {
                why: "Tailscale gives the certificate only to its operator. Run \
                      \"sudo tailscale set --operator=$USER\" in a terminal, then try again."
                    .into(),
                again: LONG,
            }
        );

        let long_line = format!("{}\nsecond line ignored", "x".repeat(250));
        ts.set(|s| s.cert = CertReply::Status(500, long_line));
        let err = own(ts.path()).await.err().unwrap();
        assert_eq!(
            err,
            Not {
                why: format!(
                    "Tailscale has no certificate for this computer: {}. Try again later.",
                    "x".repeat(200)
                ),
                again: LONG,
            }
        );

        ts.set(|s| {
            let mut big = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
            big.resize(MAX_ANSWER + 10, b'a');
            s.cert = CertReply::Raw(big);
        });
        let err = own(ts.path()).await.err().unwrap();
        assert_eq!(err.again, LONG);
        assert!(err.why.starts_with("Tailscale has no certificate"));

        // A certificate whose key does not fit.
        let one = fake::make_pair("localhost");
        let two = fake::make_pair("localhost");
        let mut mismatch = one.key_pem.into_bytes();
        mismatch.extend_from_slice(two.cert_pem.as_bytes());
        ts.set(|s| s.cert = CertReply::Pair(mismatch));
        let err = own(ts.path()).await.err().unwrap();
        assert_eq!(err.again, LONG);
        assert!(
            err.why
                .starts_with("Tailscale has no certificate for this computer: ")
                && err.why.ends_with(". Try again later."),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn own_times_out_for_status_and_certificate() {
        let ts = Tailscale::start();
        let brief = Duration::from_millis(50);
        ts.set(|s| s.status_delay = Duration::from_secs(5));
        let err = own_with(ts.path(), brief, brief).await.err().unwrap();
        assert_eq!(err.again, SHORT);

        ts.set(|s| {
            s.status_delay = Duration::ZERO;
            s.cert_delay = Duration::from_secs(5);
        });
        let err = own_with(ts.path(), Duration::from_secs(5), brief)
            .await
            .err()
            .unwrap();
        assert_eq!(err.again, LONG);
        assert!(err.why.contains("timed out"), "{err:?}");
    }
}
