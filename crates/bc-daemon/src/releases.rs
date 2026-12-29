use crate::core::Input;
use crate::https;
use crate::hub::Sender;
use anyhow::{Context, Result, ensure};
use bc_proto::Release;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::{Request, StatusCode, Uri, body::Body as _};
use serde_json::Value;
use std::cmp::Reverse;
use std::time::{Duration, SystemTime};
use tokio::time::{sleep, timeout};

// The repository keeps its ID when it moves or changes name.
const PATH: &str = "/repositories/1509540045/releases?per_page=100";
const LIMIT: usize = 4 * 1024 * 1024;
const HOUR: Duration = Duration::from_secs(3600);

/// For tests: no setting leads here.
#[derive(Clone)]
pub struct Place {
    pub address: String,
    pub first: Duration,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            address: "api.github.com".into(),
            first: Duration::from_secs(10),
        }
    }
}

fn release(entry: &Value) -> Option<Release> {
    if entry.get("draft")?.as_bool()? || entry.get("prerelease")?.as_bool()? {
        return None;
    }
    let version = entry
        .get("tag_name")?
        .as_str()?
        .strip_prefix('v')?
        .parse()
        .ok()?;
    let notes = match entry.get("body")? {
        Value::Null => String::new(),
        Value::String(s) => s.replace("\r\n", "\n"),
        _ => return None,
    };
    Some(Release { version, notes })
}

fn read(bytes: &[u8]) -> Result<Vec<Release>> {
    let entries: Vec<Value> = serde_json::from_slice(bytes)?;
    let mut list: Vec<_> = entries.iter().filter_map(release).collect();
    list.sort_by_key(|r| Reverse(r.version));
    Ok(list)
}

async fn ask(address: &str) -> Result<Vec<Release>> {
    let uri: Uri = format!("https://{address}{PATH}").parse()?;
    let (mut sender, _driver) = https::connect(&uri).await?;
    let request = Request::get(PATH)
        .header("host", https::host_header(&uri)?)
        .header("user-agent", "battlecruiser")
        .header("accept", "application/vnd.github+json")
        .body(Full::default())?;
    let response = sender.send_request(request).await?;
    ensure!(
        response.status() == StatusCode::OK,
        "HTTP {}",
        response.status()
    );
    let body = response.into_body();
    ensure!(
        body.size_hint().lower() <= LIMIT as u64,
        "Answer over 4 MiB"
    );
    let bytes = Limited::new(body, LIMIT)
        .collect()
        .await
        .map_err(anyhow::Error::from_boxed)?
        .to_bytes();
    read(&bytes)
}

fn due(last: Option<SystemTime>, now: SystemTime) -> bool {
    last.and_then(|then| now.duration_since(then).ok())
        .is_none_or(|elapsed| elapsed >= 24 * HOUR)
}

pub(crate) async fn run(place: Place, hub: Sender) {
    sleep(place.first).await;
    let mut last = None;
    let mut failed = false;
    loop {
        if due(last, SystemTime::now()) {
            let answer = timeout(Duration::from_secs(30), ask(&place.address))
                .await
                .context("Timed out after 30 seconds")
                .and_then(|r| r);
            match answer {
                Ok(list) => {
                    failed = false;
                    last = Some(SystemTime::now());
                    if hub.send(Input::Releases(list).into()).await.is_err() {
                        return;
                    }
                }
                Err(e) => {
                    last = None;
                    if !failed {
                        log!("Checking for new versions failed: {e:#}");
                        failed = true;
                    }
                }
            }
        }
        // Timers pause while the computer sleeps, so check the clock every hour.
        sleep(HOUR).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::Version;
    use serde_json::json;

    #[test]
    fn only_published_versions_in_version_order() {
        let ours = Version::OURS;
        let newer = Version(ours.0, ours.1 + 1, 0);
        let tag = format!("v{ours}");
        let data = json!([
            {"tag_name":tag,"draft":false,"prerelease":false,"body":null},
            {"tag_name":tag,"draft":true,"prerelease":false,"body":"draft"},
            {"tag_name":tag,"draft":false,"prerelease":true,"body":"preview"},
            {"tag_name":tag,"draft":false,"prerelease":false,"body":42},
            {"tag_name":ours.to_string(),"draft":false,"prerelease":false,"body":"missing v"},
            {"tag_name":format!("{tag}-rc"),"draft":false,"prerelease":false,"body":"suffix"},
            null, {"tag_name":false},
            {"tag_name":format!("v{newer}"),"draft":false,"prerelease":false,"body":"one\r\ntwo\r\n"}
        ]);
        assert_eq!(
            read(data.to_string().as_bytes()).unwrap(),
            [
                Release {
                    version: newer,
                    notes: "one\ntwo\n".into()
                },
                Release {
                    version: ours,
                    notes: String::new()
                },
            ]
        );
        assert!(read(b"not json").is_err());
        assert!(read(b"{}").is_err());
    }

    #[test]
    fn the_clock_can_skip_a_day_or_go_back() {
        let t = SystemTime::now();
        assert!(due(None, t));
        assert!(!due(Some(t), t));
        assert!(!due(Some(t), t + 24 * HOUR - Duration::from_secs(1)));
        assert!(due(Some(t), t + 24 * HOUR));
        assert!(due(Some(t), t + 50 * HOUR));
        assert!(due(Some(t), t - HOUR));
    }
}
