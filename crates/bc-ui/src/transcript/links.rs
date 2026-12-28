//! What a click on a text can open.

use bc_proto::tags;
use gpui::SharedString;
use percent_encoding::percent_decode_str;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Web(SharedString),
    /// A text for people, as it was named. The daemon finds out where it is.
    File(SharedString),
    /// By its place in the message.
    Picture(usize),
}

pub type Found = (Range<usize>, Link);

/// No file is named with more than that, and looking for the start of a name ends there.
const LONGEST: usize = 1024;

impl Link {
    /// Where a link leads that Markdown has.
    pub fn to(address: &str) -> Option<Self> {
        if address.contains(char::is_control) {
            return None;
        }
        if let Some((scheme, rest)) = address.split_once(':')
            && ["http", "https", "mailto"]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        {
            return (!rest.is_empty()).then(|| Self::Web(address.into()));
        }
        let path = address.strip_prefix("file://").unwrap_or(address);
        let path = path.split(['#', '?']).next()?;
        // Agents write the line behind it.
        let path = path.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, ':' | '-'));
        let path = percent_decode_str(path).decode_utf8().ok()?;
        (!path.contains("://") && is_document(&path)).then(|| Self::File(path.into_owned().into()))
    }
}

fn is_document(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    let stem = name
        .strip_suffix(".md")
        .or_else(|| name.strip_suffix(".markdown"));
    stem.is_some_and(|stem| !stem.trim_matches('.').is_empty())
}

/// All that the text of a message with so many pictures names, in order.
pub fn all(text: &str, pictures: usize) -> Vec<Found> {
    let mut all = web(text, &[]);
    add_files(text, &mut all);
    if pictures > 0 {
        let tags = tags(text).filter(|(_, picture)| *picture < pictures);
        let tags = tags.map(|(range, picture)| (range, Link::Picture(picture)));
        let tags: Vec<_> = tags.collect();
        all.retain(|(r, _)| {
            tags.iter()
                .all(|(t, _)| r.end <= t.start || t.end <= r.start)
        });
        all.extend(tags);
        all.sort_by_key(|(r, _)| r.start);
    }
    all
}

/// The addresses that are not in a part with a meaning of its own, such as code.
pub fn web(text: &str, own: &[Range<usize>]) -> Vec<Found> {
    let mut links = Vec::new();
    let mut cursor = 0;
    let mut own = own.iter().peekable();
    while let Some(pos) = text[cursor..].find("http") {
        let start = cursor + pos;
        while own.next_if(|r| r.end <= start).is_some() {}
        if let Some(r) = own.peek()
            && r.contains(&start)
        {
            cursor = r.end;
            continue;
        }
        let end = own.peek().map_or(text.len(), |r| r.start);
        let tail = &text[start..end];
        cursor = (start + 4).min(end);
        if !(tail.starts_with("https://") || tail.starts_with("http://")) {
            continue;
        }
        let mut url = tail
            .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
            .next()
            .unwrap_or("");
        cursor = start + url.len();
        let mut extra = url
            .matches(')')
            .count()
            .saturating_sub(url.matches('(').count());
        url = url.trim_end_matches(|ch| {
            if ch == ')' && extra > 0 {
                extra -= 1;
                true
            } else {
                matches!(ch, '.' | ',' | ';' | ':' | '!' | '?')
            }
        });
        if url.ends_with("://") {
            continue;
        }
        links.push((start..start + url.len(), Link::Web(url.into())));
    }
    links
}

/// Between them those that are no part of an address.
pub fn add_files(text: &str, links: &mut Vec<Found>) {
    let web = links.len();
    for (dot, _) in text.match_indices(".m") {
        let Some(at) = file(text, dot) else { continue };
        let before = links[..web].partition_point(|(r, _)| r.end <= at.start);
        if before == web || links[before].0.start >= at.end {
            let path = text[at.clone()].into();
            links.push((at, Link::File(path)));
        }
    }
    if web > 0 && links.len() > web {
        links.sort_by_key(|(r, _)| r.start);
    }
}

/// The name around this dot.
fn file(text: &str, dot: usize) -> Option<Range<usize>> {
    let around =
        |c: char| c.is_whitespace() || c.is_control() || "\"'`<>()[]{}|,;:*=!?#“”‘’«»".contains(c);
    let endings = [".markdown", ".md"];
    let ending = endings.iter().find(|e| text[dot..].starts_with(**e))?;
    let end = dot + ending.len();
    let mut after = text[end..].chars();
    let goes_on = match after.next() {
        Some('.') => after.next().is_some_and(char::is_alphanumeric),
        Some(c) => c.is_alphanumeric() || "_-/\\~+$%&@".contains(c),
        None => false,
    };
    if goes_on {
        return None;
    }
    let from = text.floor_char_boundary(dot.saturating_sub(LONGEST));
    let last = text[from..dot].char_indices().rfind(|(_, c)| around(*c));
    let mut start = last.map_or(from, |(i, c)| from + i + c.len_utf8());
    // This is how a file is mentioned to some agents.
    start += usize::from(text[start..].starts_with('@'));
    let path = &text[start..end];
    // The end of an address, or of a path with a part that was left out, such as `<name>/README.md`.
    let is_rest = path.starts_with("//")
        || path.starts_with('/') && text[..start].ends_with(['*', '>', '}', ']', ')']);
    (!is_rest && !path.starts_with('$') && is_document(path)).then_some(start..end)
}

#[cfg(test)]
mod tests;
