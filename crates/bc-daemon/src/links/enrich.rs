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
const CONTENT_LIMIT: usize = 2 * 1024 * 1024;
const MAX_PAGE_MD_CHARS: usize = 60_000;
const MAX_THREAD_POSTS: usize = 8;
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enriched {
    pub title: String,
    pub author: String,
    pub body: String,
    pub expanded_urls: Vec<String>,
    pub page_url: Option<String>,
    pub page_markdown: Option<String>,
    pub page_html: Option<Vec<u8>>,
}

/// Fetches tweet metadata (via fxtwitter v2 thread endpoint with v1 and oEmbed fallbacks) or HTML
/// `<title>` / description. When `save_content` is true, also captures full HTML and extracted
/// Markdown for web pages (or the first non-X linked destination inside a tweet or its thread).
pub async fn lookup(raw_url: &str, save_content: bool) -> Result<Enriched> {
    if let Some(status_id) = url::x_status_id(raw_url) {
        let mut enriched = match fetch_fxtwitter_thread(&status_id).await {
            Ok(e) if !e.body.is_empty() || !e.title.is_empty() => e,
            _ => match fetch_fxtwitter(&status_id).await {
                Ok(e) if !e.body.is_empty() || !e.title.is_empty() => e,
                _ => fetch_oembed(&status_id).await?,
            },
        };
        if save_content
            && let Some(dest) = first_external_url(&enriched.expanded_urls).map(str::to_owned)
            && let Ok(page) = fetch_page_meta(&dest, true).await
            && page.page_html.is_some()
        {
            enriched.page_url = Some(dest);
            enriched.page_markdown = page.page_markdown;
            enriched.page_html = page.page_html;
        }
        return Ok(enriched);
    }
    fetch_page_meta(raw_url, save_content).await
}

fn first_external_url(urls: &[String]) -> Option<&str> {
    urls.iter().map(String::as_str).find(|candidate| {
        let Ok(uri) = candidate.parse::<Uri>() else {
            return false;
        };
        let Some(host) = uri.host() else {
            return false;
        };
        let h = host.to_ascii_lowercase();
        let h = h.strip_prefix("www.").unwrap_or(&h);
        !matches!(h, "x.com" | "twitter.com" | "mobile.twitter.com" | "t.co")
    })
}

async fn fetch_fxtwitter_thread(status_id: &str) -> Result<Enriched> {
    let endpoint = format!("https://api.fxtwitter.com/2/thread/{status_id}");
    let (_, bytes) = get(&endpoint, "application/json", LIMIT).await?;
    let (mut enriched, meta) = parse_fxtwitter_v2(&bytes)?;
    // If the thread only returned 1 post, has no external link yet, and has replies, check the
    // conversation endpoint for unchained self-replies by the same author (common "link in comments").
    if meta.thread_posts <= 1
        && meta.replies > 0
        && first_external_url(&enriched.expanded_urls).is_none()
        && !meta.screen_name.is_empty()
    {
        let conv_url = format!("https://api.fxtwitter.com/2/conversation/{status_id}");
        if let Ok((_, conv_bytes)) = get(&conv_url, "application/json", LIMIT).await {
            merge_conversation_self_replies(
                &conv_bytes,
                status_id,
                &meta.screen_name,
                &mut enriched,
            );
        }
    }
    Ok(enriched)
}

async fn fetch_fxtwitter(status_id: &str) -> Result<Enriched> {
    let endpoint = format!("https://api.fxtwitter.com/status/{status_id}");
    let (_, bytes) = get(&endpoint, "application/json", LIMIT).await?;
    parse_fxtwitter(&bytes)
}

async fn fetch_oembed(status_id: &str) -> Result<Enriched> {
    let endpoint = format!(
        "https://publish.twitter.com/oembed?url=https%3A%2F%2Fx.com%2Fi%2Fstatus%2F{status_id}&omit_script=true"
    );
    let (_, bytes) = get(&endpoint, "application/json", LIMIT).await?;
    parse_oembed(&bytes)
}

async fn fetch_page_meta(raw_url: &str, save_content: bool) -> Result<Enriched> {
    let limit = if save_content { CONTENT_LIMIT } else { LIMIT };
    let (content_type, bytes) = get(
        raw_url,
        "text/html,application/xhtml+xml;q=0.9,text/plain;q=0.8,*/*;q=0.5",
        limit,
    )
    .await?;
    let ct = content_type.to_ascii_lowercase();
    let is_plain = ct.contains("text/plain") || ct.contains("text/markdown");
    let is_html = ct.is_empty() || ct.contains("html") || ct.contains("xml");
    if !is_html && !is_plain {
        return Ok(Enriched::default());
    }
    let text = String::from_utf8_lossy(&bytes);
    if is_plain {
        let md = truncate_chars(text.trim(), MAX_PAGE_MD_CHARS);
        let first = md
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        return Ok(Enriched {
            title: truncate_chars(first.trim_start_matches('#').trim(), 160),
            author: String::new(),
            body: truncate_chars(&md, 600),
            expanded_urls: vec![],
            page_url: save_content.then(|| raw_url.to_owned()),
            page_markdown: save_content.then_some(md),
            page_html: None,
        });
    }
    let mut enriched = parse_html_meta(&text);
    if save_content {
        let md = html_to_markdown(&text);
        if enriched.body.trim().is_empty() && !md.trim().is_empty() {
            enriched.body = truncate_chars(md.trim(), 500);
        }
        enriched.page_url = Some(raw_url.to_owned());
        if !md.trim().is_empty() {
            enriched.page_markdown = Some(md);
        }
        enriched.page_html = Some(bytes);
    }
    Ok(enriched)
}

async fn get(url: &str, accept: &str, limit: usize) -> Result<(String, Vec<u8>)> {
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

        let (response, _driver) = timeout(TIMEOUT, async {
            let request = Request::get(&path_and_query)
                .header("host", &host)
                .header(
                    "user-agent",
                    concat!("battlecruiser/", env!("CARGO_PKG_VERSION")),
                )
                .header("accept", accept)
                .body(Full::default())?;
            if scheme == "https" {
                let (mut sender, driver) = https::connect(&uri).await?;
                Ok::<_, anyhow::Error>((sender.send_request(request).await?, Some(driver)))
            } else {
                let raw_host = uri.host().context("Missing host")?;
                let port = uri.port_u16().unwrap_or(80);
                let tcp = TcpStream::connect((raw_host, port)).await?;
                let (mut sender, conn) =
                    hyper::client::conn::http1::handshake(TokioIo::new(tcp)).await?;
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                Ok((sender.send_request(request).await?, None))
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
            body.size_hint().lower() <= limit as u64,
            "Response too large"
        );
        let bytes = timeout(TIMEOUT, Limited::new(body, limit).collect())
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

struct ThreadMeta {
    screen_name: String,
    thread_posts: usize,
    replies: u64,
}

fn parse_fxtwitter_v2(bytes: &[u8]) -> Result<(Enriched, ThreadMeta)> {
    let value: Value = serde_json::from_slice(bytes)?;
    let status = value.get("status").context("Missing status object")?;
    let mut enriched = parse_fxtwitter_object(status)?;
    let status_id = status.get("id").and_then(Value::as_str).unwrap_or("");
    let screen_name = status
        .pointer("/author/screen_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    let replies = status.get("replies").and_then(Value::as_u64).unwrap_or(0);

    let mut thread_posts = 1usize;
    if let Some(posts) = value.get("thread").and_then(Value::as_array) {
        let mut extras = Vec::new();
        for post in posts {
            if extras.len() + 1 >= MAX_THREAD_POSTS {
                break;
            }
            let pid = post.get("id").and_then(Value::as_str).unwrap_or("");
            if !status_id.is_empty() && pid == status_id {
                continue;
            }
            if let Ok(part) = parse_fxtwitter_object(post) {
                extras.push(part);
            }
        }
        let total = 1 + extras.len();
        thread_posts = total;
        for (idx, part) in extras.into_iter().enumerate() {
            append_thread_part(&mut enriched, idx + 2, total, part);
        }
    }

    Ok((
        enriched,
        ThreadMeta {
            screen_name,
            thread_posts,
            replies,
        },
    ))
}

fn merge_conversation_self_replies(
    bytes: &[u8],
    status_id: &str,
    author_screen: &str,
    enriched: &mut Enriched,
) {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return;
    };
    let Some(replies) = value.get("replies").and_then(Value::as_array) else {
        return;
    };
    let mut extras = Vec::new();
    for reply in replies {
        if extras.len() >= 4 {
            break;
        }
        let pid = reply.get("id").and_then(Value::as_str).unwrap_or("");
        if pid == status_id {
            continue;
        }
        let screen = reply
            .pointer("/author/screen_name")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !screen.eq_ignore_ascii_case(author_screen) {
            continue;
        }
        let text = reply
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        // Skip replies addressed to another commenter (e.g. "@someone thanks!").
        if let Some(after_at) = text.strip_prefix('@') {
            let mentioned = after_at
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !mentioned.is_empty() && !mentioned.eq_ignore_ascii_case(author_screen) {
                continue;
            }
        }
        if let Ok(part) = parse_fxtwitter_object(reply) {
            extras.push(part);
        }
    }
    let total = 1 + extras.len();
    for (idx, part) in extras.into_iter().enumerate() {
        append_thread_part(enriched, idx + 2, total, part);
    }
}

fn append_thread_part(target: &mut Enriched, index: usize, total: usize, part: Enriched) {
    if !part.body.trim().is_empty() {
        if !target.body.is_empty() {
            target.body.push_str("\n\n---\n");
        }
        target
            .body
            .push_str(&format!("Thread ({index}/{total}):\n{}", part.body.trim()));
    }
    for u in part.expanded_urls {
        push_unique(&mut target.expanded_urls, &u);
    }
}

pub fn parse_fxtwitter(bytes: &[u8]) -> Result<Enriched> {
    let value: Value = serde_json::from_slice(bytes)?;
    let tweet = value
        .get("tweet")
        .or_else(|| value.get("status"))
        .context("Missing tweet object")?;
    parse_fxtwitter_object(tweet)
}

fn parse_fxtwitter_object(tweet: &Value) -> Result<Enriched> {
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
        ..Enriched::default()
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
    if let Some(card_url) = tweet.pointer("/card/url").and_then(Value::as_str) {
        push_unique(out, card_url);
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
        ..Enriched::default()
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
        ..Enriched::default()
    }
}

/// Converts an HTML document into clean, readable Markdown bounded to `MAX_PAGE_MD_CHARS`.
pub fn html_to_markdown(html: &str) -> String {
    let region = extract_region(html, "article")
        .filter(|s| s.len() >= 120)
        .or_else(|| extract_region(html, "main").filter(|s| s.len() >= 120))
        .or_else(|| extract_region(html, "body"))
        .unwrap_or(html);

    let mut out = String::with_capacity(region.len().min(MAX_PAGE_MD_CHARS));
    let mut rest = region;
    let mut skip_tag: Option<&'static str> = None;
    let mut in_pre = false;
    let mut link_href: Option<String> = None;
    let mut link_text = String::new();

    while !rest.is_empty() && out.len() < MAX_PAGE_MD_CHARS * 4 {
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                rest = &rest[end + 3..];
            } else {
                break;
            }
            continue;
        }
        if let Some(lt) = rest.find('<') {
            if lt > 0 && skip_tag.is_none() {
                let text = decode_entities(&rest[..lt]);
                if link_href.is_some() {
                    link_text.push_str(&text);
                } else if in_pre {
                    out.push_str(&text);
                } else {
                    push_normalized_text(&mut out, &text);
                }
            }
            rest = &rest[lt + 1..];
            let Some(gt) = rest.find('>') else {
                break;
            };
            let raw_tag = &rest[..gt];
            rest = &rest[gt + 1..];

            let trimmed = raw_tag.trim();
            if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
                continue;
            }
            let closing = trimmed.starts_with('/');
            let after_slash = trimmed.trim_start_matches('/').trim();
            let name_end = after_slash
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(after_slash.len());
            let name = after_slash[..name_end].to_ascii_lowercase();

            if let Some(active) = skip_tag {
                if closing && name == active {
                    skip_tag = None;
                }
                continue;
            }

            if !closing {
                match name.as_str() {
                    "script" => {
                        skip_tag = Some("script");
                        continue;
                    }
                    "style" => {
                        skip_tag = Some("style");
                        continue;
                    }
                    "noscript" => {
                        skip_tag = Some("noscript");
                        continue;
                    }
                    "svg" => {
                        skip_tag = Some("svg");
                        continue;
                    }
                    "nav" => {
                        skip_tag = Some("nav");
                        continue;
                    }
                    "header" => {
                        skip_tag = Some("header");
                        continue;
                    }
                    "footer" => {
                        skip_tag = Some("footer");
                        continue;
                    }
                    "aside" => {
                        skip_tag = Some("aside");
                        continue;
                    }
                    "template" => {
                        skip_tag = Some("template");
                        continue;
                    }
                    "h1" => {
                        push_blank_line(&mut out);
                        out.push_str("# ");
                    }
                    "h2" => {
                        push_blank_line(&mut out);
                        out.push_str("## ");
                    }
                    "h3" => {
                        push_blank_line(&mut out);
                        out.push_str("### ");
                    }
                    "h4" | "h5" | "h6" => {
                        push_blank_line(&mut out);
                        out.push_str("#### ");
                    }
                    "p" | "div" | "section" | "article" | "tr" | "table" | "ul" | "ol" => {
                        push_blank_line(&mut out);
                    }
                    "br" => out.push('\n'),
                    "hr" => {
                        push_blank_line(&mut out);
                        out.push_str("---\n\n");
                    }
                    "li" => {
                        if !out.ends_with('\n') && !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str("- ");
                    }
                    "blockquote" => {
                        push_blank_line(&mut out);
                        out.push_str("> ");
                    }
                    "pre" => {
                        push_blank_line(&mut out);
                        out.push_str("```\n");
                        in_pre = true;
                    }
                    "code" if !in_pre => out.push('`'),
                    "a" if link_href.is_none() => {
                        let lower_tag = raw_tag.to_ascii_lowercase();
                        if let Some(href) = read_attr(raw_tag, &lower_tag, "href") {
                            let href = decode_entities(href.trim());
                            if href.starts_with("https://") || href.starts_with("http://") {
                                link_href = Some(href);
                                link_text.clear();
                            }
                        }
                    }
                    _ => {}
                }
            } else {
                match name.as_str() {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "blockquote" | "ul" | "ol"
                    | "table" => push_blank_line(&mut out),
                    "pre" if in_pre => {
                        if !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push_str("```\n\n");
                        in_pre = false;
                    }
                    "code" if !in_pre => out.push('`'),
                    "a" => {
                        if let Some(href) = link_href.take() {
                            let label = collapse_spaces(&link_text);
                            link_text.clear();
                            if !label.is_empty() && label != href {
                                if !out.is_empty()
                                    && !out.ends_with([' ', '\n', '(', '[', '"', '\''])
                                {
                                    out.push(' ');
                                }
                                out.push_str(&format!("[{label}]({href})"));
                            } else if !label.is_empty() {
                                push_normalized_text(&mut out, &label);
                            }
                        }
                    }
                    _ => {}
                }
            }
        } else {
            if skip_tag.is_none() {
                let text = decode_entities(rest);
                if in_pre {
                    out.push_str(&text);
                } else {
                    push_normalized_text(&mut out, &text);
                }
            }
            break;
        }
    }

    clean_markdown(&out)
}

fn extract_region<'a>(html: &'a str, tag: &str) -> Option<&'a str> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut cursor = 0;
    while let Some(pos) = lower[cursor..].find(&open) {
        let start = cursor + pos;
        let next_idx = start + open.len();
        let boundary = lower
            .as_bytes()
            .get(next_idx)
            .is_none_or(|b| b.is_ascii_whitespace() || *b == b'>');
        if !boundary {
            cursor = next_idx;
            continue;
        }
        let gt = lower[start..].find('>')?;
        let inner_start = start + gt + 1;
        let end = lower[inner_start..].rfind(&close)?;
        return Some(&html[inner_start..inner_start + end]);
    }
    None
}

fn push_blank_line(out: &mut String) {
    if out.is_empty() {
        return;
    }
    if out.ends_with("\n\n") {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

fn push_normalized_text(out: &mut String, text: &str) {
    let collapsed = collapse_spaces(text);
    if collapsed.is_empty() {
        return;
    }
    let starts_space = text.chars().next().is_some_and(char::is_whitespace);
    let needs_space = !out.is_empty()
        && !out.ends_with([' ', '\n', '(', '[', '`', '"', '\''])
        && (starts_space
            || !collapsed
                .chars()
                .next()
                .is_some_and(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']')));
    if needs_space {
        out.push(' ');
    }
    out.push_str(&collapsed);
}

fn clean_markdown(raw: &str) -> String {
    let mut lines = Vec::new();
    let mut blanks = 0usize;
    for line in raw.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            blanks += 1;
            if blanks <= 1 && !lines.is_empty() {
                lines.push("");
            }
        } else {
            blanks = 0;
            lines.push(trimmed);
        }
    }
    while lines.last() == Some(&"") {
        lines.pop();
    }
    truncate_chars(&lines.join("\n"), MAX_PAGE_MD_CHARS)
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

    #[test]
    fn converts_article_html_to_clean_markdown() {
        let html = r#"<html><head><script>alert(1)</script></head><body>
            <nav>Menu Home About</nav>
            <article>
                <h1>Horizon Radar</h1>
                <p>Tracks <a href="https://github.com/org/horizon">Horizon</a> across feeds.</p>
                <ul><li>X and Reddit</li><li>GitHub releases</li></ul>
                <pre>cargo run --release</pre>
            </article>
            <footer>Copyright 2026</footer>
        </body></html>"#;
        let md = html_to_markdown(html);
        assert!(md.contains("# Horizon Radar"), "{md}");
        assert!(
            md.contains("[Horizon](https://github.com/org/horizon)"),
            "{md}"
        );
        assert!(md.contains("- X and Reddit"), "{md}");
        assert!(md.contains("```\ncargo run --release\n```"), "{md}");
        assert!(!md.contains("Menu Home About"), "{md}");
        assert!(!md.contains("Copyright 2026"), "{md}");
        assert!(!md.contains("alert(1)"), "{md}");
    }

    #[test]
    fn parses_fxtwitter_v2_thread_and_collects_reply_links() {
        let payload = serde_json::json!({
            "code": 200,
            "status": {
                "id": "100",
                "author": { "name": "m0h", "screen_name": "exploraX_" },
                "text": "Fast open-source scraping tool.\n\nRepo link in the comments.",
                "replies": 3,
                "raw_text": { "facets": [] }
            },
            "thread": [
                {
                    "id": "100",
                    "author": { "name": "m0h", "screen_name": "exploraX_" },
                    "text": "Fast open-source scraping tool.\n\nRepo link in the comments.",
                    "raw_text": { "facets": [] }
                },
                {
                    "id": "101",
                    "author": { "name": "m0h", "screen_name": "exploraX_" },
                    "text": "Repo link:\n\nhttps://github.com/context-dot-dev/blood-browser",
                    "raw_text": {
                        "facets": [
                            { "type": "url", "replacement": "https://github.com/context-dot-dev/blood-browser" }
                        ]
                    }
                }
            ]
        });
        let (enriched, meta) = parse_fxtwitter_v2(payload.to_string().as_bytes()).unwrap();
        assert_eq!(meta.thread_posts, 2);
        assert!(enriched.body.contains("Repo link in the comments."));
        assert!(enriched.body.contains("Thread (2/2):"));
        assert!(enriched.body.contains("blood-browser"));
        assert_eq!(
            enriched.expanded_urls,
            vec!["https://github.com/context-dot-dev/blood-browser"]
        );
        assert_eq!(
            first_external_url(&enriched.expanded_urls),
            Some("https://github.com/context-dot-dev/blood-browser")
        );
    }

    #[test]
    fn filters_conversation_self_replies_and_ignores_other_chat() {
        let mut enriched = Enriched {
            title: "@exploraX_: Fast tool".into(),
            author: "m0h (@exploraX_)".into(),
            body: "Repo link in the comments.".into(),
            ..Enriched::default()
        };
        let conv = serde_json::json!({
            "replies": [
                {
                    "id": "201",
                    "author": { "screen_name": "other" },
                    "text": "Nice!"
                },
                {
                    "id": "202",
                    "author": { "screen_name": "exploraX_" },
                    "text": "@other thanks bro"
                },
                {
                    "id": "203",
                    "author": { "screen_name": "exploraX_" },
                    "text": "Repo link: https://github.com/context-dot-dev/blood-browser",
                    "raw_text": {
                        "facets": [
                            { "type": "url", "replacement": "https://github.com/context-dot-dev/blood-browser" }
                        ]
                    }
                }
            ]
        });
        merge_conversation_self_replies(
            conv.to_string().as_bytes(),
            "100",
            "exploraX_",
            &mut enriched,
        );
        assert!(enriched.body.contains("Thread (2/2):"));
        assert!(!enriched.body.contains("thanks bro"));
        assert_eq!(
            enriched.expanded_urls,
            vec!["https://github.com/context-dot-dev/blood-browser"]
        );
    }
}
