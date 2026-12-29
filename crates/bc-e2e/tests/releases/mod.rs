use super::*;
use support::https::{self, Mode, Server};

const PATH: &str = "/repositories/1509540045/releases?per_page=100";

fn start(home: &mut Home, server: &Server) -> Window {
    https::trust(home);
    let mut cmd = home.command();
    cmd.env("TEST_RELEASES", server.address());
    home.spawn(cmd)
}

fn watch(window: &mut Window) -> Vec<Release> {
    let Reply::Shell(shell) = window.call(Call::Watch) else {
        panic!()
    };
    shell.releases
}

fn switch(window: &mut Window, on: bool) {
    let call = Call::Switch {
        feature: Feature::Releases,
        on,
        stop: false,
    };
    assert_eq!(window.call(call), Reply::Done);
}

#[test]
fn the_switch_controls_the_request_and_every_window_hears_the_answer() {
    let server = Server::start();
    let version = Version(Version::OURS.0, Version::OURS.1 + 1, 0);
    let body = serde_json::json!([{
        "tag_name": format!("v{version}"), "body": "New\r\n", "draft": false, "prerelease": false
    }]);
    let (closed, heard) = std::sync::mpsc::channel();
    server.set_modes(
        PATH,
        [Mode::UntilClosed(closed), Mode::Body(body.to_string())],
    );
    let mut home = Home::new("");
    let mut w = start(&mut home, &server);
    let request = server.recv(WAIT);
    assert_eq!(request.method, "GET");
    assert_eq!(request.path, PATH);
    assert!(request.body.is_empty());
    assert_eq!(
        request.headers,
        [
            ("host".into(), server.address()),
            ("user-agent".into(), "battlecruiser".into()),
            ("accept".into(), "application/vnd.github+json".into()),
        ]
        .into()
    );
    switch(&mut w, false);
    heard.recv_timeout(WAIT).unwrap();
    home.stop(true);

    let mut w = start(&mut home, &server);
    assert!(watch(&mut w).is_empty());
    assert!(server.try_recv(Duration::from_millis(300)).is_none());
    switch(&mut w, true);
    assert_eq!(server.recv(WAIT).path, PATH);
    let expected = vec![Release {
        version,
        notes: "New\n".into(),
    }];
    loop {
        if let ServerMsg::Releases(list) = w.message() {
            assert_eq!(list, expected);
            break;
        }
    }
    assert_eq!(watch(&mut home.window()), expected);
    home.stop(true);
}

#[test]
fn bad_answers_leave_the_daemon_running_without_news() {
    let server = Server::start();
    for (mode, why) in [
        (Mode::Status(500), "HTTP 500"),
        (Mode::Body("not JSON".into()), "expected"),
        (Mode::Endless, "over 4 MiB"),
    ] {
        server.set_modes(PATH, [mode]);
        let mut home = Home::new("");
        let mut w = start(&mut home, &server);
        assert_eq!(server.recv(WAIT).path, PATH);
        until(WAIT, || home.read("log").contains(why).then_some(()));
        let log = home.read("log");
        assert_eq!(
            log.matches("Checking for new versions failed").count(),
            1,
            "{log}"
        );
        assert!(watch(&mut w).is_empty());
        home.stop(true);
    }
}
