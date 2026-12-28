//! What a phone shows to be let in, and where that must not be.

use super::access::{DONE, open};
use super::*;

/// A browser sends the cookies of this address to every port of it, and so to every server that runs there.
#[test]
fn the_cookie_alone_opens_nothing_that_matters() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let other = site.pair(&mut window);
    let token = pass.cookie.split_once('=').unwrap().1;
    let watch = ClientMsg::Call {
        id: 1,
        call: Call::Watch,
    };
    let watch = serde_json::to_string(&watch).unwrap() + &" ".repeat(1024 * 1024);
    for secret in [
        None,
        Some(""),
        Some(token),
        Some(&pass.secret[..63]),
        Some(&*other.secret),
    ] {
        let mut phone = site.hello(&pass.cookie, PROTO, secret);
        // It does not wait for the answer to its hello, and says more than the daemon reads at once.
        let _ = phone.socket.send(Message::text(watch.clone()));
        assert_eq!(phone.ends(), Some(4001), "{secret:?}");
        let last = phone.socket.read();
        assert!(
            matches!(last, Err(tungstenite::Error::ConnectionClosed)),
            "{last:?}"
        );
    }
    let paired = phones(&mut window, |_| true).paired;
    assert!(paired.iter().all(|p| !p.here && p.seen == p.paired));
    let origin = site.origin();
    let name = pass.cookie.split_once('=').unwrap().0;
    let secret = format!("{name}={}", pass.secret);
    let without = site.try_talk(&[("Origin", &origin), ("Cookie", &secret)]);
    assert_eq!(without.err(), Some(Some(401)), "nor does the secret");
    assert!(matches!(
        site.talk(&pass).call(Call::Watch),
        Reply::Shell(_)
    ));
    home.stop(true);
}

#[test]
fn a_page_of_another_version_hears_which_one_runs() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let build = home::build_of(Path::new(DAEMON)).unwrap();
    // An older page may not know that there is a secret.
    for secret in [None, Some(&*pass.secret)] {
        let mut phone = site.hello(&pass.cookie, PROTO + 1, secret);
        let refused = ServerMsg::Refused {
            proto: PROTO,
            build: build.clone(),
            running: 0,
        };
        assert_eq!(phone.message(), refused);
        phone.is_closed();
    }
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
    let pass = page.pass();
    let mut phone = site.talk(&pass);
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

    let token = pass.cookie.split_once('=').unwrap().1;
    let secret = &*pass.secret;
    let mut all = vec![];
    everything_in(home.root.path(), &mut all);
    let has = |what: &str| {
        all.windows(what.len())
            .any(|part| part.eq_ignore_ascii_case(what.as_bytes()))
    };
    assert!(has("Starting battlecruiserd") && has("SQLite format"));
    let codes = [&asked.code, &unused].map(|code| [code.clone(), code.replace('-', "")]);
    let codes = codes.iter().flatten().map(String::as_str);
    let key_line = fake::localhost().key_pem.lines().nth(1).unwrap();
    let cert_line = fake::localhost().cert_pem.lines().nth(1).unwrap();
    for said in codes.chain([
        token,
        &token[..16],
        secret,
        &secret[..16],
        "BEGIN EC PRIVATE KEY",
        "BEGIN PRIVATE KEY",
        "BEGIN CERTIFICATE",
        key_line,
        cert_line,
    ]) {
        assert!(!has(said), "found {said}");
    }
    let log = home.read("log");
    assert!(!log.contains(&site.address.to_string()) && !log.contains("quiet"));
    assert!(!log.contains("PRIVATE KEY") && !log.contains("CERTIFICATE"));

    let db = rusqlite::Connection::open(home.path("state/state.db")).unwrap();
    let kept: [Vec<u8>; 2] = db
        .query_row("SELECT token,secret FROM phones", [], |r| {
            Ok([r.get(0)?, r.get(1)?])
        })
        .unwrap();
    drop(db);
    let mut window = home.start();
    let site = Site::find(&mut window);
    let kept = kept.map(|kept| {
        let kept = kept.iter().map(|byte| format!("{byte:02x}"));
        kept.collect::<String>()
    });
    let name = format!("__Host-battlecruiser-{}", site.port);
    assert_eq!(site.get("/", &format!("{name}={}", kept[0])).status, 401);
    let cookie = format!("{name}={token}");
    assert_eq!(site.get("/", &cookie).status, 200);
    let mut phone = site.hello(&cookie, PROTO, Some(&kept[1]));
    assert_eq!(phone.ends(), Some(4001));
    home.stop(true);
}
