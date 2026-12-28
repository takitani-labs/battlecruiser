//! What a click on a text can open.

use bc_proto::{home, tab_marks, tags};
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
    let mut all = Vec::new();
    web(text, 0..text.len(), &mut all);
    add_files(text, &mut all);
    let mut marks = Vec::new();
    if pictures > 0 {
        let tags = tags(text).filter(|(_, picture)| *picture < pictures);
        marks.extend(tags.map(|(range, picture)| (range, Link::Picture(picture))));
    }
    if text.contains("[Tab #")
        && let Some(dir) = home::home()
    {
        marks.extend(tab_marks(text).map(|(range, number, _)| {
            let path = home::tab(&dir, number);
            (
                range,
                Link::File(path.to_string_lossy().into_owned().into()),
            )
        }));
        marks.sort_by_key(|(r, _)| r.start);
    }
    if !marks.is_empty() {
        all.retain(|(r, _)| {
            let next = marks.partition_point(|(t, _)| t.end <= r.start);
            marks.get(next).is_none_or(|(t, _)| r.end <= t.start)
        });
        all.extend(marks);
        all.sort_by_key(|(r, _)| r.start);
    }
    all
}

pub fn web(text: &str, part: Range<usize>, links: &mut Vec<Found>) {
    let text = &text[..part.end];
    let mut cursor = part.start;
    while let Some(pos) = text[cursor..].find("http") {
        let start = cursor + pos;
        let tail = &text[start..];
        cursor = start + 4;
        if !(tail.starts_with("https://") || tail.starts_with("http://")) {
            continue;
        }
        let (mut round, mut square) = (0, 0);
        let end = tail
            .find(|c: char| {
                match c {
                    '(' => round += 1,
                    ')' => round -= 1,
                    '[' => square += 1,
                    ']' => square -= 1,
                    _ => {
                        return c.is_whitespace()
                            || matches!(c, '<' | '>' | '"' | '`' | '\u{feff}');
                    }
                }
                round < 0 || square < 0
            })
            .unwrap_or(tail.len());
        cursor = start + end;
        let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
        if !url.ends_with("://") {
            links.push((start..start + url.len(), Link::Web(url.into())));
        }
    }
}

pub fn add_files(text: &str, links: &mut Vec<Found>) {
    let web = links.len();
    let mut end = 0;
    for (dot, _) in text.match_indices(".m") {
        let Some(at) = file(text, dot).filter(|at| at.start >= end) else {
            continue;
        };
        let before = links[..web].partition_point(|(r, _)| r.end <= at.start);
        if before == web || links[before].0.start >= at.end {
            let path = text[at.clone()].into();
            end = at.end;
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
