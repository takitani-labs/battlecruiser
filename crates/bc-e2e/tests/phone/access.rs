use super::*;
use std::collections::BTreeSet;
use std::os::fd::FromRawFd;

const DONE: &str = "in m1\nout begin\nout read\nout done\neof";

/// A daemon with one finished thread, switched on.
fn open(script: &str) -> (Home, Window, Site) {
    let mut home = Home::new(script);
    let mut window = home.start();
    window.start(&home);
    window.ended();
    let site = Site::open(&mut window);
    (home, window, site)
}

fn paired(window: &mut Window) -> Vec<bc_proto::Phone> {
    phones(window, |_| true).paired
}

#[test]
fn a_stranger_gets_the_pairing_page_and_nothing_else() {
    let (mut home, mut window, site) = open(DONE);
    let paths = |cookie: &str| {
        let own = site.file("app.js");
        let paths = [
            "/",
            "/?x=1",
            "/talk",
            "/app.html",
            own.as_str(),
            "/state.db",
            "/../state/state.db",
            "/%2e%2e/state.db",
            "//",
            "/none",
        ];
        paths.map(|path| site.get(path, cookie))
    };
    let token = |token: &str| format!("battlecruiser-{}={token}", site.address.port());
    for cookie in ["", &token(""), &token(&"0".repeat(64)), "battlecruiser=x"] {
        for (i, page) in paths(cookie).iter().enumerate() {
            assert_eq!((i, page.status), (i, if i == 2 { 403 } else { 401 }));
            assert_eq!(page.body.contains("<form"), i < 2);
            assert!(page.header("set-cookie").is_none());
            assert_eq!(page.header("cache-control"), Some("no-store"));
        }
    }
    let known = format!("Origin: {}\r\n", site.origin());
    assert_eq!(site.ask("GET /talk", &known, "").status, 401);
    for (name, status) in [("style.css", 200), ("pair.js", 200), ("../app.js", 401)] {
        assert_eq!(site.get(&site.file(name), "").status, status, "{name}");
    }
    assert_eq!(site.get("/0-0/pair.js", "").status, 401);
    for method in [
        "POST", "PUT", "DELETE", "OPTIONS", "CONNECT", "PATCH", "HEAD",
    ] {
        let page = site.ask(&format!("{method} /"), &known, "");
        assert_eq!(page.status, 405, "{method}");
    }
    assert_eq!(site.get("/pair", "").status, 403);
    assert_eq!(site.ask("GET /pair", &known, "").status, 405);

    let cookie = site.pair(&mut window);
    let inside = paths(&cookie).map(|page| page.status);
    assert_eq!(inside, [200, 200, 403, 404, 200, 404, 404, 404, 404, 404]);
    for page in [
        site.get("/", &cookie),
        site.get("/", ""),
        site.get("/none", ""),
    ] {
        for (name, value) in [
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
            ("cross-origin-resource-policy", "same-origin"),
            ("cache-control", "no-store"),
        ] {
            assert_eq!(page.header(name), Some(value));
        }
        let policy = page.header("content-security-policy").unwrap();
        assert!(policy.starts_with("default-src 'none'; script-src 'self'; "));
        assert!(policy.contains(&format!("connect-src 'self' ws://{};", site.address)));
        let rest = policy.replace("img-src data:;", "");
        assert!(!policy.contains("unsafe") && !rest.contains("data:"));
    }
    home.stop(true);
}

#[test]
fn a_code_lets_one_phone_in() {
    let (mut home, mut window, site) = open(DONE);
    assert_eq!(site.try_code("2222-2222").status, 410);
    let first = code(&mut window);
    let second = code(&mut window);
    assert_eq!(site.try_code(&first).status, 403, "only the newest works");
    let typed = format!(" {} \n", second.to_lowercase().replace('-', " "));
    let page = site.try_code(&typed);
    assert_eq!(page.status, 200);
    let cookie = page.header("set-cookie").unwrap();
    for part in ["HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=34560000"] {
        assert!(cookie.split("; ").any(|p| p == part), "{part}");
    }
    let (_, token) = page
        .cookie()
        .split_once('=')
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .unwrap();
    assert_eq!(token.len(), 64);
    assert_eq!(site.try_code(&second).status, 410, "a code works once");
    assert_eq!(paired(&mut window).len(), 1);
    assert_eq!(phones(&mut window, |_| true).code, None);

    let right = code(&mut window);
    for wrong in ["", "2222-2222", "ü", "' OR 1=1", &right[..8]] {
        assert_eq!(site.try_code(wrong).status, 403, "{wrong}");
    }
    assert_eq!(site.try_code(&right).status, 410, "guessed too often");
    assert_eq!(site.try_code(&"2".repeat(65)).status, 413);
    assert_eq!(paired(&mut window).len(), 1);
    home.stop(true);
}

#[test]
fn only_its_own_address_and_its_own_page_count() {
    let (mut home, mut window, site) = open(DONE);
    let cookie = site.pair(&mut window);
    let (own, port) = (site.origin(), site.address.port());
    for host in [
        "Host: example.org\r\n".into(),
        format!("Host: example.org:{port}\r\n"),
        format!("Host: localhost:{port}\r\n"),
        format!("Host: 127.0.0.2:{port}\r\n"),
        "Host: 127.0.0.1\r\n".into(),
        format!("Host: 127.0.0.1:{port}\r\nHost: example.org\r\n"),
        "X-Forwarded-Host:\r\nX-Host:\r\nHost:\r\n".into(),
    ] {
        let page = site.ask("GET /", &format!("{host}Cookie: {cookie}\r\n"), "");
        assert_eq!(page.status, 421, "{host}");
        assert!(!page.body.contains('<'));
    }
    let code = code(&mut window);
    let sibling = format!("http://127.0.0.1:{}", port ^ 1);
    let secure = format!("https://127.0.0.1:{port}");
    let near = format!("{own}.example.org");
    for origin in ["http://example.org", "null", "", &sibling, &secure, &near] {
        let head = [("Origin", origin), ("Cookie", cookie.as_str())];
        assert_eq!(site.try_talk(&head).err(), Some(Some(403)), "{origin}");
        let page = site.ask("POST /pair", &format!("Origin: {origin}\r\n"), &code);
        assert_eq!(page.status, 403, "{origin}");
    }
    assert_eq!(site.try_talk(&[("Cookie", &cookie)]).err(), Some(Some(403)));
    assert_eq!(site.ask("POST /pair", "", &code).status, 403);
    assert_eq!(site.try_talk(&[("Origin", &own)]).err(), Some(Some(401)));
    site.talk(&cookie);
    assert_eq!(
        site.try_code(&code).status,
        200,
        "none of these was a guess"
    );
    home.stop(true);
}

/// Every call there is, and whether a phone may make it.
fn calls() -> Vec<(Call, bool)> {
    let thread = T;
    let project = ProjectId(1);
    let request = RequestId::from_u128(77);
    let prompt = Prompt::from("hello");
    let was = Prompt::default();
    let account = AccountId(1);
    let place = Place::Thread(thread);
    let new = Place::NewIn(project);
    let id = PictureId([7; 32]);
    let known = None;
    let path = String::from("/");
    let save = |place| Call::SaveDraft {
        place,
        was: Prompt::default(),
        prompt: Prompt::default(),
    };
    vec![
        (Call::Watch, true),
        (Call::Open { thread }, true),
        (Call::Close { thread }, true),
        (Call::Older { thread, before: 1 }, true),
        (
            Call::Body {
                item: ItemId(1),
                part: 0,
            },
            true,
        ),
        (Call::Picture { id, small: true }, true),
        (Call::Picture { id, small: false }, true),
        (
            Call::Seen {
                thread,
                turn: TurnId(1),
            },
            true,
        ),
        (Call::Draft { place }, true),
        (Call::Draft { place: new }, false),
        (save(place), true),
        (save(new), false),
        (Call::TakeBack { thread, request }, true),
        (
            Call::Answer {
                thread,
                ask: AskId(1),
                answer: Answer::Allow,
            },
            true,
        ),
        (
            Call::Stop {
                thread,
                force: false,
            },
            true,
        ),
        (
            Call::Stop {
                thread,
                force: true,
            },
            false,
        ),
        (
            Call::Send {
                request,
                thread,
                account: AccountId(9),
                was: was.clone(),
                prompt: prompt.clone(),
            },
            true,
        ),
        (
            Call::Start {
                request,
                project,
                config: config(account.0),
                was,
                prompt,
            },
            false,
        ),
        (
            Call::Configure {
                thread,
                config: config(1),
            },
            false,
        ),
        (
            Call::Rename {
                thread,
                title: "x".into(),
            },
            false,
        ),
        (
            Call::KeepPicture {
                data: String::new(),
                small: None,
                width: 1,
                height: 1,
            },
            false,
        ),
        (Call::ListFolder { path: path.clone() }, false),
        (Call::Recent, false),
        (Call::AddProject { path }, false),
        (Call::RemoveProject { project }, false),
        (ask(PhoneCall::Watch { known }), false),
        (ask(PhoneCall::Allow { on: false }), false),
        (ask(PhoneCall::Pair), false),
        (ask(PhoneCall::Forget { phone: PhoneId(1) }), false),
    ]
}

#[test]
fn every_call_is_decided_for_a_phone() {
    let name = |call: &Call| match serde_json::to_value(call).unwrap() {
        serde_json::Value::String(name) => name,
        other => other.as_object().unwrap().keys().next().unwrap().clone(),
    };
    let decided: BTreeSet<_> = calls().iter().map(|(call, _)| name(call)).collect();
    // Serde lists every variant when it meets one that it does not know.
    let error = serde_json::from_str::<Call>("\"no such call\"")
        .unwrap_err()
        .to_string();
    let (_, all) = error.split_once("expected one of").unwrap();
    let all: BTreeSet<_> = all
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    let undecided: Vec<_> = all.difference(&decided).collect();
    assert!(
        undecided.is_empty(),
        "May a phone do {undecided:?}? Say so in this test, and if it may, in bc-daemon/src/phone/call.rs"
    );

    let (mut home, mut window, site) = open(DONE);
    let cookie = site.pair(&mut window);
    let mut phone = site.talk(&cookie);
    for (call, may) in calls() {
        let what = format!("{call:?}");
        let denied = matches!(phone.result(call), Err(error) if error.code == ErrorCode::Denied);
        assert_eq!(denied, !may, "{what}");
    }
    assert_eq!(window.open(T).page.turns.len(), 1);
    home.stop(true);
}

#[test]
fn a_forgotten_phone_is_out_at_once() {
    let (mut home, mut window, site) = open(DONE);
    let (one, two) = (site.pair(&mut window), site.pair(&mut window));
    let mut first = site.talk(&one);
    let mut second = site.talk(&two);
    let mut kept = site.stream();
    let get = format!(
        "GET / HTTP/1.1\r\nHost: {}\r\nCookie: {one}\r\n\r\n",
        site.address
    );
    kept.write_all(get.as_bytes()).unwrap();
    let mut page = String::new();
    while !page.contains("</dialog>") {
        let mut part = [0; 4096];
        let n = kept.read(&mut part).unwrap();
        assert!(n > 0, "{page}");
        page.push_str(std::str::from_utf8(&part[..n]).unwrap());
    }
    let known = paired(&mut window);
    assert!(
        known
            .iter()
            .all(|phone| phone.here && phone.seen >= phone.paired)
    );
    let forget = ask(PhoneCall::Forget { phone: known[0].id });
    assert_eq!(window.call(forget.clone()), Reply::Done);
    first.is_closed();
    kept.write_all(get.as_bytes()).unwrap();
    let mut last = String::new();
    kept.read_to_string(&mut last).unwrap();
    assert!(last.starts_with("HTTP/1.1 401 ") && last.contains("\r\nconnection: close\r\n"));
    let origin = site.origin();
    let again = site.try_talk(&[("Origin", &origin), ("Cookie", &one)]);
    assert_eq!(again.err(), Some(Some(401)));
    assert_eq!(site.get("/", &one).status, 401);
    assert_eq!(window.result(forget).unwrap_err().code, ErrorCode::NotFound);
    assert!(matches!(second.call(Call::Watch), Reply::Shell(_)));
    drop(second);
    let left = phones(&mut window, |phones| !phones.paired[0].here);
    assert_eq!(left.paired.len(), 1);
    assert_eq!(left.paired[0].id, known[1].id);
    home.stop(true);
}

/// The ports that this process listens on, and how many threads it has.
fn ports_and_threads(pid: u32) -> (Vec<String>, usize) {
    let tables = ["tcp", "tcp6", "udp", "udp6"]
        .map(|table| fs::read_to_string(format!("/proc/{pid}/net/{table}")).unwrap_or_default());
    let mut found = vec![];
    for fd in fs::read_dir(format!("/proc/{pid}/fd")).unwrap().flatten() {
        let Ok(to) = fs::read_link(fd.path()) else {
            continue;
        };
        let to = to.to_string_lossy();
        if let Some(inode) = to
            .strip_prefix("socket:[")
            .and_then(|to| to.strip_suffix(']'))
        {
            let mut lines = tables.iter().flat_map(|table| table.lines());
            found.extend(
                lines
                    .find(|line| line.split_whitespace().nth(9) == Some(inode))
                    .map(str::to_owned),
            );
        }
    }
    let threads = fs::read_dir(format!("/proc/{pid}/task")).unwrap().count();
    (found, threads)
}

#[test]
fn off_is_off_and_on_stays_on() {
    let mut home = Home::new(DONE);
    let mut window = home.start();
    window.start(&home);
    window.ended();
    assert_eq!(phones(&mut window, |_| true).access, Access::Off);
    let asked = window.result(ask(PhoneCall::Pair));
    assert_eq!(asked.unwrap_err().code, ErrorCode::Gone);
    let (ports, threads) = ports_and_threads(home.pid());
    assert_eq!(ports, [] as [&str; 0]);

    let site = Site::open(&mut window);
    let (ports, with) = ports_and_threads(home.pid());
    assert_eq!(ports.len(), 1);
    // Only the pool for blocking work comes and goes.
    assert!(with <= threads, "{threads} threads became {with}");
    let cookie = site.pair(&mut window);
    let mut phone = site.talk(&cookie);
    let mut waiting = site.stream();
    let unused = code(&mut window);
    assert_eq!(
        window.call(ask(PhoneCall::Allow { on: false })),
        Reply::Done
    );
    phone.is_closed();
    let _ = waiting.read_to_end(&mut vec![]);
    until(WAIT, || {
        TcpStream::connect(site.address).is_err().then_some(())
    });
    let off = phones(&mut window, |_| true);
    assert_eq!(
        (off.access, off.code, off.paired.len()),
        (Access::Off, None, 1)
    );
    assert_eq!(ports_and_threads(home.pid()).0, [] as [&str; 0]);
    home.stop(true);

    let mut window = home.start();
    assert_eq!(phones(&mut window, |_| true).access, Access::Off);
    let site = Site::open(&mut window);
    assert_eq!(site.try_code(&unused).status, 410);
    home.stop(true);

    let mut window = home.start();
    let site = Site::find(&mut window);
    // The port is another one in this test, so the name of the cookie is too.
    let token = cookie.split_once('=').unwrap().1;
    let cookie = format!("battlecruiser-{}={token}", site.address.port());
    assert!(matches!(
        site.talk(&cookie).call(Call::Watch),
        Reply::Shell(_)
    ));
    home.stop(true);
}

fn everything_in(folder: &Path, out: &mut Vec<u8>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            everything_in(&entry.path(), out);
        } else if kind.is_file() {
            out.extend(fs::read(entry.path()).unwrap());
        }
    }
}

#[test]
fn neither_the_code_nor_the_token_is_kept() {
    let (mut home, mut window, site) = open(DONE);
    let Reply::PairingCode(asked) = window.call(ask(PhoneCall::Pair)) else {
        panic!()
    };
    let said = format!("{:?}", Reply::PairingCode(asked.clone()));
    assert!(!said.contains(&asked.code[..4]), "{said}");
    let page = site.try_code(&asked.code);
    let cookie = page.cookie();
    let mut phone = site.talk(&cookie);
    assert_eq!(
        phone.result(Call::Recent).unwrap_err().code,
        ErrorCode::Denied
    );
    let draft = Call::SaveDraft {
        place: Place::Thread(T),
        was: Prompt::default(),
        prompt: "a quiet word".into(),
    };
    assert_eq!(phone.call(draft), Reply::Done);
    phone.socket.send(Message::text("not json")).unwrap();
    phone.is_closed();
    let unused = code(&mut window);
    home.stop(true);

    let token = cookie.split_once('=').unwrap().1;
    let mut all = vec![];
    everything_in(home.root.path(), &mut all);
    let has = |what: &str| {
        all.windows(what.len())
            .any(|part| part.eq_ignore_ascii_case(what.as_bytes()))
    };
    assert!(has("Starting battlecruiserd") && has("SQLite format"));
    let codes = [&asked.code, &unused].map(|code| [code.clone(), code.replace('-', "")]);
    for secret in codes
        .iter()
        .flatten()
        .map(String::as_str)
        .chain([token, &token[..16]])
    {
        assert!(!has(secret));
    }
    let log = home.read("log");
    assert!(!log.contains(&site.address.to_string()) && !log.contains("quiet"));

    let db = rusqlite::Connection::open(home.path("state/state.db")).unwrap();
    let kept: Vec<u8> = db
        .query_row("SELECT token FROM phones", [], |r| r.get(0))
        .unwrap();
    drop(db);
    let mut window = home.start();
    let site = Site::find(&mut window);
    let kept: String = kept.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = format!("battlecruiser-{}", site.address.port());
    assert_eq!(site.get("/", &format!("{name}={kept}")).status, 401);
    assert_eq!(site.get("/", &format!("{name}={token}")).status, 200);
    home.stop(true);
}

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
    let mut asleep = site.talk(&cookie);
    asleep.call(Call::Watch);
    let mut awake = site.talk(&cookie);
    awake.call(Call::Watch);
    let title = "a".repeat(1024 * 1024);
    for i in 0..80 {
        window.call(Call::Rename {
            thread: T,
            title: format!("{i}{title}"),
        });
        assert!(
            matches!(awake.message(), ServerMsg::Thread(t) if t.title.starts_with(&i.to_string()))
        );
    }
    asleep.is_closed();
    let known = phones(&mut window, |_| true);
    assert!(known.paired[0].here, "the other one is still there");
    home.stop(true);
}
