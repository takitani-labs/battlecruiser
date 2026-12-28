use super::*;

#[test]
fn a_phone_is_called_by_what_it_is() {
    for (agent, name) in [
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X)",
            "iPhone",
        ),
        ("Mozilla/5.0 (Linux; Android 10; K)", "Android"),
        ("<script>iPad</script>", "iPad"),
        ("curl/8", "Another device"),
    ] {
        assert_eq!(called(agent), name);
    }
}

#[test]
fn only_the_name_in_the_tailnet_is_this_machine() {
    let name = "desk.tail1234.ts.net";
    for asked in [
        "desk",
        "Desk",
        "desk.tail1234.ts.net",
        "DESK.tail1234.TS.net.",
    ] {
        assert!(is(asked, name), "{asked}");
    }
    for asked in [
        "",
        "des",
        "desk.example.org",
        "tail1234.ts.net",
        "desk.tail1234.ts.net.example.org",
        "a.desk",
    ] {
        assert!(!is(asked, name), "{asked}");
    }
}

#[test]
fn only_the_tailnet_may_come() {
    let from = |ip: &str| may_come(Place::Tailnet, ip.parse().unwrap());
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
    let door = Door::new(hub, "b1".into(), address, Place::At(address));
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
    let phone = async {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let request = format!(
            "POST /pair HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\n\
             Content-Length: 9\r\n\r\n2222-2222"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut said = String::new();
        stream.read_to_string(&mut said).await.unwrap();
        said
    };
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
