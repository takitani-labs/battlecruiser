//! Whoever wastes time or room, on purpose or asleep.

use super::access::{DONE, open};
use super::*;
#[cfg(target_os = "linux")]
use std::os::fd::FromRawFd;

/// From 127.0.0.2, which is another machine as far as the daemon can tell. A Mac does not have that address.
#[cfg(target_os = "linux")]
pub fn from_elsewhere(to: SocketAddr) -> TcpStream {
    let address = |ip: [u8; 4], port: u16| libc::sockaddr_in {
        sin_family: libc::AF_INET as u16,
        sin_port: port.to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes(ip),
        },
        sin_zero: [0; 8],
    };
    let size = size_of::<libc::sockaddr_in>() as u32;
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        assert!(fd >= 0);
        let stream = TcpStream::from_raw_fd(fd);
        let own = address([127, 0, 0, 2], 0);
        assert_eq!(libc::bind(fd, (&raw const own).cast(), size), 0);
        let to = address([127, 0, 0, 1], to.port());
        assert_eq!(libc::connect(fd, (&raw const to).cast(), size), 0);
        stream
    }
}

#[cfg(target_os = "linux")]
#[test]
fn strangers_who_waste_time_do_not_keep_a_phone_out() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let (own, host, address) = (site.origin(), site.host(), site.address);
    let start = Instant::now();
    let mut phone = site.talk(&pass);
    let mut silent = from_elsewhere(address);
    let mut half_hello = from_elsewhere(address);
    half_hello
        .write_all(&[0x16, 0x03, 0x01, 0x00, 0x50, 0x01, 0x00])
        .unwrap();
    let mut slow = site.tls_over(from_elsewhere(address));
    slow.write_all(b"GET / HTTP/1.1\r\nHost: ").unwrap();
    slow.flush().unwrap();
    let mut body = site.tls_over(from_elsewhere(address));
    let head = format!(
        "POST /pair HTTP/1.1\r\nHost: {host}\r\nOrigin: {own}\r\nContent-Length: 9\r\n\r\n2"
    );
    body.write_all(head.as_bytes()).unwrap();
    body.flush().unwrap();
    // Of a phone that is paired, and begins to ask for something else.
    let mut half = site.stream();
    let cookie = &pass.cookie;
    let request = format!("GET / HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\n\r\n");
    half.write_all(request.as_bytes()).unwrap();
    half.flush().unwrap();
    one_answer(&mut half);
    half.write_all(b"GET / HTTP/1.1\r\nHost: ").unwrap();
    half.flush().unwrap();
    let head = [("Origin", own.as_str()), ("Cookie", pass.cookie.as_str())];
    let mut mute = site.try_talk(&head).unwrap();

    let crowd: Vec<_> = (0..100).map(|_| site.raw()).collect();
    // Those above the limit are gone at once. The daemon said nothing to any of them.
    for stream in &crowd {
        stream.set_nonblocking(true).unwrap();
    }
    let turned_away = until(WAIT, || {
        let gone = crowd.iter().filter(|stream| {
            let mut stream: &TcpStream = stream;
            match stream.read(&mut [0]) {
                Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
                Ok(0) => true,
                Ok(_) => panic!("it spoke first"),
            }
        });
        Some(gone.count()).filter(|gone| *gone >= 84)
    });
    assert!((84..=85).contains(&turned_away), "{turned_away}");
    assert!(start.elapsed() < Duration::from_secs(9), "too slow to tell");
    let still_open = |name: &str, stream: &mut dyn Stream| {
        stream.nonblocking(true).unwrap();
        let got = stream.read_part(&mut [0]);
        stream.nonblocking(false).unwrap();
        assert!(
            got.as_ref()
                .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock),
            "{name} closed early: {got:?}"
        );
    };
    still_open("silent", &mut silent);
    still_open("half_hello", &mut half_hello);
    still_open("slow", &mut slow);
    still_open("body", &mut body);
    still_open("half", &mut half);

    assert!(matches!(phone.call(Call::Watch), Reply::Shell(_)));
    let mut other = site.tls_over(from_elsewhere(address));
    let cookie = &pass.cookie;
    let request =
        format!("GET / HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n");
    other.write_all(request.as_bytes()).unwrap();
    other.flush().unwrap();
    let mut answer = String::new();
    other.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

    let check = |name: &str, stream: &mut dyn Read| {
        let ended = stream.read_to_end(&mut vec![]);
        let open = ended.is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock);
        let time = start.elapsed().as_secs_f32();
        assert!(!open && time > 9.5, "{name} {time}");
    };
    silent.set_read_timeout(Some(WAIT)).unwrap();
    half_hello.set_read_timeout(Some(WAIT)).unwrap();
    check("silent", &mut silent);
    check("half_hello", &mut half_hello);
    check("slow", &mut slow);
    check("body", &mut body);
    check("half", &mut half);
    mute.is_closed();
    assert!(matches!(phone.call(Call::Watch), Reply::Shell(_)));
    home.stop(true);
}

#[test]
fn who_shows_only_the_cookie_is_a_stranger() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let own = site.origin();
    let head = [("Origin", own.as_str()), ("Cookie", pass.cookie.as_str())];
    let start = Instant::now();
    let mut silent: Vec<_> = (0..16).map(|_| site.try_talk(&head).unwrap()).collect();
    let one_more = site.try_talk(&head).is_ok();
    assert!(start.elapsed() < Duration::from_secs(9), "too slow to tell");
    assert!(!one_more, "they keep every place of this address");
    let hello = site.words(PROTO, Some(&pass.secret));
    let mut phone = silent.pop().unwrap();
    phone.socket.send(Message::text(&hello)).unwrap();
    assert!(matches!(phone.message(), ServerMsg::Welcome { .. }));
    let mut other = until(WAIT, || site.try_talk(&head).ok());
    // Spaces around it do not change what it says.
    let long = hello + &" ".repeat(4096);
    let _ = other.socket.send(Message::text(long));
    assert_eq!(other.next(), None);
    assert!(matches!(phone.call(Call::Watch), Reply::Shell(_)));
    home.stop(true);
}

#[test]
fn what_is_too_large_ends_the_connection() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let long = format!("Cookie: {}\r\n", "x".repeat(100_000));
    assert_eq!(site.ask("GET /", &long, "").status, 431);
    let many = "X-A: b\r\n".repeat(200);
    assert_eq!(site.ask("GET /", &many, "").status, 431);
    let known = format!("Origin: {}\r\n", site.origin());
    assert_eq!(
        site.ask("POST /pair", &known, &"2".repeat(1024 * 1024))
            .status,
        413
    );

    // The longest message with the longest draft fits.
    let text = "\n".repeat(1024 * 1024);
    let mut phone = site.talk(&pass);
    let save = |was: &str, text: &str| Call::SaveDraft {
        place: Place::Thread(T),
        was: was.into(),
        prompt: text.into(),
    };
    assert_eq!(phone.call(save("", &text)), Reply::Done);
    assert_eq!(phone.call(save(&text, "")), Reply::Done);
    // Spaces around it do not change what it says.
    let watch = |size: usize| {
        let mut line = String::from_utf8(encode(&ClientMsg::Call {
            id: 77,
            call: Call::Watch,
        }))
        .unwrap();
        line.extend(std::iter::repeat_n(' ', size - line.len()));
        Message::text(line)
    };
    let most = 8 * 1024 * 1024;
    phone.socket.send(watch(most)).unwrap();
    assert!(matches!(
        phone.message(),
        ServerMsg::Reply {
            id: 77,
            result: Ok(_)
        }
    ));
    let _ = phone.socket.send(watch(most + 1));
    phone.is_closed();
    let mut phone = site.talk(&pass);
    phone.socket.send(Message::binary(vec![1, 2, 3])).unwrap();
    phone.is_closed();
    let mut phone = site.talk(&pass);
    let deep = format!("{{\"call\":{}", "[".repeat(1_000_000));
    phone.socket.send(Message::text(deep)).unwrap();
    phone.is_closed();
    assert!(matches!(
        site.talk(&pass).call(Call::Watch),
        Reply::Shell(_)
    ));
    home.stop(true);
}

#[test]
fn a_stranger_asks_once_per_connection() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let host = site.host();
    let get = |path: &str, head: &str| format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{head}\r\n");
    let answers = |requests: [&str; 2]| {
        let mut stream = site.stream();
        let _ = stream.write_all(requests.concat().as_bytes());
        let _ = stream.flush();
        let mut said = vec![];
        // What was not read may reset the connection.
        let _ = stream.read_to_end(&mut said);
        String::from_utf8_lossy(&said).matches("HTTP/1.1 ").count()
    };
    let right = code(&mut window);
    let origin = format!("Origin: {}\r\nContent-Length: 9\r\n", site.origin());
    let pair = get("/pair", &origin).replace("GET", "POST");
    let (guess, right) = (format!("{pair}2222-2222"), pair + &right);
    for first in [
        &get("/", ""),
        &get(&site.file("pair.js"), ""),
        &get("/none", ""),
        &get("/", "").replace(&host, "example.org"),
        &guess,
        &right,
    ] {
        assert_eq!(answers([first, &get("/", "")]), 1, "{first}");
    }
    assert_eq!(phones(&mut window, |_| true).paired.len(), 2);
    let own = format!("Cookie: {}\r\n", pass.cookie);
    let last = get("/", &format!("{own}Connection: close\r\n"));
    assert_eq!(answers([&get("/", &own), &last]), 2, "a phone goes on");
    assert_eq!(answers([&get("/none", &own), &last]), 1);
    home.stop(true);
}

#[test]
fn a_phone_that_does_not_read_is_dropped_and_delays_nobody() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let rename = |title: &str| Call::Rename {
        thread: T,
        title: title.into(),
    };
    window.call(rename(&"a".repeat(1024 * 1024)));
    let mut asleep = site.talk(&pass);
    let mut awake = site.talk(&pass);
    awake.call(Call::Watch);
    // Every answer holds the title.
    for id in 1..=80 {
        let call = Call::Watch;
        let line = String::from_utf8(encode(&ClientMsg::Call { id, call })).unwrap();
        let _ = asleep.socket.send(Message::text(line));
        let place = Place::Thread(T);
        assert_eq!(
            awake.call(Call::Draft { place }),
            Reply::Draft(Draft::default())
        );
    }
    window.call(rename("b"));
    assert!(matches!(awake.message(), ServerMsg::Thread(t) if t.title == "b"));
    asleep.is_closed();
    let known = phones(&mut window, |_| true);
    assert!(known.paired[0].here, "the other one is still there");
    home.stop(true);
}
