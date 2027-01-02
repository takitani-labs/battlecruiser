use super::*;
use serde_json::{Value, json};
use std::net::TcpListener;
use tungstenite::Message;

#[test]
fn only_the_agent_gets_the_page() {
    let mut home = Home::new("");
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut cmd = home.command();
    cmd.env(home::CHROME_VAR, home.path(""));
    let mut window = home.spawn(cmd);
    let project = window.project(&home);
    home.write(
        "DevToolsActivePort",
        &format!("{port}\n/devtools/browser/test"),
    );
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    window.request(Call::Tabs);
    let (stream, _) = until(WAIT, || listener.accept().ok());
    // On a Mac it takes this from the listener.
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut chrome = tungstenite::accept(stream).unwrap();
    let mut reply = |method: &str, result: Value| {
        let msg = chrome.read().unwrap();
        let call: Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
        assert_eq!(call["method"], method);
        let mut answer = json!({"id":call["id"],"result":result});
        if let Some(session) = call.get("sessionId") {
            answer["sessionId"] = session.clone();
        }
        chrome.send(Message::text(answer.to_string())).unwrap();
    };
    reply(
        "Target.getTargets",
        json!({"targetInfos":[
            {"type":"page","title":"Private report","targetId":"t","url":"https://paper/","browserContextId":"c"}
        ]}),
    );
    reply("Target.attachToTarget", json!({"sessionId":"s"}));
    reply(
        "Page.getInstallabilityErrors",
        json!({"installabilityErrors":[{"errorId":"no-manifest"}]}),
    );
    reply("Target.detachFromTarget", json!({}));
    let ServerMsg::Reply {
        result: Ok(Reply::Tabs { list, .. }),
        ..
    } = window.message()
    else {
        panic!()
    };
    assert_eq!(list.len(), 1);
    window.request(Call::KeepTab {
        id: list[0].id.clone(),
    });
    reply("Target.attachToTarget", json!({"sessionId":"s"}));
    reply("Inspector.enable", json!({}));
    reply(
        "Page.getFrameTree",
        json!({"frameTree":{"frame":{"id":"f"}}}),
    );
    reply("Page.createIsolatedWorld", json!({"executionContextId":9}));
    reply(
        "Runtime.evaluate",
        json!({"result":{"value":{
            "title":"Private report","address":"https://paper/","part":"main",
            "text":"Private words","html":"<main>Private words</main>"
        }}}),
    );
    reply("Target.detachFromTarget", json!({}));
    let ServerMsg::Reply {
        result: Ok(Reply::Tab(mark)),
        ..
    } = window.message()
    else {
        panic!()
    };
    assert_eq!(mark, "[Tab #1 Private report]");
    home.write(
        "a/script",
        &format!(
            "in Read [Tab #1]
in
partial 500
in
partial 100
in # Private report
in
in https://paper/
in
in The main part of the page. The HTML of the whole page is in {}.
in
in Private words
partial 100
out begin
out read
out done
eof",
            home.path("state/tabs/1.html").display()
        ),
    );
    let prompt = Prompt::from(format!("Read {mark}"));
    assert_eq!(
        window.call(Call::Start {
            request: RequestId::from_u128(1),
            project,
            config: config(1),
            was: Prompt::default(),
            prompt: prompt.clone(),
            worktree: false,
            approach: None,
        }),
        Reply::Thread(T)
    );
    let t = window.ended();
    assert_eq!(t.page.items[0].content, Content::User(prompt));
    assert_eq!(
        t.page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Completed
    );
    let switch = Call::Switch {
        feature: Feature::BrowserTabs,
        on: false,
        stop: false,
    };
    assert_eq!(window.call(switch), Reply::Done);
    assert!(chrome.read().is_err());
    assert!(home.path("state/tabs/1.md").exists());
    home.stop(true);
    let log = home.read("log");
    for private in ["Private report", "https://paper/", "Private words"] {
        assert!(!log.contains(private));
    }
}

#[test]
fn an_unreadable_copy_leaves_the_message_unsent() {
    let mut home = Home::new("in m1\nout begin\nout read\nout done\neof");
    let mut window = home.start();
    window.start(&home);
    window.ended();
    fs::create_dir_all(home.path("state/tabs/9.md")).unwrap();
    let prompt = Prompt::from("[Tab #9 secret]");
    window.call(Call::Send {
        by: None,
        request: RequestId::from_u128(2),
        thread: T,
        account: AccountId(1),
        was: Prompt::default(),
        prompt: prompt.clone(),
    });
    let t = window.ended();
    assert_eq!(t.live.pending[0].state, PendingState::NotSent);
    assert_eq!(t.live.pending[0].prompt, prompt);
    home.stop(true);
    let log = home.read("log");
    assert!(log.contains("tab #9") && !log.contains("secret"));
}

#[test]
fn unknown_marks_are_ordinary_words() {
    let mut home = Home::new("in [Tab #5 unknown] [Tab #1]\nout begin\nout read\nout done\neof");
    let mut window = home.start();
    let project = window.project(&home);
    window.call(Call::Start {
        request: RequestId::from_u128(1),
        project,
        config: config(1),
        was: Prompt::default(),
        prompt: "[Tab #5 unknown] [Tab #1]".into(),
        worktree: false,
        approach: None,
    });
    assert_eq!(
        window.ended().page.turns[0].end.as_ref().unwrap().outcome,
        Outcome::Completed
    );
    home.stop(true);
}
