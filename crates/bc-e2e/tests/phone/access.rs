#[cfg(target_os = "linux")]
use super::limits::from_elsewhere;
use super::*;
use bc_proto::terminal::{Call as Terminal, Colors, Input, Size};
use bc_proto::{DefaultChoice, Dictation, Translation};
use std::collections::BTreeSet;

pub const DONE: &str = "in m1\nout begin\nout read\nout done\neof";

/// A daemon with one finished thread, switched on.
pub fn open(script: &str) -> (Home, Window, Site) {
    let mut home = home(script);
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
    let token = |token: &str| format!("__Host-battlecruiser-{}={token}", site.port);
    let plain_cookie = format!("battlecruiser-{}={}", site.port, "0".repeat(64));
    for cookie in [
        "",
        &token(""),
        &token(&"0".repeat(64)),
        &plain_cookie,
        "battlecruiser=x",
    ] {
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
    let page = site.get("/pair", "");
    assert!(page.status == 401 && page.body.contains("<form"));

    let Pass { cookie, .. } = site.pair(&mut window);
    let inside = paths(&cookie).map(|page| page.status);
    assert_eq!(inside, [200, 200, 403, 404, 200, 404, 404, 404, 404, 404]);
    for page in [
        site.get("/", &cookie),
        site.get("/", ""),
        site.get("/none", ""),
    ] {
        for (name, value) in [
            ("x-content-type-options", "nosniff"),
            ("referrer-policy", "no-referrer"),
            ("cross-origin-resource-policy", "same-origin"),
            ("cache-control", "no-store"),
        ] {
            assert_eq!(page.header(name), Some(value));
        }
        assert!(page.header("strict-transport-security").is_none());
        let policy = page.header("content-security-policy").unwrap();
        for part in [
            "default-src 'none'",
            "script-src 'self'",
            "style-src 'self'",
            "img-src 'self' data:",
            "manifest-src 'self'",
            &format!("connect-src 'self' wss://{}", site.host()),
            "base-uri 'none'",
            "form-action 'none'",
            "frame-ancestors 'none'",
            "require-trusted-types-for 'script'",
            "trusted-types worker",
        ] {
            assert!(policy.split("; ").any(|p| p == part), "{part}");
        }
        let rest = policy.replace("img-src 'self' data:;", "");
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
    assert!(
        cookie.starts_with(&format!("__Host-battlecruiser-{}=", site.port)),
        "{cookie}"
    );
    for part in [
        "Secure",
        "HttpOnly",
        "SameSite=Strict",
        "Path=/",
        "Max-Age=34560000",
    ] {
        assert!(cookie.split("; ").any(|p| p == part), "{part}");
    }
    assert!(!cookie.to_ascii_lowercase().contains("domain="), "{cookie}");
    let pass = page.pass();
    let token = pass.cookie.split_once('=').unwrap().1;
    assert_eq!((token.len(), pass.secret.len()), (64, 64));
    assert_ne!(token, pass.secret);
    assert_eq!(page.header("cache-control"), Some("no-store"));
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
    // Another device did not guess.
    #[cfg(target_os = "linux")]
    {
        let elsewhere = site.tls_over(from_elsewhere(site.address));
        assert_eq!(site.try_code_over(elsewhere, &right).status, 200);
    }
    home.stop(true);
}

/// The whole way, as the window asks for it.
#[cfg(target_os = "linux")]
#[test]
fn from_off_to_a_phone_that_is_paired_and_forgotten() {
    let mut home = home(DONE);
    let mut window = home.start();
    assert_eq!(phones(&mut window, |_| true).access, Access::Off);
    let site = Site::open(&mut window);
    assert_eq!(site.get("/", "").status, 401);
    let mut now = phones(&mut window, |_| true);
    assert!(!now.reached, "this was the computer itself");
    let Reply::PairingCode(code) = window.call(ask(PhoneCall::Pair)) else {
        panic!()
    };
    // As a camera opens it: the browser keeps the code to itself, and the page sends it.
    let page = site.try_code_over(site.tls_over(from_elsewhere(site.address)), &code.code);
    now = phones(&mut window, |now| !now.paired.is_empty());
    assert!(now.reached && now.code.is_none());
    let phone = &now.paired[0];
    assert!(phone.seen == phone.paired && !phone.here);

    let mut talk = site.talk(&page.pass());
    now = phones(&mut window, |now| now.paired[0].here);
    let forget = ask(PhoneCall::Forget {
        phone: now.paired[0].id,
    });
    assert_eq!(window.call(forget), Reply::Done);
    talk.is_closed();
    assert!(paired(&mut window).is_empty());
    assert_eq!(site.get("/", &page.pass().cookie).status, 401);
    home.stop(true);
}

#[test]
fn a_phone_that_was_here_is_known_after_a_crash() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let seen = |window: &mut Window| paired(window).pop().is_some_and(|p| p.seen > p.paired);
    assert!(!seen(&mut window));
    let mut phone = site.talk(&pass);
    phone.call(Call::Watch);
    assert!(seen(&mut window));
    home.kill();
    let mut window = home.start();
    assert!(seen(&mut window));
    home.stop(true);
}

#[test]
fn only_its_own_address_and_its_own_page_count() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let cookie = &pass.cookie;
    let (own, port) = (site.origin(), site.port);
    for host in [
        "Host: example.org\r\n".into(),
        format!("Host: example.org:{port}\r\n"),
        format!("Host: 127.0.0.1:{port}\r\n"),
        format!("Host: 127.0.0.2:{port}\r\n"),
        format!("Host: {}.:{port}\r\n", site.name),
        format!("Host: {}\r\n", site.name),
        format!("Host: {}:{}\r\n", site.name, port ^ 1),
        format!("Host: {}\r\nHost: example.org\r\n", site.host()),
        "X-Forwarded-Host:\r\nX-Host:\r\nHost:\r\n".into(),
    ] {
        let page = site.ask("GET /", &format!("{host}Cookie: {cookie}\r\n"), "");
        assert_eq!(page.status, 421, "{host}");
        assert!(!page.body.contains('<'));
    }
    let code = code(&mut window);
    let sibling = format!("https://{}:{}", site.name, port ^ 1);
    let plain = format!("http://{}", site.host());
    let near = format!("{own}.example.org");
    for origin in ["http://example.org", "null", "", &sibling, &plain, &near] {
        let head = [("Origin", origin), ("Cookie", cookie)];
        assert_eq!(site.try_talk(&head).err(), Some(Some(403)), "{origin}");
        let page = site.ask("POST /pair", &format!("Origin: {origin}\r\n"), &code);
        assert_eq!(page.status, 403, "{origin}");
    }
    assert_eq!(site.try_talk(&[("Cookie", cookie)]).err(), Some(Some(403)));
    assert_eq!(site.ask("POST /pair", "", &code).status, 403);
    assert_eq!(site.try_talk(&[("Origin", &own)]).err(), Some(Some(401)));
    site.talk(&pass);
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
    let output = Follow {
        item: ItemId(1),
        whole: true,
    };
    let path = String::from("/");
    let shell = |call| Call::Terminal { thread, call };
    let agent = |call| Call::AgentTerminal {
        instance: request,
        call,
    };
    let size = Size {
        columns: 80,
        rows: 24,
    };
    let colors = Colors {
        text: [0; 3],
        ground: [255; 3],
    };
    let save = |place| Call::SaveDraft {
        place,
        was: Prompt::default(),
        prompt: Draft::default(),
    };
    vec![
        (Call::Watch, true),
        (
            Call::Switch {
                feature: Feature::Phone,
                on: false,
                stop: false,
            },
            false,
        ),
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
        (Call::Sent { place, after: None }, false),
        (Call::QuickReplies { project: None }, true),
        (
            Call::QuickReply {
                norm: "ok".into(),
                action: bc_proto::QuickReplyAction::Hide,
            },
            false,
        ),
        (
            Call::KeepUnsent {
                place,
                prompt: "mine".into(),
            },
            false,
        ),
        (
            Call::DeleteUnsent {
                thread,
                id: ItemId(1),
            },
            false,
        ),
        (
            Call::Prompts {
                thread,
                before: None,
            },
            false,
        ),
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
                by: Some(ThreadId(2)),
                request,
                thread,
                account,
                was: was.clone(),
                prompt: prompt.clone(),
            },
            false,
        ),
        (
            Call::Send {
                by: None,
                request,
                thread,
                account: AccountId(9),
                was: was.clone(),
                prompt: prompt.clone(),
            },
            true,
        ),
        (
            Call::StartInteractive {
                request,
                project,
                config: config(account.0),
                was: was.clone(),
                prompt: prompt.clone(),
                worktree: false,
                approach: None,
            },
            false,
        ),
        (
            Call::Start {
                request,
                project,
                config: config(account.0),
                was,
                prompt,
                worktree: false,
                approach: None,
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
        (Call::Follow(output), false),
        (Call::Unfollow(output), false),
        (
            Call::KeepSmall {
                id,
                small: String::new(),
            },
            false,
        ),
        (Call::ListFolder { path: path.clone() }, false),
        (Call::Recent, false),
        (
            Call::Choose {
                accounts: vec![],
                search: true,
            },
            false,
        ),
        (
            Call::SetDefault {
                account,
                choice: DefaultChoice::Model(None),
            },
            false,
        ),
        (Call::LookForAccounts, false),
        (
            Call::SignIn {
                account: AccountId(1),
            },
            false,
        ),
        (Call::AddProject { path }, false),
        (Call::RemoveProject { project }, false),
        (Call::Tabs, false),
        (Call::KeepTab { id: "tab".into() }, false),
        (Call::Sessions, false),
        (
            Call::Continue {
                engine: "claude".into(),
                session: RequestId::nil().to_string(),
                folder: None,
                title: None,
            },
            false,
        ),
        (
            Call::StartFor {
                request: RequestId::nil(),
                by: thread,
                config: config(1),
                prompt: "x".into(),
            },
            false,
        ),
        (
            Call::AnswerFor {
                by: thread,
                thread,
                ask: AskId(1),
                answer: Answer::Allow,
            },
            false,
        ),
        (Call::RemoveWorktree { thread }, false),
        (Call::SnoozeThread { thread }, true),
        (Call::UnsnoozeThread { thread }, true),
        (
            Call::CloseThread {
                thread,
                stop: false,
            },
            true,
        ),
        (Call::CloseThread { thread, stop: true }, true),
        (Call::ReopenThread { thread }, false),
        (
            Call::Resume {
                thread,
                go_on: true,
            },
            false,
        ),
        (
            Call::Commands {
                account: AccountId(1),
                place: Place::NewIn(project),
            },
            false,
        ),
        (Call::InRepository { project }, false),
        (
            Call::StartInWorktree {
                project: None,
                worktree: Some(true),
            },
            false,
        ),
        (Call::Worktrees { thread }, false),
        (Call::Changes { thread }, false),
        (
            Call::Diff {
                thread,
                path: FilePath::Text("src/lib.rs".into()),
                from: None,
            },
            false,
        ),
        (
            Call::File {
                thread,
                path: "README.md".into(),
                beside: None,
            },
            false,
        ),
        (
            Call::Find {
                thread,
                path: "README.md".into(),
                beside: None,
            },
            false,
        ),
        (
            Call::Interact {
                place,
                config: config(1),
                worktree: false,
            },
            false,
        ),
        (
            Call::Interact {
                place: new,
                config: config(1),
                worktree: false,
            },
            false,
        ),
        (Call::ReturnToNative { instance: request }, false),
        (agent(Terminal::Show(size)), false),
        (agent(Terminal::Input(Input::Text("x".into()))), false),
        (shell(Terminal::Open(size)), false),
        (shell(Terminal::Show(size)), false),
        (shell(Terminal::Next), false),
        (shell(Terminal::Lines { from: 0, to: 9 }), false),
        (shell(Terminal::Input(Input::Text("x".into()))), false),
        (shell(Terminal::Resize(size)), false),
        (shell(Terminal::Colors(colors)), false),
        (shell(Terminal::Close), false),
        (shell(Terminal::End), false),
        (ask(PhoneCall::Watch { known }), false),
        (ask(PhoneCall::Allow { on: false }), false),
        (ask(PhoneCall::Pair), false),
        (ask(PhoneCall::Forget { phone: PhoneId(1) }), false),
        (Call::Listen, false),
        (Call::Hear, false),
        (Call::StopListening { keep: true }, false),
        (
            Call::WriteDown {
                samples: String::new(),
            },
            true,
        ),
        (Call::Dictation, false),
        (Call::DictateWith(Dictation::default()), false),
        (Call::AgentHint, false),
        (Call::SetAgentHint(Default::default()), false),
        (Call::SetSkill(Skill::Yamato.usual()), false),
        (
            Call::SetApproach {
                thread: ThreadId(1),
                approach: Approach::Alone,
            },
            false,
        ),
        (
            Call::Translate {
                text: String::new(),
            },
            false,
        ),
        (Call::Translation, false),
        (Call::TranslateWith(Translation::default()), false),
        (Call::Links, true),
        (
            Call::SaveLink {
                url: "https://x.com/user/status/1".into(),
                title: None,
                note: None,
                source: LinkSource::Phone,
                project: None,
            },
            true,
        ),
        (
            Call::UpdateLink {
                id: LinkId(999),
                note: None,
                archived: Some(true),
                project: None,
                clear_project: false,
                noise: None,
            },
            true,
        ),
        (Call::DeleteLink { id: LinkId(999) }, true),
        (
            Call::AttachLink {
                id: LinkId(999),
                thread: None,
            },
            true,
        ),
        (Call::LinkSyncSettings, false),
        (Call::ConfigureLinkSync(LinkSyncConfig::default()), false),
        (Call::SyncLinks, false),
        (Call::TriageLink { id: None }, false),
        (Call::Away { since: None }, false),
        (Call::MachineLoad, false),
        (
            Call::TestDocker {
                machine: "builder".into(),
            },
            false,
        ),
        (
            Call::CheckOn {
                thread,
                machine: "builder".into(),
            },
            false,
        ),
        (Call::ExportThread { thread }, false),
        (
            Call::ImportThread {
                project,
                account,
                transfer: Box::new(bc_proto::machines::Transfer {
                    agent: bc_proto::machines::Agent {
                        engine: "claude".into(),
                        default_mode: None,
                        mode: None,
                    },
                    base: String::new(),
                    title: String::new(),
                    messages: Vec::new(),
                    changes: Default::default(),
                }),
            },
            false,
        ),
        (
            Call::Push {
                call: PushCall::Read,
            },
            true,
        ),
        (
            Call::Push {
                call: PushCall::Set {
                    wants: Wants::default(),
                    to: None,
                },
            },
            true,
        ),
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
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    for (call, may) in calls() {
        let what = format!("{call:?}");
        let denied = matches!(phone.result(call), Err(error) if error.code == ErrorCode::Denied);
        assert_eq!(denied, !may, "{what}");
    }
    assert_eq!(window.open(T).page.turns.len(), 1);
    home.stop(true);
}

#[test]
fn a_phone_reads_the_pictures_that_people_sent_and_no_other() {
    const PNG: &str = "iVBORw0KGgo=";
    const JPEG: &str = "/9j/AA==";
    let script = format!(
        "in image/png {PNG}, m1\nout begin\nout read\nout look image/jpeg:{JPEG}\nout done\neof"
    );
    let mut home = home(&script);
    let mut window = home.start();
    let sent = window.keep(PNG, None);
    let project = window.project(&home);
    window.call(Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(1),
        was: Prompt::default(),
        prompt: Prompt {
            text: "m1".into(),
            pictures: vec![sent],
        },
        worktree: false,
        approach: None,
    });
    let t = window.listed(2);
    let site = Site::open(&mut window);
    let mut phone = site.talk(&site.pair(&mut window));
    let Reply::Opened(seen) = phone.call(Call::Open { thread: T }) else {
        panic!()
    };
    // It says in words what is there, and gets no list.
    assert_eq!((&seen.page, seen.albums.len()), (&t.page, 0));
    let looked = t.albums[1].looks[0].kept.clone().unwrap();
    for small in [false, true] {
        let read = |id| Call::Picture { id, small };
        assert_eq!(phone.call(read(sent.id)), Reply::Data(PNG.into()));
        let error = phone.result(read(looked.id)).unwrap_err();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(window.call(read(looked.id)), Reply::Data(JPEG.into()));
    }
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
        "GET / HTTP/1.1\r\nHost: {}\r\nCookie: {}\r\n\r\n",
        site.host(),
        one.cookie
    );
    kept.write_all(get.as_bytes()).unwrap();
    kept.flush().unwrap();
    one_answer(&mut kept);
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
    kept.flush().unwrap();
    let mut last = String::new();
    kept.read_to_string(&mut last).unwrap();
    assert!(last.starts_with("HTTP/1.1 401 ") && last.contains("\r\nconnection: close\r\n"));
    let origin = site.origin();
    let again = site.try_talk(&[("Origin", &origin), ("Cookie", &one.cookie)]);
    assert_eq!(again.err(), Some(Some(401)));
    assert_eq!(site.get("/", &one.cookie).status, 401);
    assert_eq!(window.result(forget).unwrap_err().code, ErrorCode::NotFound);
    assert!(matches!(second.call(Call::Watch), Reply::Shell(_)));
    drop(second);
    let left = phones(&mut window, |phones| !phones.paired[0].here);
    assert_eq!(left.paired.len(), 1);
    assert_eq!(left.paired[0].id, known[1].id);
    home.stop(true);
}

/// The ports that this process listens on, and how many threads it has.
#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
#[test]
fn the_phone_switch_closes_the_port_but_keeps_the_pairing() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    let before = phone.open(T);
    let id = paired(&mut window)[0].id;
    let switch = |on| Call::Switch {
        feature: Feature::Phone,
        on,
        stop: false,
    };
    assert_eq!(window.call(switch(false)), Reply::Done);
    phone.is_closed();
    until(WAIT, || {
        TcpStream::connect(site.address).is_err().then_some(())
    });
    let closed = |home: &Home, window: &mut Window| {
        let state = phones(window, |_| true);
        assert_eq!(state.access, Access::Off);
        assert_eq!(state.paired.len(), 1);
        assert_eq!(state.paired[0].id, id);
        assert!(!state.paired[0].here);
        assert!(ports_and_threads(home.pid()).0.is_empty());
    };
    closed(&home, &mut window);
    home.stop(true);

    let mut window = home.start();
    let Reply::Shell(shell) = window.call(Call::Watch) else {
        panic!()
    };
    assert_eq!(shell.off, BTreeSet::from([Feature::Phone]));
    let allow = ask(PhoneCall::Allow { on: true });
    assert_eq!(window.result(allow).unwrap_err().code, ErrorCode::Denied);
    closed(&home, &mut window);
    assert_eq!(window.call(switch(true)), Reply::Done);
    closed(&home, &mut window);

    let site = Site::open(&mut window);
    // The test daemon gets a fresh port, which is part of the cookie name.
    let token = pass.cookie.split_once('=').unwrap().1;
    let pass = Pass {
        cookie: format!("__Host-battlecruiser-{}={token}", site.port),
        ..pass
    };
    let mut phone = site.talk(&pass);
    assert_eq!(phone.open(T), before);
    assert!(paired(&mut window)[0].here);
    home.stop(true);
}

#[cfg(target_os = "linux")]
#[test]
fn off_is_off_and_on_stays_on() {
    let mut home = home(DONE);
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
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    let mut waiting = site.raw();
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
    let token = pass.cookie.split_once('=').unwrap().1;
    let pass = Pass {
        cookie: format!("__Host-battlecruiser-{}={token}", site.port),
        ..pass
    };
    assert!(matches!(
        site.talk(&pass).call(Call::Watch),
        Reply::Shell(_)
    ));
    home.stop(true);
}

#[test]
fn plain_http_redirects_to_https_and_nothing_else() {
    let (mut home, mut window, site) = open(DONE);
    let pass = site.pair(&mut window);
    let right = code(&mut window);
    let target = format!("{}/", site.origin());
    let file = site.file("app.js");
    let cookie = format!("Cookie: {}\r\n", pass.cookie);
    let talk_head = format!(
        "{cookie}Origin: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n",
        site.origin()
    );
    let pair_head = format!("{cookie}Origin: {}\r\n", site.origin());
    for (first, head, body) in [
        ("GET /", "", ""),
        ("GET /", cookie.as_str(), ""),
        ("GET /talk", talk_head.as_str(), ""),
        (&format!("GET {file}"), cookie.as_str(), ""),
        ("POST /pair", pair_head.as_str(), right.as_str()),
    ] {
        let page = site.ask_over(site.raw(), first, head, body);
        assert_eq!(page.status, 307, "{first}");
        assert_eq!(page.header("location"), Some(target.as_str()), "{first}");
        assert_eq!(page.header("connection"), Some("close"), "{first}");
        assert!(page.body.is_empty(), "{first}: {}", page.body);
        assert!(page.header("set-cookie").is_none(), "{first}");
    }
    // The pairing code sent over plain HTTP was never read or consumed.
    assert_eq!(site.try_code(&right).status, 200);
    home.stop(true);
}

#[test]
fn tls_is_13_only_with_http11_alpn() {
    let (mut home, _, site) = open(DONE);
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls_pki_types::CertificateDer::from(
            fake::localhost().cert_der.clone(),
        ))
        .unwrap();
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls12 = std::sync::Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS12])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let server = rustls_pki_types::ServerName::try_from(site.name.clone()).unwrap();
    let mut conn = rustls::ClientConnection::new(tls12, server.clone()).unwrap();
    let mut raw = site.raw();
    assert!(conn.complete_io(&mut raw).is_err());

    let mut cfg = fake::client_config(&fake::localhost().cert_der);
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let mut conn = rustls::ClientConnection::new(std::sync::Arc::new(cfg), server).unwrap();
    let mut raw = site.raw();
    conn.complete_io(&mut raw).unwrap();
    assert_eq!(
        conn.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    assert_eq!(conn.alpn_protocol(), Some(&b"http/1.1"[..]));
    home.stop(true);
}

#[test]
fn fixed_files_for_a_stranger_and_manifest_match() {
    let (mut home, _, site) = open(DONE);
    let png_size = |bytes: &[u8]| -> (u32, u32) {
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.len() >= 24);
        let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
        (w, h)
    };
    let check_headers = |page: &Page, kind: &str, cache: &str| {
        assert_eq!(page.status, 200);
        assert_eq!(page.header("content-type"), Some(kind));
        assert_eq!(page.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(page.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(
            page.header("cross-origin-resource-policy"),
            Some("same-origin")
        );
        assert_eq!(page.header("cache-control"), Some(cache));
        assert!(page.header("strict-transport-security").is_none());
        let policy = page.header("content-security-policy").unwrap();
        assert!(policy.contains("manifest-src 'self'"));
        assert!(policy.contains("trusted-types worker"));
    };
    let manifest_page = site.get("/manifest.json", "");
    check_headers(&manifest_page, "application/manifest+json", "no-store");
    let manifest: serde_json::Value = serde_json::from_str(&manifest_page.body).unwrap();
    assert_eq!(manifest["id"], "/");
    assert_eq!(manifest["start_url"], "/");
    assert_eq!(manifest["scope"], "/");
    assert_eq!(manifest["name"], "Battlecruiser");
    assert_eq!(manifest["short_name"], "Battlecruiser");
    assert_eq!(manifest["display"], "standalone");
    assert_eq!(manifest["background_color"], "#08090d");
    assert_eq!(manifest["theme_color"], "#08090d");
    let icons = manifest["icons"].as_array().unwrap();
    assert_eq!(icons.len(), 3);
    assert_eq!(icons[2]["purpose"], "maskable");
    for icon in icons {
        let src = icon["src"].as_str().unwrap();
        let page = site.get(src, "");
        check_headers(&page, "image/png", "max-age=604800");
        let (w, h) = png_size(&page.bytes);
        assert_eq!(icon["sizes"].as_str().unwrap(), format!("{w}x{h}"), "{src}");
        assert_eq!(icon["type"].as_str().unwrap(), "image/png");
    }

    let badge = site.get("/badge.png", "");
    check_headers(&badge, "image/png", "max-age=604800");
    assert_eq!(png_size(&badge.bytes), (96, 96));

    let sw = site.get("/sw.js", "");
    check_headers(&sw, "text/javascript; charset=utf-8", "no-store");
    let build = home::build_of(Path::new(DAEMON)).unwrap();
    assert!(!sw.body.contains(&build));
    home.stop(true);
}

#[test]
fn without_tailscale_the_test_daemon_reaches_nothing() {
    let mut home = Home::new(DONE);
    let mut window = home.start();
    assert_eq!(window.call(ask(PhoneCall::Allow { on: true })), Reply::Done);
    let state = phones(&mut window, |phones| {
        matches!(phones.access, Access::Blocked { .. })
    });
    assert_eq!(
        state.access,
        Access::Blocked {
            why: "Tailscale does not answer yet. This goes on by itself.".into()
        }
    );
    home.stop(true);
}

#[test]
fn a_phone_goes_on_with_the_next_build_while_no_window_is_open() {
    let mut home = home("in m1\nout begin\nout read\ngate end\nout done\neof");
    let program = home.path("daemon");
    fs::copy(DAEMON, &program).unwrap();
    let mut window = home.spawn(home.program(&program));
    window.start(&home);
    let build = |site: Site| Site {
        build: home::build_of(&program).unwrap(),
        ..site
    };
    let site = build(Site::open(&mut window));
    let pass = site.pair(&mut window);
    let mut phone = site.talk(&pass);
    assert_eq!(phone.open(T).page.turns[0].end, None);
    drop(window);

    fs::rename(&program, home.path("old")).unwrap();
    home.build(&program);
    home.gate("end");
    while phone.next().is_some() {}
    home.went_on();
    // Only a window can say where the port is in a test.
    let site = build(Site::find(&mut home.window_of(&program)));
    let token = pass.cookie.split_once('=').unwrap().1;
    let pass = Pass {
        cookie: format!("__Host-battlecruiser-{}={token}", site.port),
        ..pass
    };
    assert!(site.talk(&pass).open(T).page.turns[0].end.is_some());
    home.stop(true);
}
