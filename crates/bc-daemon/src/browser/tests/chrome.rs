use super::*;
use std::fs;
use std::process::Stdio;
use tokio::process::Command;
use tokio::time::{sleep, timeout};

#[tokio::test]
#[ignore = "Starts TEST_CHROME headless with a temporary profile"]
async fn the_isolated_script_in_chrome() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("story.html");
    fs::write(
        &path,
        r#"<!doctype html><title>Story</title><body>Aside<main>News</main>
        <script>Array.prototype.map = null; document.querySelectorAll = null;</script>"#,
    )
    .unwrap();
    let mut child = Command::new(std::env::var_os("TEST_CHROME").unwrap())
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_CACHE_HOME", root)
        .arg(format!("--user-data-dir={}", root.display()))
        .args([
            "--headless",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-gpu",
            "--remote-debugging-port=0",
        ])
        .arg(format!("file://{}", path.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let open = timeout(Duration::from_secs(15), async {
        loop {
            assert!(child.try_wait().unwrap().is_none(), "Chrome exited");
            if let Ok(open) = cdp::connect(Some(root.to_owned())).await {
                break open;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let id = timeout(Duration::from_secs(10), async {
        loop {
            let (tabs, _) = listed(open.list(false).await);
            if let Some(tab) = tabs.into_iter().find(|t| t.title == "Story") {
                break tab.id;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    // Asked while they load, when Chrome drops what it was looking up.
    for _ in 0..20 {
        let made = open
            .command(None, "Target.createBrowserContext", json!({}))
            .await
            .unwrap();
        open.command(
            None,
            "Target.createTarget",
            json!({
                "url":format!("file://{}", path.display()),
                "browserContextId":made["browserContextId"]
            }),
        )
        .await
        .unwrap();
        let (tabs, unsure) = listed(open.list(false).await);
        assert_eq!((tabs.len(), unsure), (1, 0));
    }
    assert_eq!(listed(open.list(true).await).0.len(), 21);
    assert_eq!(open.private.lock().unwrap().len(), 21);
    let result = open.read(&id).await.unwrap();
    assert!(matches!(result.part, read::Part::Main));
    assert_eq!(result.text, "News");
    assert!(result.html.contains("Aside"));
    let attached = open
        .command(
            None,
            "Target.attachToTarget",
            json!({"targetId":id,"flatten":true}),
        )
        .await
        .unwrap();
    let session = attached["sessionId"].as_str().unwrap();
    let setup = |expression: &'static str| {
        open.command(
            Some(session),
            "Runtime.evaluate",
            json!({"expression":expression,"awaitPromise":true}),
        )
    };
    setup(
        r#"new Promise(resolve => {
        document.body.innerHTML = 'All<iframe srcdoc="Inside"></iframe>';
        document.querySelector("iframe").onload = () => resolve(true);
    })"#,
    )
    .await
    .unwrap();
    let result = open.read(&id).await.unwrap();
    assert!(matches!(result.part, read::Part::Page));
    assert_eq!(result.text.trim(), "All\n\nInside");
    assert_eq!(
        open.evaluate(session, true).await.unwrap(),
        "All\n\nInside".len()
    );
    setup("const d = frames[0].document; d.getSelection().selectAllChildren(d.body)")
        .await
        .unwrap();
    let result = open.read(&id).await.unwrap();
    assert!(matches!(result.part, read::Part::Selection));
    assert_eq!(
        (result.text.as_str(), result.html.as_str()),
        ("Inside", "Inside")
    );
    setup("document.body.textContent = '🦀'.slice(0,1); getSelection().selectAllChildren(document.body)").await.unwrap();
    let result = open.read(&id).await.unwrap();
    assert_eq!(result.text, "�");
    assert_eq!(result.html, "�");
    setup("document.body.innerHTML = ''").await.unwrap();
    assert_eq!(open.read(&id).await.err().unwrap().message, EMPTY);
    child.kill().await.unwrap();
}
