//! Whoever wastes time or room, on purpose or asleep.

use super::access::{DONE, open};
use super::*;
use std::os::fd::FromRawFd;

/// From 127.0.0.2, which is another machine as far as the daemon can tell.
fn from_elsewhere(to: SocketAddr) -> TcpStream {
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

#[test]
fn strangers_who_waste_time_do_not_keep_a_phone_out() {
    let (mut home, mut window, site) = open(DONE);
    let cookie = site.pair(&mut window);
    let (own, address) = (site.origin(), site.address);
    let start = Instant::now();
    let mut phone = site.talk(&cookie);
    let mut silent = from_elsewhere(address);
    let mut slow = from_elsewhere(address);
    slow.write_all(b"GET / HTTP/1.1\r\nHost: ").unwrap();
    let mut body = from_elsewhere(address);
    let head = format!(
        "POST /pair HTTP/1.1\r\nHost: {address}\r\nOrigin: {own}\r\nContent-Length: 9\r\n\r\n2"
    );
    body.write_all(head.as_bytes()).unwrap();
    let head = [("Origin", own.as_str()), ("Cookie", cookie.as_str())];
    let mut mute = site.try_talk(&head).unwrap();

    let crowd: Vec<_> = (0..100).map(|_| site.stream()).collect();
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

    assert!(matches!(phone.call(Call::Watch), Reply::Shell(_)));
    let mut other = from_elsewhere(address);
    let request = format!(
        "GET / HTTP/1.1\r\nHost: {address}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"
    );
    other.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    other.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

    for (name, stream) in [
        ("silent", &mut silent),
        ("slow", &mut slow),
        ("body", &mut body),
    ] {
        stream.set_read_timeout(Some(WAIT)).unwrap();
        let ended = stream.read_to_end(&mut vec![]);
        let open = ended.is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock);
        let time = start.elapsed().as_secs_f32();
        assert!(!open && time > 9.5, "{name} {time}");
    }
    mute.is_closed();
    assert!(matches!(phone.call(Call::Watch), Reply::Shell(_)));
    home.stop(true);
}

#[test]
fn what_is_too_large_ends_the_connection() {
    let (mut home, mut window, site) = open(DONE);
    let cookie = site.pair(&mut window);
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
    let mut phone = site.talk(&cookie);
    let save = |was: &str, text: &str| Call::SaveDraft {
        place: Place::Thread(T),
        was: was.into(),
        prompt: text.into(),
    };
    assert_eq!(phone.call(save("", &text)), Reply::Done);
    assert_eq!(phone.call(save(&text, "")), Reply::Done);
    let line = "x".repeat(8 * 1024 * 1024 + 1);
    let _ = phone.socket.send(Message::text(line));
    phone.is_closed();
    let mut phone = site.talk(&cookie);
    phone.socket.send(Message::binary(vec![1, 2, 3])).unwrap();
    phone.is_closed();
    let mut phone = site.talk(&cookie);
    let deep = format!("{{\"call\":{}", "[".repeat(1_000_000));
    phone.socket.send(Message::text(deep)).unwrap();
    phone.is_closed();
    assert!(matches!(
        site.talk(&cookie).call(Call::Watch),
        Reply::Shell(_)
    ));
    home.stop(true);
}

#[test]
fn a_phone_that_does_not_read_is_dropped_and_delays_nobody() {
    let (mut home, mut window, site) = open(DONE);
    let cookie = site.pair(&mut window);
    let rename = |title: &str| Call::Rename {
        thread: T,
        title: title.into(),
    };
    window.call(rename(&"a".repeat(1024 * 1024)));
    let mut asleep = site.talk(&cookie);
    let mut awake = site.talk(&cookie);
    awake.call(Call::Watch);
    // Every answer holds the title.
    for id in 1..=80 {
        let call = Call::Watch;
        let line = String::from_utf8(encode(&ClientMsg::Call { id, call })).unwrap();
        let _ = asleep.socket.send(Message::text(line));
        let place = Place::Thread(T);
        assert_eq!(
            awake.call(Call::Draft { place }),
            Reply::Draft(Prompt::default())
        );
    }
    window.call(rename("b"));
    assert!(matches!(awake.message(), ServerMsg::Thread(t) if t.title == "b"));
    asleep.is_closed();
    let known = phones(&mut window, |_| true);
    assert!(known.paired[0].here, "the other one is still there");
    home.stop(true);
}
