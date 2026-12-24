use super::*;

#[test]
fn a_phone_follows_answers_and_sends_a_message_once() {
    let mut home = Home::new(
        "in m1\nout begin\nout read\nout ask\nin answer\nout text\nout olá\nin from the phone\nout read\n\
         gate go\nout  mundo\nout finish\nout done\neof",
    );
    let mut window = home.start();
    window.start(&home);
    let site = Site::open(&mut window);
    let cookie = site.pair(&mut window);

    let mut phone = site.talk(&cookie);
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

    let mut phone = site.talk(&cookie);
    let mut seen = phone.open(T);
    assert_eq!(phone.call(send.clone()), Reply::Done);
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
