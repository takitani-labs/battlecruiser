use super::{Answer, EMPTY, ENDED, GONE, LARGE, SLOW, cdp::Connection, fault};
use crate::links::sync::ImportedLink;
use bc_proto::{BrowserTab, Reply};
use futures_util::future::join_all;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout};

#[derive(Deserialize)]
pub struct Page {
    pub part: Part,
    pub title: String,
    pub address: String,
    pub text: String,
    pub html: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Main,
    Page,
    Selection,
}

fn invalid() -> bc_proto::CallError {
    fault(SLOW)
}

impl Connection {
    pub async fn list(&self, with_private: bool) -> Answer<Reply> {
        let mut targets = self.command(None, "Target.getTargets", json!({})).await?;
        let mut windows: HashMap<String, Vec<BrowserTab>> = HashMap::new();
        for target in targets["targetInfos"].as_array_mut().ok_or_else(invalid)? {
            if target["type"] != "page" {
                continue;
            }
            let mut field = |name: &str| match target.get_mut(name).map(Value::take) {
                Some(Value::String(s)) => Ok(s),
                _ => Err(invalid()),
            };
            let tab = BrowserTab {
                id: field("targetId")?,
                title: field("title")?,
                address: field("url")?,
            };
            windows
                .entry(field("browserContextId")?)
                .or_default()
                .push(tab);
        }
        if with_private {
            let list = windows.into_values().flatten().collect();
            return Ok(Reply::Tabs { list, unsure: 0 });
        }
        let private = windows
            .iter()
            .map(|(context, tabs)| self.are_private(context, tabs));
        let private = join_all(private).await;
        let (mut list, mut unsure) = (Vec::new(), 0);
        for (tabs, private) in windows.into_values().zip(private) {
            match private? {
                Some(true) => {}
                Some(false) => list.extend(tabs),
                None => unsure += tabs.len(),
            }
        }
        Ok(Reply::Tabs { list, unsure })
    }

    /// Any tab can tell for all windows of its context. One that is stuck does not answer, so a few get asked.
    async fn are_private(&self, context: &str, tabs: &[BrowserTab]) -> Answer<Option<bool>> {
        let known = || self.private.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(private) = known().get(context) {
            return Ok(Some(*private));
        }
        for tab in tabs.iter().take(5) {
            match self.is_private(&tab.id).await {
                Ok(private) => {
                    known().insert(context.to_owned(), private);
                    return Ok(Some(private));
                }
                Err(error) if error.message == ENDED => return Err(error),
                Err(_) => {}
            }
        }
        Ok(None)
    }

    async fn is_private(&self, id: &str) -> Answer<bool> {
        let session = self.attach(id).await?;
        let answer = timeout(Duration::from_secs(2), self.in_private(&session)).await;
        self.detach(&session).await;
        answer.map_err(|_| invalid())?
    }

    /// Whether a page could be installed is the only thing in which Chrome tells a private window, or that of a guest.
    /// If the page moves on meanwhile, the answer has nothing in it, or only that the manifest changed.
    async fn in_private(&self, session: &str) -> Answer<bool> {
        let call = |method| self.command(Some(session), method, json!({}));
        let mut before = None;
        loop {
            let mut answer = call("Page.getInstallabilityErrors").await?;
            let Value::Array(errors) = answer["installabilityErrors"].take() else {
                return Err(invalid());
            };
            if errors.iter().any(|e| e["errorId"] == "in-incognito") {
                return Ok(true);
            }
            if errors
                .iter()
                .any(|e| e["errorId"] != "manifest-location-changed")
            {
                return Ok(false);
            }
            // An app that can be installed has no errors either. Then the page is still the same one.
            let mut tree = call("Page.getFrameTree").await?;
            let page = tree["frameTree"]["frame"]["loaderId"].take();
            if !page.is_string() {
                return Err(invalid());
            }
            if errors.is_empty() && before.as_ref() == Some(&page) {
                return Ok(false);
            }
            before = Some(page);
        }
    }

    pub async fn read(&self, id: &str) -> Answer<Page> {
        let session = self.attach(id).await?;
        let page = self.attached(&session).await;
        self.detach(&session).await;
        page
    }

    async fn attach(&self, id: &str) -> Answer<String> {
        let mut attached = self
            .command(
                None,
                "Target.attachToTarget",
                json!({"targetId":id,"flatten":true}),
            )
            .await?;
        match attached["sessionId"].take() {
            Value::String(session) => Ok(session),
            _ => Err(invalid()),
        }
    }

    async fn detach(&self, session: &str) {
        let _ = self
            .command(
                None,
                "Target.detachFromTarget",
                json!({"sessionId":session}),
            )
            .await;
    }

    async fn attached(&self, session: &str) -> Answer<Page> {
        let call = |method, params| self.command(Some(session), method, params);
        if call("Inspector.enable", json!({})).await? == true {
            let history = call("Page.getNavigationHistory", json!({})).await?;
            let index = history["currentIndex"].as_u64().ok_or_else(invalid)?;
            let entry = history["entries"]
                .get(index as usize)
                .and_then(|e| e["id"].as_i64())
                .ok_or_else(invalid)?;
            call("Page.navigateToHistoryEntry", json!({"entryId":entry})).await?;
            if let Ok(result) = timeout(Duration::from_secs(20), self.settle(session)).await {
                result?;
            }
        }
        let value = self.evaluate(session, false).await?;
        if value["large"] == true {
            return Err(fault(LARGE));
        }
        let page: Page = serde_json::from_value(value).map_err(|_| invalid())?;
        if page.text.trim().is_empty() {
            return Err(fault(EMPTY));
        }
        Ok(page)
    }

    pub(super) async fn evaluate(&self, session: &str, measure: bool) -> Answer<Value> {
        let call = |method, params| self.command(Some(session), method, params);
        let tree = call("Page.getFrameTree", json!({})).await?;
        let frame = tree["frameTree"]["frame"]["id"]
            .as_str()
            .ok_or_else(invalid)?;
        let world = call(
            "Page.createIsolatedWorld",
            json!({"frameId":frame,"worldName":"Battlecruiser"}),
        )
        .await?;
        let context = world["executionContextId"].as_i64().ok_or_else(invalid)?;
        let mut result = call(
            "Runtime.evaluate",
            json!({
                "expression":format!("({})({measure})", include_str!("read.js")),
                "contextId":context, "returnByValue":true
            }),
        )
        .await?;
        if result.get("exceptionDetails").is_some() {
            return Err(invalid());
        }
        result
            .pointer_mut("/result/value")
            .map(Value::take)
            .ok_or_else(invalid)
    }

    async fn settle(&self, session: &str) -> Answer<()> {
        let mut length = 0;
        let mut since = Instant::now();
        loop {
            sleep(Duration::from_millis(250)).await;
            let probe = self.evaluate(session, true);
            let now = match timeout(Duration::from_secs(5), probe).await {
                Ok(Ok(value)) => value.as_u64().unwrap_or_default(),
                Ok(Err(error)) if matches!(error.message.as_str(), ENDED | GONE) => {
                    return Err(error);
                }
                _ => 0,
            };
            if length != now {
                length = now;
                since = Instant::now();
            } else if now > 0 && since.elapsed() >= Duration::from_secs(2) {
                return Ok(());
            }
        }
    }

    /// Reads X bookmarks from `x.com/i/bookmarks` using an open tab or a temporary background tab.
    pub async fn bookmarks(&self, max_items: u32) -> Answer<Vec<ImportedLink>> {
        let max_items = max_items.clamp(1, 500) as usize;
        let targets = self.command(None, "Target.getTargets", json!({})).await?;
        let existing = targets["targetInfos"].as_array().and_then(|list| {
            list.iter().find_map(|t| {
                let url = t["url"].as_str()?;
                let is_page = t["type"].as_str() == Some("page");
                let is_bm =
                    url.contains("x.com/i/bookmarks") || url.contains("twitter.com/i/bookmarks");
                (is_page && is_bm).then(|| t["targetId"].as_str().map(str::to_owned))?
            })
        });

        let (target_id, created) = if let Some(id) = existing {
            (id, false)
        } else {
            let mut created = self
                .command(
                    None,
                    "Target.createTarget",
                    json!({
                        "url": "https://x.com/i/bookmarks",
                        "background": true
                    }),
                )
                .await?;
            let Some(id) = created["targetId"].take().as_str().map(str::to_owned) else {
                return Err(fault("Chrome could not open x.com/i/bookmarks."));
            };
            (id, true)
        };

        let result = self
            .read_bookmarks_target(&target_id, created, max_items)
            .await;
        if created {
            let _ = self
                .command(None, "Target.closeTarget", json!({"targetId": target_id}))
                .await;
        }
        result
    }

    async fn read_bookmarks_target(
        &self,
        target_id: &str,
        created: bool,
        max_items: usize,
    ) -> Answer<Vec<ImportedLink>> {
        let session = self.attach(target_id).await?;
        if created {
            // Give the background tab a real viewport and focus so X's SPA hydrates without throttling.
            let _ = self.command(Some(&session), "Page.enable", json!({})).await;
            let _ = self
                .command(
                    Some(&session),
                    "Emulation.setDeviceMetricsOverride",
                    json!({
                        "width": 1280,
                        "height": 1000,
                        "deviceScaleFactor": 1,
                        "mobile": false
                    }),
                )
                .await;
            let _ = self
                .command(
                    Some(&session),
                    "Emulation.setFocusEmulationEnabled",
                    json!({"enabled": true}),
                )
                .await;
        }
        let result = self.collect_bookmarks(&session, max_items).await;
        self.detach(&session).await;
        result
    }

    async fn collect_bookmarks(
        &self,
        session: &str,
        max_items: usize,
    ) -> Answer<Vec<ImportedLink>> {
        let start = Instant::now();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut stale = 0u8;
        let mut scrolled = 0u8;

        loop {
            let snapshot = self.eval_bookmarks(session).await;
            let value = match snapshot {
                Ok(v) => v,
                Err(error) if error.message == ENDED || error.message == GONE => return Err(error),
                Err(_) if start.elapsed() < Duration::from_secs(25) => {
                    sleep(Duration::from_millis(500)).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            match value["state"].as_str().unwrap_or("loading") {
                "login" => {
                    return Err(fault(
                        "Sign in to x.com in Chrome first, then sync bookmarks again.",
                    ));
                }
                "empty" => return Ok(vec![]),
                "loading" => {
                    if start.elapsed() >= Duration::from_secs(25) {
                        let at = value["href"].as_str().unwrap_or("");
                        let msg = if at.is_empty() {
                            "x.com/i/bookmarks did not finish loading in Chrome.".into()
                        } else {
                            format!("x.com/i/bookmarks did not finish loading in Chrome ({at}).")
                        };
                        return Err(fault(&msg));
                    }
                    sleep(Duration::from_millis(500)).await;
                    continue;
                }
                _ => {}
            }
            let before = out.len();
            if let Some(items) = value["items"].as_array() {
                for raw in items {
                    let Some(url) = raw["url"].as_str() else {
                        continue;
                    };
                    if !seen.insert(url.to_owned()) {
                        continue;
                    }
                    let expanded = raw["expanded_urls"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    out.push(ImportedLink {
                        url: url.to_owned(),
                        title: raw["title"].as_str().unwrap_or("").to_owned(),
                        author: raw["author"].as_str().unwrap_or("").to_owned(),
                        body: raw["body"].as_str().unwrap_or("").to_owned(),
                        expanded_urls: expanded,
                        note: String::new(),
                        created_at: raw["created_at"].as_i64(),
                        needs_enrich: raw["needs_enrich"].as_bool().unwrap_or(false),
                    });
                    if out.len() >= max_items {
                        return Ok(out);
                    }
                }
            }
            if out.len() == before {
                stale += 1;
                if stale >= 3 {
                    return Ok(out);
                }
            } else {
                stale = 0;
            }
            if scrolled >= 12 || start.elapsed() >= Duration::from_secs(25) {
                return Ok(out);
            }
            scrolled += 1;
            let _ = self
                .command(
                    Some(session),
                    "Runtime.evaluate",
                    json!({
                        "expression": "window.scrollBy(0, Math.max(window.innerHeight * 0.9, 800))",
                        "returnByValue": false
                    }),
                )
                .await;
            sleep(Duration::from_millis(800)).await;
        }
    }

    async fn eval_bookmarks(&self, session: &str) -> Answer<Value> {
        let mut result = self
            .command(
                Some(session),
                "Runtime.evaluate",
                json!({
                    "expression": include_str!("bookmarks.js"),
                    "returnByValue": true
                }),
            )
            .await?;
        if result.get("exceptionDetails").is_some() {
            return Err(invalid());
        }
        result
            .pointer_mut("/result/value")
            .map(Value::take)
            .ok_or_else(invalid)
    }
}
