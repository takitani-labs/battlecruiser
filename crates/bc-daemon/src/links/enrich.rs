//! Background metadata lookup for saved tweets and web pages.

use super::url;
use crate::https;
use anyhow::{Context, Result, bail, ensure};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::{Request, StatusCode, Uri, body::Body as _};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;

const TIMEOUT: Duration = Duration::from_secs(10);
const LIMIT: usize = 512 * 1024;
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enriched {
    pub title: String,
    pub author: String,
    pub body: String,
    pub expanded_urls: Vec<String>,
}

/// Fetches tweet metadata (via fxtwitter with oEmbed fallback) or HTML `<title>` / description.
pub async fn lookup(raw_url: &str) -> Result<Enriched> {
    if let Some(status_id) = url::x_status_id(raw_url) {
        if let Ok(enriched) = fetch_fxtwitter(&status_id).await
            && (!enriched.body.is_empty() || !enriched.title.is_empty())
        {
            return Ok(enriched);
        }
        return fetch_oembed(&status_id).await;
    }
    fetch_page_meta(raw_url).await
}

async fn fetch_fxtwitter(status_id: &str) -> Result<Enriched> {
    let endpoint = format!("https://api.fxtwitter.com/status/{status_id}");
    let (_, bytes) = get(&endpoint, "application/json").await?;
    parse_fxtwitter(&bytes)
}

async fn fetch_oembed(status_id: &str) -> Result<Enriched> {
    let endpoint = format!(
        "https://publish.twitter.com/oembed?url=https%3A%2F%2Fx.com%2Fi%2Fstatus%2F{status_id}&omit_script=true"
    );
    let (_, bytes) = get(&endpoint, "application/json").await?;
    parse_oembed(&bytes)
}

async fn fetch_page_meta(raw_url: &str) -> Result<Enriched> {
    let (content_type, bytes) =
        get(raw_url, "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5").await?;
    let ct = content_type.to_ascii_lowercase();
    if !ct.is_empty() && !ct.contains("html") && !ct.contains("xml") {
        return Ok(Enriched::default());
    }
    let html = String::from_utf8_lossy(&bytes);
    Ok(parse_html_meta(&html))
}

async fn get(url: &str, accept: &str) -> Result<(String, Vec<u8>)> {
    let mut current = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let uri: Uri = current.parse().context("Invalid URL")?;
        let scheme = uri.scheme_str().context("Missing URL scheme")?;
        ensure!(
            matches!(scheme, "http" | "https"),
            "Unsupported scheme: {scheme}"
        );
        let path_and_query = uri
            .path_and_query()
            .map(|pq| pq.as_str())
            .unwrap_or("/")
            .to_owned();
        let host = https::host_header(&uri)?;

        let response = timeout(TIMEOUT, async {
            let request = Request::get(&path_and_query)
                .header("host", &host)
                .header(
                    "user-agent",
                    concat!("battlecruiser/", env!("CARGO_PKG_VERSION")),
                )
                .header("accept", accept)
                .body(Full::default())?;
            if scheme == "https" {
                let (mut sender, _driver) = https::connect(&uri).await?;
                Ok::<_, anyhow::Error>(sender.send_request(request).await?)
            } else {
                let raw_host = uri.host().context("Missing host")?;
                let port = uri.port_u16().unwrap_or(80);
                let tcp = TcpStream::connect((raw_host, port)).await?;
                let (mut sender, conn) =
                    hyper::client::conn::http1::handshake(TokioIo::new(tcp)).await?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                Ok(sender.send_request(request).await?)
            }
        })
        .await
        .context("Request timed out")??;

        let status = response.status();
        if status.is_redirection()
            && let Some(loc) = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
        {
            current = resolve_redirect(&uri, loc)?;
            continue;
        }
        ensure!(status == StatusCode::OK, "HTTP {status}");
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let body = response.into_body();
        ensure!(
            body.size_hint().lower() <= LIMIT as u64,
            "Response too large"
        );
        let bytes = timeout(TIMEOUT, Limited::new(body, LIMIT).collect())
            .await
            .context("Timed out reading body")?
            .map_err(anyhow::Error::from_boxed)?
            .to_bytes();
        return Ok((content_type, bytes.to_vec()));
    }
    bail!("Too many redirects")
}

fn resolve_redirect(base: &Uri, location: &str) -> Result<String> {
    let location = location.trim();
    if location.starts_with("http://") || location.starts_with("https://") {
        return Ok(location.to_owned());
    }
    let scheme = base.scheme_str().context("Missing scheme")?;
    let authority = base.authority().context("Missing authority")?.as_str();
    if location.starts_with("//") {
        return Ok(format!("{scheme}:{location}"));
    }
    if location.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{location}"));
    }
    Ok(format!("{scheme}://{authority}/{location}"))
}

pub fn parse_fxtwitter(bytes: &[u8]) -> Result<Enriched> {
    let value: Value = serde_json::from_slice(bytes)?;
    let tweet = value.get("tweet").context("Missing tweet object")?;
    let name = tweet
        .pointer("/author/name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let screen = tweet
        .pointer("/author/screen_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let author = match (name.is_empty(), screen.is_empty()) {
        (false, false) => format!("{name} (@{screen})"),
        (true, false) => format!("@{screen}"),
        (false, true) => name.to_owned(),
        (true, true) => String::new(),
    };
    let handle = if screen.is_empty() {
        author.clone()
    } else {
        format!("@{screen}")
    };

    let mut body = tweet
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();

    let article_title = tweet
        .pointer("/article/title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let article_preview = tweet
        .pointer("/article/preview_text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !article_title.is_empty() {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(article_title);
        if !article_preview.is_empty() {
            body.push_str("\n\n");
            body.push_str(article_preview);
        }
    }

    let mut expanded_urls = Vec::new();
    collect_fxtwitter_urls(tweet, &mut expanded_urls);

    if let Some(quote) = tweet.get("quote").filter(|q| q.is_object()) {
        let q_screen = quote
            .pointer("/author/screen_name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let q_text = quote
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let q_url = quote
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !q_text.is_empty() {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            if q_screen.is_empty() {
                body.push_str(&format!("> {q_text}"));
            } else {
                body.push_str(&format!("> @{q_screen}: {q_text}"));
            }
        }
        if !q_url.is_empty() {
            push_unique(&mut expanded_urls, q_url);
        }
        collect_fxtwitter_urls(quote, &mut expanded_urls);
    }

    let first_line = if !article_title.is_empty() {
        article_title
    } else {
        body.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
    };
    let title = match (handle.is_empty(), first_line.is_empty()) {
        (false, false) => format!("{handle}: {}", truncate_chars(first_line, 100)),
        (true, false) => truncate_chars(first_line, 100),
        (false, true) => format!("Post by {handle}"),
        (true, true) => String::new(),
    };

    Ok(Enriched {
        title,
        author,
        body,
        expanded_urls,
    })
}

fn collect_fxtwitter_urls(tweet: &Value, out: &mut Vec<String>) {
    if let Some(facets) = tweet.pointer("/raw_text/facets").and_then(Value::as_array) {
        for facet in facets {
            if facet.get("type").and_then(Value::as_str) == Some("url")
                && let Some(replacement) = facet.get("replacement").and_then(Value::as_str)
            {
                push_unique(out, replacement);
            }
        }
    }
    if let Some(ext) = tweet.pointer("/media/external/url").and_then(Value::as_str) {
        push_unique(out, ext);
    }
}

fn push_unique(out: &mut Vec<String>, candidate: &str) {
    let trimmed = candidate.trim();
    if (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        && !trimmed.starts_with("https://t.co/")
        && !trimmed.starts_with("http://t.co/")
        && !out.iter().any(|existing| existing == trimmed)
    {
        out.push(trimmed.to_owned());
    }
}

pub fn parse_oembed(bytes: &[u8]) -> Result<Enriched> {
    let value: Value = serde_json::from_slice(bytes)?;
    let author = value
        .get("author_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let html = value.get("html").and_then(Value::as_str).unwrap_or("");
    let body = extract_oembed_text(html);
    let expanded_urls = extract_hrefs(html)
        .into_iter()
        .filter(|u| !u.starts_with("https://t.co/") && !u.starts_with("http://t.co/"))
        .collect();
    let first = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let title = match (author.is_empty(), first.is_empty()) {
        (false, false) => format!("{author}: {}", truncate_chars(first, 100)),
        (true, false) => truncate_chars(first, 100),
        (false, true) => author.clone(),
        (true, true) => String::new(),
    };
    Ok(Enriched {
        title,
        author,
        body,
        expanded_urls,
    })
}

fn extract_oembed_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let segment = if let Some(start) = lower.find("<p")
        && let Some(gt) = lower[start..].find('>')
        && let Some(end) = lower[start + gt + 1..].find("</p>")
    {
        &html[start + gt + 1..start + gt + 1 + end]
    } else {
        html
    };
    decode_entities(&strip_tags(segment)).trim().to_owned()
}

fn extract_hrefs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.find("href=\"") {
        rest = &rest[pos + 6..];
        if let Some(end) = rest.find('"') {
            let url = decode_entities(&rest[..end]);
            push_unique(&mut out, &url);
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    out
}

pub fn parse_html_meta(html: &str) -> Enriched {
    let title = extract_meta(html, "property", "og:title")
        .or_else(|| extract_meta(html, "name", "twitter:title"))
        .or_else(|| extract_tag_text(html, "title"))
        .unwrap_or_default();
    let body = extract_meta(html, "property", "og:description")
        .or_else(|| extract_meta(html, "name", "description"))
        .or_else(|| extract_meta(html, "name", "twitter:description"))
        .unwrap_or_default();
    let author = extract_meta(html, "name", "author").unwrap_or_default();
    Enriched {
        title: truncate_chars(title.trim(), 160),
        author: truncate_chars(author.trim(), 80),
        body: truncate_chars(body.trim(), 600),
        expanded_urls: vec![],
    }
}

fn extract_tag_text(html: &str, tag: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = lower.find(&open)?;
    let gt = lower[start..].find('>')?;
    let content_start = start + gt + 1;
    let end = lower[content_start..].find(&close)?;
    let text = decode_entities(&strip_tags(&html[content_start..content_start + end]));
    let clean = collapse_spaces(&text);
    (!clean.is_empty()).then_some(clean)
}

fn extract_meta(html: &str, attr: &str, value: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(pos) = lower[cursor..].find("<meta") {
        let start = cursor + pos;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag_str = &html[start..start + end_rel + 1];
        let tag_lower = &lower[start..start + end_rel + 1];
        cursor = start + end_rel + 1;
        let matches_attr =
            read_attr(tag_str, tag_lower, attr).is_some_and(|v| v.eq_ignore_ascii_case(value));
        if matches_attr && let Some(content) = read_attr(tag_str, tag_lower, "content") {
            let clean = collapse_spaces(&decode_entities(&content));
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    None
}

fn read_attr(tag: &str, tag_lower: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let mut cursor = 0;
    while let Some(pos) = tag_lower[cursor..].find(&needle) {
        let at = cursor + pos;
        let before_ok = at == 0 || tag_lower.as_bytes()[at - 1].is_ascii_whitespace();
        let val_start = at + needle.len();
        cursor = val_start;
        if !before_ok || val_start >= tag.len() {
            continue;
        }
        let bytes = tag.as_bytes();
        let quote = bytes[val_start];
        if quote == b'"' || quote == b'\'' {
            let rest = &tag[val_start + 1..];
            let end = rest.find(quote as char)?;
            return Some(rest[..end].to_owned());
        }
        let rest = &tag[val_start..];
        let end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        return Some(rest[..end].to_owned());
    }
    None
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    let mut tag_buf = String::new();
    for ch in input.chars() {
        if ch == '<' {
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' && in_tag {
            in_tag = false;
            let t = tag_buf.trim().to_ascii_lowercase();
            if t.starts_with("br") {
                out.push('\n');
            }
        } else if in_tag {
            tag_buf.push(ch);
        } else {
            out.push(ch);
        }
    }
    out
}

fn decode_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&i| i <= 10) {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some("&".to_owned()),
                "lt" => Some("<".to_owned()),
                "gt" => Some(">".to_owned()),
                "quot" => Some("\"".to_owned()),
                "apos" | "#39" => Some("'".to_owned()),
                "nbsp" => Some(" ".to_owned()),
                s if s.starts_with("#x") || s.starts_with("#X") => u32::from_str_radix(&s[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                s if s.starts_with('#') => s[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push_str(&ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn collapse_spaces(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(input: &str, max: usize) -> String {
    let mut chars = input.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fxtwitter_tweet_quote_and_expanded_urls() {
        let payload = serde_json::json!({
            "tweet": {
                "author": { "name": "Andrej", "screen_name": "karpathy" },
                "text": "New minimal LLM repo\nCheck it out https://t.co/abc",
                "raw_text": {
                    "facets": [
                        { "type": "url", "replacement": "https://github.com/karpathy/llm.c" }
                    ]
                },
                "quote": {
                    "author": { "screen_name": "rustlang" },
                    "text": "Rust 1.90 is out",
                    "url": "https://x.com/rustlang/status/42"
                }
            }
        });
        let enriched = parse_fxtwitter(payload.to_string().as_bytes()).unwrap();
        assert_eq!(enriched.author, "Andrej (@karpathy)");
        assert_eq!(enriched.title, "@karpathy: New minimal LLM repo");
        assert!(enriched.body.contains("New minimal LLM repo"));
        assert!(enriched.body.contains("> @rustlang: Rust 1.90 is out"));
        assert_eq!(
            enriched.expanded_urls,
            vec![
                "https://github.com/karpathy/llm.c",
                "https://x.com/rustlang/status/42",
            ]
        );
    }

    #[test]
    fn parses_oembed_fallback() {
        let payload = serde_json::json!({
            "author_name": "Alice",
            "html": "<blockquote class=\"twitter-tweet\"><p lang=\"en\">Hello &amp; welcome!<br>Check <a href=\"https://github.com/a/b\">repo</a></p></blockquote>"
        });
        let enriched = parse_oembed(payload.to_string().as_bytes()).unwrap();
        assert_eq!(enriched.author, "Alice");
        assert_eq!(enriched.body, "Hello & welcome!\nCheck repo");
        assert_eq!(enriched.expanded_urls, vec!["https://github.com/a/b"]);
    }

    #[test]
    fn parses_html_title_and_description() {
        let html = r#"<html><head>
            <title>Fast &amp; Simple &#8212; Docs</title>
            <meta name="description" content="A guide to &quot;GPUI&quot; apps.">
        </head></html>"#;
        let enriched = parse_html_meta(html);
        assert_eq!(enriched.title, "Fast & Simple — Docs");
        assert_eq!(enriched.body, "A guide to \"GPUI\" apps.");
    }
}
