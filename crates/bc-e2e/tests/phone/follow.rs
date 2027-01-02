use super::*;
use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};

#[test]
fn a_phone_follows_answers_and_sends_a_message_once() {
    let mut home = home(
        "in m1\nout begin\nout read\nout ask\nin answer\nout text\nout olá\nin from the phone\ngate take\nout read\n\
         gate go\nout  mundo\nout finish\nout done\neof",
    );
    let mut window = home.start();
    window.start(&home);
    let site = Site::open(&mut window);
    let pass = site.pair(&mut window);

    let mut phone = site.talk(&pass);
    let Reply::Shell(shell) = phone.call(Call::Watch) else {
        panic!()
    };
    assert_eq!(shell.threads.len(), 1);
    let mut seen = phone.open(T);
    phone.fold(&mut seen, |t| !t.live.asks.is_empty());
    let ask = seen.live.asks[0].id;
    let answer = |answer| Call::Answer {
        thread: T,
        ask,
        answer,
    };
    assert_eq!(phone.call(answer(Answer::Choices(vec![]))), Reply::Done);
    let late = window.result(answer(Answer::Deny));
    assert_eq!(late.unwrap_err().code, ErrorCode::Gone);
    phone.fold(&mut seen, |t| text(t) == "olá");

    // The message leaves, and the phone never hears what became of it.
    let send = Call::Send {
        by: None,
        request: RequestId::from_u128(99),
        thread: T,
        account: AccountId(1),
        was: Prompt::default(),
        prompt: "from the phone".into(),
    };
    phone.say(&ClientMsg::Call {
        id: 1000,
        call: send.clone(),
    });
    drop(phone);
    phones(&mut window, |phones| !phones.paired[0].here);

    let mut phone = site.talk(&pass);
    let mut seen = phone.open(T);
    assert_eq!(phone.call(send.clone()), Reply::Done);
    // Only now, for a call drops what the daemon says before its answer.
    home.gate("take");
    let mine = |t: &Transcript| {
        let mine = |prompt: &Prompt| prompt.text == "from the phone";
        let read = t.page.items.iter();
        let read = read.filter(|i| matches!(&i.content, Content::User(prompt) if mine(prompt)));
        read.count() + t.live.pending.iter().filter(|p| mine(&p.prompt)).count()
    };
    phone.fold(&mut seen, |t| mine(t) == 1 && t.live.pending.is_empty());
    home.gate("go");
    phone.fold(&mut seen, |t| t.live.activity == Activity::Resting);
    assert_eq!(phone.call(send), Reply::Done);
    assert_eq!(mine(&seen), 1);
    assert_eq!(seen, phone.open(T));
    assert_eq!(seen, window.open(T));
    home.stop(true);
}

#[test]
fn the_page_itself_answers_and_sends_each_message_once() {
    let mut home = home(
        "in m1\nout begin\nout read\nout choose\nin answer\nout text\nout olá\nin from the phone\nout read\n\
         in once more\nout read\nout  **mundo**\nout finish\nout done\neof",
    );
    dictation::install(&home);
    let mut window = home.start();
    window.call(dictation::without_translator());
    window.start(&home);
    let mut seen = window.open(T);
    window.fold(&mut seen, |t| !t.live.asks.is_empty());
    let site = Site::open(&mut window);
    let ca = tempfile::NamedTempFile::new().unwrap();
    fs::write(ca.path(), &fake::localhost().cert_pem).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/phone/page.mjs");
    let mut node = Command::new("node");
    node.arg(script).arg(site.origin());
    node.arg(code(&mut window));
    node.arg(dictation::UNTRANSLATED);
    node.env("NODE_EXTRA_CA_CERTS", ca.path());
    node.stdin(Stdio::piped()).stdout(Stdio::piped());
    let log = fs::File::options().append(true).open(home.path("log"));
    let mut node = node.stderr(log.unwrap()).spawn().unwrap();
    let mut out = BufReader::new(node.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    assert_eq!(line, "sent\n", "{}", home.read("log"));

    let seen = window.ended();
    let said = |t: &Transcript| -> Vec<String> {
        let items = t.page.items.iter();
        let mine = items.filter_map(|item| match &item.content {
            Content::User(prompt) => Some(prompt.text.clone()),
            _ => None,
        });
        mine.collect()
    };
    assert_eq!(said(&seen), ["m1", "from the phone", "once more"]);
    let place = Place::Thread(T);
    assert_eq!(
        window.call(Call::Draft { place }),
        Reply::Draft(Draft::default())
    );

    // The page sends one more and sleeps before it hears of it. Meanwhile somebody at the window takes it back.
    writeln!(node.stdin.as_ref().unwrap(), "sleep").unwrap();
    let request = until(WAIT, || {
        let pending = window.open(T).live.pending;
        let failed = pending.iter().find(|p| p.state == PendingState::NotSent);
        failed.map(|p| p.request)
    });
    let turns = window.open(T).page.turns.len();
    let back = Call::TakeBack { thread: T, request };
    assert_eq!(window.call(back), Reply::Done);
    writeln!(node.stdin.as_ref().unwrap(), "wake").unwrap();
    line.clear();
    out.read_line(&mut line).unwrap();
    assert_eq!(line, "it is here again\n", "{}", home.read("log"));
    let seen = window.open(T);
    assert_eq!((seen.page.turns.len(), seen.live.pending.len()), (turns, 0));
    assert_eq!(said(&seen), ["m1", "from the phone", "once more"]);

    let paired = phones(&mut window, |phones| phones.paired.len() == 1).paired;
    let phone = paired[0].id;
    window.call(ask(PhoneCall::Forget { phone }));
    assert!(node.wait().unwrap().success(), "{}", home.read("log"));
    home.stop(true);
}
