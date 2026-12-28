mod chrome;
mod storage;

use super::*;
use bc_proto::BrowserTab;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::time::{Instant, advance};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

struct Chrome(WebSocketStream<DuplexStream>);
const TABS: Wish = Wish::Tabs { private: false };
const URL: &str = "ws://127.0.0.1:9228/devtools/browser/test";

async fn pair() -> (Connection, Chrome) {
    let (client, server) = duplex(16384);
    let (open, socket) = tokio::join!(cdp::handshake(client, URL), accept_async(server));
    (open.unwrap(), Chrome(socket.unwrap()))
}

impl Chrome {
    async fn next_any(&mut self) -> Value {
        let msg = self.0.next().await.unwrap().unwrap();
        let call: Value = serde_json::from_str(msg.to_text().unwrap()).unwrap();
        call
    }
    async fn next(&mut self, method: &str) -> Value {
        let call = self.next_any().await;
        assert_eq!(call["method"], method);
        if !method.starts_with("Target.") {
            assert!(call["sessionId"].is_string());
        }
        call
    }

    async fn send(&mut self, message: Value) {
        self.0
            .send(Message::text(message.to_string()))
            .await
            .unwrap();
    }

    async fn answer(&mut self, call: &Value, result: Value) {
        let mut msg = json!({"id":call["id"],"result":result});
        if let Some(session) = call.get("sessionId") {
            msg["sessionId"] = session.clone();
        }
        self.send(msg).await;
    }

    async fn step(&mut self, method: &str, result: Value) -> Value {
        let call = self.next(method).await;
        self.answer(&call, result).await;
        call
    }

    async fn attach(&mut self, unloaded: bool) {
        let attach = self
            .step("Target.attachToTarget", json!({"sessionId":"s"}))
            .await;
        assert_eq!(attach["params"], json!({"targetId":"t","flatten":true}));
        let enable = self.next("Inspector.enable").await;
        assert_eq!(enable["sessionId"], "s");
        self.send(json!({"sessionId":if unloaded {"s"} else {"other"},"method":"Inspector.targetCrashed"})).await;
        self.answer(&enable, json!({})).await;
    }

    async fn reload(&mut self) {
        self.attach(true).await;
        self.step(
            "Page.getNavigationHistory",
            json!({"currentIndex":1,"entries":[{"id":18},{"id":22}]}),
        )
        .await;
        let go = self.step("Page.navigateToHistoryEntry", json!({})).await;
        assert_eq!(go["params"], json!({"entryId":22}));
    }

    async fn evaluate(&mut self, measure: bool) -> Value {
        self.step(
            "Page.getFrameTree",
            json!({"frameTree":{"frame":{"id":"f"}}}),
        )
        .await;
        let world = self
            .step("Page.createIsolatedWorld", json!({"executionContextId":42}))
            .await;
        assert_eq!(world["params"]["frameId"], "f");
        assert!(world["params"]["worldName"].is_string());
        let call = self.next("Runtime.evaluate").await;
        let expression = format!("({})({measure})", include_str!("read.js"));
        assert_eq!(
            call["params"],
            json!({"contextId":42,"returnByValue":true,"expression":expression})
        );
        call
    }

    async fn script(&mut self) -> Value {
        self.evaluate(false).await
    }

    async fn measure(&mut self, length: usize) {
        let call = self.evaluate(true).await;
        self.answer(&call, json!({"result":{"value":length}})).await;
    }

    async fn finish(&mut self) {
        let call = self.script().await;
        self.answer(&call, page("done")).await;
        self.detach().await;
    }

    async fn detach(&mut self) {
        let call = self.step("Target.detachFromTarget", json!({})).await;
        assert_eq!(call["params"], json!({"sessionId":"s"}));
    }
}

fn listed(reply: Answer<Reply>) -> (Vec<BrowserTab>, usize) {
    match reply.unwrap() {
        Reply::Tabs { mut list, unsure } => {
            list.sort_by(|a, b| a.id.cmp(&b.id));
            (list, unsure)
        }
        _ => panic!(),
    }
}

fn page(text: &str) -> Value {
    json!({"result":{"value":{"title":"Story","address":"https://paper/","text":text,"html":"<main/>","part":"main"}}})
}

#[tokio::test(start_paused = true)]
async fn only_a_request_connects_and_a_refusal_is_shared() {
    let home = tempdir().unwrap();
    let mut browser = Browser::new(home.path(), Some(home.path().to_owned()));
    assert!(browser.connection.is_none());
    let (client, mut server) = duplex(4096);
    let first = browser.connect(|_| cdp::handshake(client, URL).boxed().shared());
    let later = async {
        let mut buf = [0; 4096];
        let n = server.read(&mut buf).await.unwrap();
        let request = std::str::from_utf8(&buf[..n]).unwrap().to_lowercase();
        assert!(request.starts_with("get /devtools/browser/test "));
        assert!(!request.contains("origin:"));
        advance(Duration::from_secs(120)).await;
        let second = browser.call(TABS);
        let third = browser.call(Wish::Keep("t".into()));
        server
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        tokio::join!(second, third)
    };
    let (a, (b, c)) = tokio::join!(first, later);
    for e in [a.err().unwrap(), b.unwrap_err(), c.unwrap_err()] {
        assert_eq!(
            e.message,
            "Chrome didn't allow it. Read again, and it asks once more."
        );
    }
    let (open, mut chrome) = pair().await;
    browser
        .connect(|_| async { Ok(open) }.boxed().shared())
        .await
        .unwrap();
    browser.connect(|_| panic!("another prompt")).await.unwrap();
    let (reply, _) = tokio::join!(browser.call(TABS), async {
        chrome.next("Target.getTargets").await;
        drop(chrome);
    });
    assert_eq!(
        reply.unwrap_err().message,
        "The connection to Chrome ended. Try again."
    );
    let (another, _socket) = pair().await;
    let mut asked = false;
    browser
        .connect(|_| {
            asked = true;
            async { Ok(another) }.boxed().shared()
        })
        .await
        .unwrap();
    assert!(asked);
}

#[tokio::test(start_paused = true)]
async fn leaving_ends_the_connection_after_what_still_waits() {
    let home = tempdir().unwrap();
    let mut browser = Browser::new(home.path(), Some(home.path().to_owned()));
    let (open, mut chrome) = pair().await;
    browser
        .connect(|_| async { Ok(open) }.boxed().shared())
        .await
        .unwrap();
    let list = browser.call(TABS);
    browser.leave();
    let (reply, _) = tokio::join!(
        list,
        chrome.step("Target.getTargets", json!({"targetInfos":[]}))
    );
    assert_eq!(listed(reply), (vec![], 0));
    assert!(chrome.0.next().await.is_none_or(|r| r.is_err()));
    assert!(browser.call(TABS).await.is_err());
}

#[tokio::test]
async fn missing_or_stale_port_file() {
    let dir = tempdir().unwrap();
    for stale in [false, true] {
        if stale {
            std::fs::write(
                dir.path().join("DevToolsActivePort"),
                "0\n/devtools/browser/test",
            )
            .unwrap();
        }
        let result = cdp::connect(Some(dir.path().to_owned())).await;
        assert_eq!(
            result.err().unwrap().message,
            "Can't reach Chrome. Open it and turn on remote debugging at chrome://inspect/#remote-debugging."
        );
    }
}

#[tokio::test(start_paused = true)]
async fn listing_asks_one_tab_once_and_reuses_the_socket() {
    let (connection, mut chrome) = pair().await;
    for first in [true, false] {
        let (tabs, _) = tokio::join!(connection.list(false), async {
            let call = chrome.next("Target.getTargets").await;
            assert_eq!(call["params"], json!({}));
            assert!(call.get("sessionId").is_none());
            chrome.send(json!({"id":call["id"]})).await;
            chrome.send(json!({"method":"Target.targetCreated"})).await;
            chrome.0.send(Message::text("{")).await.unwrap();
            chrome.answer(&call,json!({"targetInfos":[
                {"type":"page","title":"Café","targetId":"1","url":"a","browserContextId":"c"},
                {"type":"tab"},{"type":"iframe"},{"type":"service_worker"},{"type":"browser_ui"},
                {"type":"page","title":"","targetId":"2","url":"b","browserContextId":"c"}
            ]})).await;
            if first {
                let call = chrome
                    .step("Target.attachToTarget", json!({"sessionId":"s"}))
                    .await;
                assert_eq!(call["params"], json!({"targetId":"1","flatten":true}));
                chrome
                    .step(
                        "Page.getInstallabilityErrors",
                        json!({"installabilityErrors":[{"errorId":"no-manifest"}]}),
                    )
                    .await;
                chrome.detach().await;
            }
        });
        let (tabs, unsure) = listed(tabs);
        assert_eq!((tabs.len(), unsure), (2, 0));
        assert_eq!(
            (&*tabs[0].id, &*tabs[0].title, &*tabs[0].address),
            ("1", "Café", "a")
        );
        assert_eq!(tabs[1].id, "2");
    }
    drop(connection);
    assert!(chrome.0.next().await.is_none_or(|r| r.is_err()));
}

/// What Chrome says of these windows, and which tabs it was asked about.
async fn windows(
    chrome: &mut Chrome,
    list: impl Future<Output = Answer<Reply>>,
) -> (Answer<Reply>, Vec<String>) {
    let targets: Vec<_> = [
        ("1", "regular"),
        ("2", "regular"),
        ("3", "private"),
        ("4", "private with a stuck tab"),
        ("5", "private with a stuck tab"),
        ("6", "stuck"),
    ]
    .iter()
    .map(|(id, context)| json!({"type":"page","title":"","url":"","targetId":id,"browserContextId":context}))
    .collect();
    tokio::pin!(list);
    let mut asked = vec![];
    let mut open = 0;
    let reply = loop {
        let call = tokio::select! {
            reply = &mut list => break reply,
            call = chrome.next_any() => call,
        };
        let result = match call["method"].as_str().unwrap() {
            "Target.getTargets" => json!({"targetInfos":targets}),
            "Target.attachToTarget" => {
                open += 1;
                json!({"sessionId":call["params"]["targetId"]})
            }
            "Target.detachFromTarget" => {
                open -= 1;
                json!({})
            }
            "Page.getInstallabilityErrors" => {
                let id = call["sessionId"].as_str().unwrap();
                asked.push(id.to_owned());
                match id {
                    "1" => json!({"installabilityErrors":[{"errorId":"no-manifest"}]}),
                    "3" | "5" => {
                        json!({"installabilityErrors":[{"errorId":"no-manifest"},{"errorId":"in-incognito"}]})
                    }
                    _ => continue,
                }
            }
            method => panic!("{method}"),
        };
        chrome.answer(&call, result).await;
    };
    assert_eq!(open, 0);
    asked.sort();
    (reply, asked)
}

#[tokio::test(start_paused = true)]
async fn private_windows_are_left_out_and_stuck_ones_counted() {
    let (connection, mut chrome) = pair().await;
    for expected in [&["1", "3", "4", "5", "6"][..], &["6"]] {
        let start = Instant::now();
        let (reply, asked) = windows(&mut chrome, connection.list(false)).await;
        let (list, unsure) = listed(reply);
        let ids: Vec<_> = list.iter().map(|tab| &*tab.id).collect();
        assert_eq!((&ids[..], unsure), (&["1", "2"][..], 1));
        assert_eq!(asked, expected);
        assert_eq!(start.elapsed(), Duration::from_secs(2));
    }
    let (reply, asked) = windows(&mut chrome, connection.list(true)).await;
    let (list, unsure) = listed(reply);
    assert_eq!((list.len(), unsure, asked.len()), (6, 0, 0));
}

#[tokio::test(start_paused = true)]
async fn a_page_that_moves_on_while_it_is_asked_is_asked_again() {
    let moved = "manifest-location-changed";
    for (answers, tabs) in [
        // An app that can be installed.
        (&[(&[][..], "a"), (&[], "a")][..], 1),
        (&[(&[], "a"), (&[], "b"), (&[], "b")], 1),
        (&[(&[moved], "a"), (&["no-manifest"], "")], 1),
        (&[(&[], "a"), (&["in-incognito", "no-manifest"], "")], 0),
        (
            &[
                (&[moved], "a"),
                (&[moved], "a"),
                (&[], "b"),
                (&["in-incognito"], ""),
            ],
            0,
        ),
    ] {
        let (connection, mut chrome) = pair().await;
        let (reply, _) = tokio::join!(connection.list(false), async {
            let page =
                json!({"type":"page","title":"","url":"","targetId":"1","browserContextId":"c"});
            chrome
                .step("Target.getTargets", json!({"targetInfos":[page]}))
                .await;
            chrome
                .step("Target.attachToTarget", json!({"sessionId":"s"}))
                .await;
            for (errors, page) in answers {
                let errors: Vec<_> = errors.iter().map(|id| json!({"errorId":id})).collect();
                chrome
                    .step(
                        "Page.getInstallabilityErrors",
                        json!({"installabilityErrors":errors}),
                    )
                    .await;
                if !page.is_empty() {
                    let frame = json!({"id":"f","loaderId":page});
                    chrome
                        .step("Page.getFrameTree", json!({"frameTree":{"frame":frame}}))
                        .await;
                }
            }
            chrome.detach().await;
        });
        let (list, unsure) = listed(reply);
        assert_eq!((list.len(), unsure), (tabs, 0), "{answers:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn chrome_that_ends_while_it_is_asked_gives_no_list() {
    let (connection, mut chrome) = pair().await;
    let (reply, _) = tokio::join!(connection.list(false), async {
        let page = json!({"type":"page","title":"","url":"","targetId":"1","browserContextId":"c"});
        chrome
            .step("Target.getTargets", json!({"targetInfos":[page]}))
            .await;
        chrome.next("Target.attachToTarget").await;
        drop(chrome);
    });
    assert_eq!(reply.unwrap_err().message, ENDED);
}

#[tokio::test(start_paused = true)]
async fn missing_target_and_late_answers() {
    let (connection, mut chrome) = pair().await;
    let (result, _) = tokio::join!(connection.read("gone"), async {
        let call = chrome.next("Target.attachToTarget").await;
        chrome
            .send(json!({"id":call["id"],"error":{"message":"No target with given id found"}}))
            .await;
    });
    assert_eq!(
        result.err().unwrap().message,
        "This tab is no longer there. Read the list again."
    );
    let start = Instant::now();
    let (result, first) = tokio::join!(connection.list(false), chrome.next("Target.getTargets"));
    assert_eq!(
        result.unwrap_err().message,
        "The page doesn't answer. Look at it in Chrome."
    );
    assert_eq!(start.elapsed(), Duration::from_secs(5));
    let (result, _) = tokio::join!(connection.list(false), async {
        chrome.answer(&first, json!({})).await;
        chrome
            .step("Target.getTargets", json!({"targetInfos":[]}))
            .await;
    });
    assert_eq!(listed(result), (vec![], 0));
}

#[tokio::test(start_paused = true)]
async fn loaded_pages_always_detach_even_on_failure_and_never_reload() {
    let (connection, mut chrome) = pair().await;
    let slow = "The page doesn't answer. Look at it in Chrome.";
    for (response, reason) in [
        (Some(page("good")), ""),
        (Some(page(" \n")), "The page has no text to read."),
        (
            Some(json!({"result":{"value":{"large":true}}})),
            "The page is too large. Select a part of it, and only that is read.",
        ),
        (Some(json!({"exceptionDetails":{}})), slow),
        (None, slow),
    ] {
        let (result, _) = tokio::join!(connection.read("t"), async {
            chrome.attach(false).await;
            let call = chrome.script().await;
            let start = Instant::now();
            if let Some(answer) = response {
                chrome.answer(&call, answer).await;
            }
            chrome.detach().await;
            if reason == slow && start.elapsed() > Duration::ZERO {
                assert_eq!(start.elapsed(), Duration::from_secs(10));
            }
        });
        if reason.is_empty() {
            assert_eq!(result.unwrap().text, "good");
        } else {
            assert_eq!(result.err().unwrap().message, reason);
        }
    }
    let (result, _) = tokio::join!(connection.read("t"), async {
        chrome.attach(false).await;
        chrome.step("Page.getFrameTree", json!({})).await;
        chrome.detach().await;
    });
    assert!(result.is_err());
}

#[tokio::test(start_paused = true)]
async fn an_unloaded_page_keeps_its_history_and_gets_time_to_settle() {
    let (connection, mut chrome) = pair().await;
    for changes in [false, true] {
        let (result, elapsed) = tokio::join!(connection.read("t"), async {
            chrome.reload().await;
            let start = Instant::now();
            if changes {
                for length in 1..80 {
                    chrome.measure(length).await;
                }
            } else {
                for length in [0; 3].into_iter().chain([20; 5]).chain([25; 9]) {
                    chrome.measure(length).await;
                }
            }
            chrome.finish().await;
            start.elapsed()
        });
        assert_eq!(result.unwrap().text, "done");
        assert_eq!(
            elapsed,
            Duration::from_millis(if changes { 20000 } else { 4250 })
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_or_failed_measurement_restarts_the_settling_time() {
    let (connection, mut chrome) = pair().await;
    for answer in [false, true] {
        let (result, elapsed) = tokio::join!(connection.read("t"), async {
            chrome.reload().await;
            chrome.measure(10).await;
            let call = chrome.evaluate(true).await;
            let start = Instant::now();
            if answer {
                chrome
                    .send(
                        json!({"id":call["id"],"sessionId":"s","error":{"message":"Context lost"}}),
                    )
                    .await;
            }
            for _ in 0..9 {
                chrome.measure(10).await;
            }
            chrome.finish().await;
            start.elapsed()
        });
        assert_eq!(result.unwrap().text, "done");
        assert_eq!(
            elapsed,
            Duration::from_millis(if answer { 2250 } else { 7250 })
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_session_ends_the_read_immediately() {
    let (connection, mut chrome) = pair().await;
    for unloaded in [false, true] {
        let (result, elapsed) = tokio::join!(connection.read("t"), async {
            if unloaded {
                chrome.reload().await;
            } else {
                chrome.attach(false).await;
            }
            let call = chrome.next("Page.getFrameTree").await;
            let start = Instant::now();
            chrome.send(json!({"id":call["id"],"error":{"code":-32001,"message":"Session with given id not found."}})).await;
            chrome.detach().await;
            start.elapsed()
        });
        assert_eq!(result.err().unwrap(), fault(GONE));
        assert_eq!(elapsed, Duration::ZERO);
    }
}

#[tokio::test(start_paused = true)]
async fn a_broken_connection_ends_the_wait_immediately() {
    let (connection, mut chrome) = pair().await;
    let start = Instant::now();
    let (result, _) = tokio::join!(connection.read("t"), async {
        chrome.reload().await;
        chrome.next("Page.getFrameTree").await;
        drop(chrome);
    });
    assert_eq!(result.err().unwrap(), fault(ENDED));
    assert_eq!(start.elapsed(), Duration::from_millis(250));
}

#[tokio::test(start_paused = true)]
async fn a_failed_detach_keeps_the_page() {
    let (connection, mut chrome) = pair().await;
    let (result, _) = tokio::join!(connection.read("t"), async {
        chrome.attach(false).await;
        let call = chrome.script().await;
        chrome.answer(&call, page("done")).await;
        let detach = chrome.next("Target.detachFromTarget").await;
        chrome
            .send(json!({"id":detach["id"],"error":{"message":"Session closed"}}))
            .await;
    });
    assert_eq!(result.unwrap().text, "done");
}

#[tokio::test(start_paused = true)]
async fn command_failures_after_attach_still_detach() {
    let (connection, mut chrome) = pair().await;
    for failed in [
        "Inspector.enable",
        "Page.getNavigationHistory",
        "Page.navigateToHistoryEntry",
        "Page.getFrameTree",
        "Page.createIsolatedWorld",
    ] {
        let (result, ()) = tokio::join!(connection.read("t"), async {
            chrome
                .step("Target.attachToTarget", json!({"sessionId":"s"}))
                .await;
            let unloaded = matches!(
                failed,
                "Page.getNavigationHistory" | "Page.navigateToHistoryEntry"
            );
            if failed != "Inspector.enable" {
                let enable = chrome.next("Inspector.enable").await;
                if unloaded {
                    chrome
                        .send(json!({"sessionId":"s","method":"Inspector.targetCrashed"}))
                        .await;
                }
                chrome.answer(&enable, json!({})).await;
            }
            if failed == "Page.navigateToHistoryEntry" {
                chrome
                    .step(
                        "Page.getNavigationHistory",
                        json!({"currentIndex":0,"entries":[{"id":12}]}),
                    )
                    .await;
            }
            if failed == "Page.createIsolatedWorld" {
                chrome
                    .step(
                        "Page.getFrameTree",
                        json!({"frameTree":{"frame":{"id":"f"}}}),
                    )
                    .await;
            }
            let command = chrome.next(failed).await;
            chrome.send(json!({"id":command["id"],"sessionId":"s","error":{"message":"private page details"}})).await;
            chrome.detach().await;
        });
        assert_eq!(result.err().unwrap().message, SLOW);
    }
}
