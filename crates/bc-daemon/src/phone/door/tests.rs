use super::*;
use crate::phone::fake;
use rustls_pki_types::ServerName;
use tokio_rustls::TlsConnector;

fn acceptor() -> TlsAcceptor {
    TlsAcceptor::from(tailnet::tls(&fake::localhost().pem).unwrap())
}

/// The answer to a request, with the lines after its host. The connection closes after it.
async fn said(address: SocketAddr, first: &str, rest: &str) -> String {
    let stream = TcpStream::connect(address).await.unwrap();
    let connector = TlsConnector::from(Arc::new(fake::client_config(&fake::localhost().cert_der)));
    let name = ServerName::try_from("localhost").unwrap();
    let mut stream = connector.connect(name, stream).await.unwrap();
    let host = format!("localhost:{}", address.port());
    let request = format!("{first} HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\n{rest}");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut said = String::new();
    stream.read_to_string(&mut said).await.unwrap();
    said
}

#[test]
fn a_phone_is_called_by_what_it_is() {
    for (agent, name) in [
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X)",
            "iPhone",
        ),
        ("Mozilla/5.0 (Linux; Android 10; K)", "Android"),
        ("Battlecruiser-Android/0.2.0 (Android)", "Android app"),
        ("<script>iPad</script>", "iPad"),
        ("curl/8", "Another device"),
    ] {
        assert_eq!(called(agent), name);
    }
}

#[test]
fn only_the_exact_host_counts() {
    let (hub, _) = mpsc::channel(1);
    let address: SocketAddr = "100.64.0.1:7447".parse().unwrap();
    let door = Door::new(
        hub,
        "b1".into(),
        address,
        "desk.tail1234.ts.net".into(),
        acceptor(),
        true,
    );
    let check = |value: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_str(value).unwrap());
        door.host(&headers)
    };
    assert!(check("desk.tail1234.ts.net:7447"));
    assert!(check("DESK.tail1234.TS.net:7447"));
    for bad in [
        "100.64.0.1:7447",
        "desk:7447",
        "desk.tail1234.ts.net.:7447",
        "desk.tail1234.ts.net:7448",
        "desk.tail1234.ts.net",
        "",
        "desk.example.org:7447",
    ] {
        assert!(!check(bad), "{bad}");
    }
}

#[test]
fn only_the_tailnet_may_come() {
    let from = |ip: &str| may_come(true, ip.parse().unwrap());
    for ip in ["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::5"] {
        assert!(from(ip), "{ip}");
    }
    for ip in [
        "192.168.1.2",
        "127.0.0.1",
        "100.63.0.1",
        "100.128.0.1",
        "fd7a:115c:a1e1::5",
        "::1",
        "::ffff:100.64.0.1",
    ] {
        assert!(!from(ip), "{ip}");
    }
}

#[tokio::test]
async fn a_code_that_was_read_gets_its_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (hub, mut heard) = mpsc::channel(1);
    let door = Door::new(
        hub,
        "b1".into(),
        address,
        "localhost".into(),
        acceptor(),
        false,
    );
    let strangers = door.strangers.clone();
    let hub = async {
        let asked = heard.recv().await.unwrap().input;
        let Input::Phone(AtDoor::Pair { answer, from, .. }) = asked else {
            panic!()
        };
        assert_eq!(from, address.ip());
        sleep(PATIENCE + Duration::from_secs(1)).await;
        assert_eq!(lock(&strangers).len(), 1, "it still counts");
        let (token, secret) = ("the token".into(), "the secret".into());
        assert!(answer.send(Paired::In { token, secret }).is_ok());
    };
    let phone = said(address, "POST /pair", "Content-Length: 9\r\n\r\n2222-2222");
    let mut guests = JoinSet::new();
    tokio::select! {
        () = door.open(&listener, &mut guests) => {}
        (said, ()) = async { tokio::join!(phone, hub) } => {
            assert!(said.starts_with("HTTP/1.1 200"), "{said}");
            assert!(said.contains("=the token;") && said.ends_with("the secret"));
        }
    }
    assert!(lock(&strangers).is_empty());
}

#[tokio::test]
async fn a_daemon_that_ends_does_not_say_that_a_phone_is_unknown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (hub, _) = mpsc::channel(1);
    let door = Door::new(
        hub,
        "b1".into(),
        address,
        "localhost".into(),
        acceptor(),
        false,
    );
    let cookie = format!("Cookie: {}=token\r\n\r\n", door.cookie());
    let phone = async {
        for path in ["/", "/pair", "/talk", "/b1/app.js"] {
            let said = said(address, &format!("GET {path}"), &cookie).await;
            assert!(said.starts_with("HTTP/1.1 503"), "{path}: {said}");
        }
    };
    let mut guests = JoinSet::new();
    tokio::select! {
        () = door.open(&listener, &mut guests) => {}
        () = phone => {}
    }
}

#[tokio::test]
async fn a_guest_that_falls_silent_is_noticed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = listener.local_addr().unwrap();
    let (one, two) = tokio::join!(TcpStream::connect(to), listener.accept());
    let (_one, (stream, _)) = (one.unwrap(), two.unwrap());
    set_up(&stream).unwrap();
    let (unanswered, after) = system::unanswered(Duration::from_secs(30));
    for (level, name, value) in [
        (libc::IPPROTO_TCP, unanswered, after),
        (libc::IPPROTO_TCP, system::TCP_IDLE, 60),
        (libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, 30),
    ] {
        assert_eq!(crate::phone::read(&stream, level, name), value);
    }
    // Any other number is a yes.
    let asks = crate::phone::read(&stream, libc::SOL_SOCKET, libc::SO_KEEPALIVE);
    assert_ne!(asks, 0);
}

#[test]
fn strangers_are_counted_until_they_go() {
    let all = Strangers::default();
    let ip = |n: u8| IpAddr::from([100, 64, 0, n]);
    let mut here: Vec<_> = (0..FROM_ONE).map(|_| Stranger::new(ip(1), &all)).collect();
    assert!(here.iter().all(Option::is_some));
    assert!(Stranger::new(ip(1), &all).is_none());
    for n in 2.. {
        let Some(next) = Stranger::new(ip(n), &all) else {
            break;
        };
        here.push(Some(next));
    }
    assert_eq!(here.len(), FROM_ALL);
    here.clear();
    assert!(lock(&all).is_empty());
}

#[tokio::test]
async fn share_target_route_serves_pair_without_cookie_and_app_when_paired() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (hub, mut heard) = mpsc::channel(4);
    let door = Door::new(
        hub,
        "b1".into(),
        address,
        "localhost".into(),
        acceptor(),
        false,
    );
    let cookie = format!(
        "Cookie: {}=good-token\r\nConnection: close\r\n\r\n",
        door.cookie()
    );
    let hub = async {
        // First request: paired cookie -> Known
        let first = heard.recv().await.unwrap().input;
        let Input::Phone(AtDoor::Who(_, answer)) = first else {
            panic!()
        };
        let _ = answer.send(Some(Known {
            phone: bc_proto::PhoneId(1),
            secret: hash("secret"),
        }));
    };
    let phone = async {
        let unpaired = said(
            address,
            "GET /share?url=https%3A%2F%2Fx.com%2Fa%2Fstatus%2F1",
            "\r\n",
        )
        .await;
        assert!(unpaired.starts_with("HTTP/1.1 401"), "{unpaired}");
        assert!(unpaired.contains("pair.js"));

        let paired = said(
            address,
            "GET /share?url=https%3A%2F%2Fx.com%2Fa%2Fstatus%2F1",
            &cookie,
        )
        .await;
        assert!(paired.starts_with("HTTP/1.1 200"), "{paired}");
        assert!(paired.contains("app.js"));
        assert!(paired.contains("id=\"share\""));
    };
    let mut guests = JoinSet::new();
    tokio::select! {
        () = door.open(&listener, &mut guests) => {}
        ((), ()) = async { tokio::join!(phone, hub) } => {}
    }
}
