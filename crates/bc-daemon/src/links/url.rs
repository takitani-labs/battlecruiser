//! URL extraction and canonicalization for inbox links and X/Twitter posts.

const X_HOSTS: &[&str] = &[
    "x.com",
    "www.x.com",
    "mobile.x.com",
    "twitter.com",
    "www.twitter.com",
    "mobile.twitter.com",
    "fxtwitter.com",
    "www.fxtwitter.com",
    "vxtwitter.com",
    "www.vxtwitter.com",
    "fixupx.com",
    "www.fixupx.com",
    "fixvx.com",
    "www.fixvx.com",
];

const TRACKING_PREFIXES: &[&str] = &["utm_"];
const TRACKING_KEYS: &[&str] = &[
    "fbclid", "gclid", "mc_cid", "mc_eid", "ref_src", "ref_url", "si", "igshid",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Normalized {
    pub url: String,
    pub canonical: String,
    pub x_status_id: Option<String>,
}

/// Extracts the first `http://` or `https://` URL from free text (such as Android Share text).
pub fn extract_url(input: &str) -> Option<String> {
    let trimmed = input.trim();
    for start_prefix in ["https://", "http://"] {
        if let Some(pos) = trimmed.find(start_prefix) {
            let tail = &trimmed[pos..];
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`'))
                .unwrap_or(tail.len());
            let mut candidate = &tail[..end];
            while let Some(last) = candidate.chars().last() {
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']')
                    && !(last == ')'
                        && candidate.matches('(').count() >= candidate.matches(')').count())
                {
                    candidate = &candidate[..candidate.len() - last.len_utf8()];
                } else {
                    break;
                }
            }
            if candidate.len() > start_prefix.len() {
                return Some(candidate.to_owned());
            }
        }
    }
    None
}

/// Returns the X/Twitter status numeric ID if `url` points to a tweet/status.
pub fn x_status_id(url: &str) -> Option<String> {
    let (host, rest) = split_http(url)?;
    if !X_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    // Matches /<user>/status/<id>, /<user>/statuses/<id>, /i/web/status/<id>, /i/status/<id>
    for (i, seg) in segments.iter().enumerate() {
        if (*seg == "status" || *seg == "statuses")
            && let Some(id) = segments.get(i + 1)
            && !id.is_empty()
            && id.len() <= 24
            && id.bytes().all(|b| b.is_ascii_digit())
        {
            return Some((*id).to_owned());
        }
    }
    None
}

fn x_handle(url: &str) -> Option<String> {
    let (host, rest) = split_http(url)?;
    if !X_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() >= 3
        && (segments[1] == "status" || segments[1] == "statuses")
        && segments[0] != "i"
        && !segments[0].is_empty()
    {
        Some(segments[0].to_owned())
    } else {
        None
    }
}

fn split_http(url: &str) -> Option<(String, &str)> {
    let after = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (authority, rest) = match after.find(['/', '?', '#']) {
        Some(i) => (&after[..i], &after[i..]),
        None => (after, ""),
    };
    let host_port = authority.rsplit('@').next()?;
    let host = if host_port.starts_with('[') {
        let end = host_port.find(']')?;
        &host_port[..=end]
    } else {
        host_port.split(':').next()?
    };
    if host.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), rest))
}

/// Validates and normalizes a raw URL (or text containing a URL) into a display URL + canonical dedup key.
pub fn normalize(raw: &str) -> Option<Normalized> {
    let extracted = extract_url(raw)?;
    let (scheme, after) = if let Some(rest) = extracted.strip_prefix("https://") {
        ("https", rest)
    } else {
        ("http", extracted.strip_prefix("http://")?)
    };
    let (authority, rest) = match after.find(['/', '?', '#']) {
        Some(i) => (&after[..i], &after[i..]),
        None => (after, ""),
    };
    if authority.is_empty() {
        return None;
    }
    if let Some(status_id) = x_status_id(&extracted) {
        let handle = x_handle(&extracted).unwrap_or_else(|| "i".into());
        return Some(Normalized {
            url: format!("https://x.com/{handle}/status/{status_id}"),
            canonical: format!("x:status:{status_id}"),
            x_status_id: Some(status_id),
        });
    }

    let host_lower = authority.to_ascii_lowercase();
    let (path_and_query, fragment) = match rest.find('#') {
        Some(i) => (&rest[..i], Some(&rest[i..])),
        None => (rest, None),
    };
    let (path, query) = match path_and_query.find('?') {
        Some(i) => (&path_and_query[..i], Some(&path_and_query[i + 1..])),
        None => (path_and_query, None),
    };
    let mut kept_params: Vec<&str> = Vec::new();
    if let Some(query) = query {
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let key = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
            let drop = TRACKING_KEYS.contains(&key.as_str())
                || TRACKING_PREFIXES.iter().any(|p| key.starts_with(p));
            if !drop {
                kept_params.push(pair);
            }
        }
    }
    let clean_path = if path.len() > 1 {
        path.trim_end_matches('/')
    } else if path.is_empty() {
        ""
    } else {
        path
    };
    let mut clean_url = format!("{scheme}://{host_lower}{clean_path}");
    if !kept_params.is_empty() {
        clean_url.push('?');
        clean_url.push_str(&kept_params.join("&"));
    }
    let canonical = clean_url.clone();
    if let Some(fragment) = fragment
        && fragment.len() > 1
    {
        clean_url.push_str(fragment);
    }
    Some(Normalized {
        url: clean_url,
        canonical,
        x_status_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_x_variants_to_one_key() {
        for raw in [
            "https://x.com/karpathy/status/1899999999999999999?s=20&t=xyz",
            "https://twitter.com/karpathy/status/1899999999999999999",
            "https://mobile.twitter.com/karpathy/status/1899999999999999999/",
            "https://fxtwitter.com/i/web/status/1899999999999999999",
            "Check this out: https://x.com/karpathy/status/1899999999999999999.",
        ] {
            let n = normalize(raw).expect(raw);
            assert_eq!(n.canonical, "x:status:1899999999999999999");
            assert_eq!(n.x_status_id.as_deref(), Some("1899999999999999999"));
        }
    }

    #[test]
    fn strips_tracking_params_and_extracts_from_share_text() {
        let n = normalize(
            "Great post https://Example.COM/blog/post/?utm_source=twitter&id=42&fbclid=abc#sec",
        )
        .unwrap();
        assert_eq!(n.canonical, "https://example.com/blog/post?id=42");
        assert_eq!(n.url, "https://example.com/blog/post?id=42#sec");
        assert!(n.x_status_id.is_none());
    }

    #[test]
    fn rejects_non_http_schemes() {
        assert!(normalize("javascript:alert(1)").is_none());
        assert!(normalize("file:///etc/passwd").is_none());
        assert!(normalize("not a url").is_none());
    }
}
