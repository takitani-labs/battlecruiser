//! What a click on a text can open.

mod paths;
pub use paths::paths;

use bc_proto::{home, link_marks, tab_marks, tags};
use gpui::SharedString;
use percent_encoding::percent_decode_str;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub path: SharedString,
    pub lines: Option<(u32, u32)>,
}

impl From<&str> for Named {
    fn from(path: &str) -> Self {
        Self {
            path: path.into(),
            lines: None,
        }
    }
}

impl From<String> for Named {
    fn from(path: String) -> Self {
        Self {
            path: path.into(),
            lines: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wish {
    Open,
    /// The text of a page, also when a click opens it in the browser.
    Source,
    Folder,
    Path,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Web(SharedString),
    File(Named),
    /// By its place in the message.
    Picture(usize),
}

#[derive(Default, Clone, Copy)]
pub(super) enum Allowed {
    #[default]
    All,
    NoFiles,
    Web,
}

impl Allowed {
    pub fn allows(self, link: &Link) -> bool {
        match self {
            Self::All => true,
            Self::NoFiles => !matches!(link, Link::File(_)),
            Self::Web => {
                matches!(link, Link::Web(url) if url.split_once(':').is_some_and(|(scheme, _)| {
                    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
                }))
            }
        }
    }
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
        let address = address.strip_prefix("file://").unwrap_or(address);
        let path = address.split(['#', '?']).next()?;
        // Agents write the line behind it, but a formatted text has no lines to go to.
        let text = path.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, ':' | '-'));
        if let Ok(text) = percent_decode_str(text).decode_utf8()
            && is_document(&text)
        {
            return (!text.contains("://")).then(|| Self::File(text.into_owned().into()));
        }
        let (name, lines) = address
            .match_indices([':', '#'])
            .find_map(|(at, mark)| {
                let (len, lines) = paths::lines(&address[at..])?;
                // `tel:123` names no file.
                let file = mark == "#" || address[..at].contains(['/', '.']);
                (file && at + len == address.len()).then_some((&address[..at], Some(lines)))
            })
            .unwrap_or((address, None));
        let name = name.split(['#', '?']).next()?;
        let path = percent_decode_str(name).decode_utf8().ok()?;
        if !path.contains(char::is_alphanumeric)
            || path.contains(char::is_control)
            || path.split('/').next()?.contains(':')
            || path.starts_with("//")
            || path.starts_with('/') && !paths::rooted(&path)
            || path.ends_with(".md")
            || path.ends_with(".markdown")
        {
            return None;
        }
        Some(Self::File(Named {
            path: path.into_owned().into(),
            lines,
        }))
    }
}

pub fn is_document(path: &str) -> bool {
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
    let mut extra = Vec::new();
    paths(text, 0..text.len(), false, &mut extra);
    add_files(text, &mut all, extra);
    let mut marks = Vec::new();
    if pictures > 0 {
        let tags = tags(text).filter(|(_, picture)| *picture < pictures);
        marks.extend(tags.map(|(range, picture)| (range, Link::Picture(picture))));
    }
    if (text.contains("[Tab #") || text.contains("[Link #"))
        && let Some(dir) = home::home()
    {
        marks.extend(tab_marks(text).map(|(range, number, _)| {
            let path = home::tab(&dir, number);
            (
                range,
                Link::File(path.to_string_lossy().into_owned().into()),
            )
        }));
        marks.extend(link_marks(text).map(|(range, number, _)| {
            let path = home::link(&dir, number);
            (
                range,
                Link::File(path.to_string_lossy().into_owned().into()),
            )
        }));
        marks.sort_by_key(|(r, _)| r.start);
    }
    if marks.is_empty() {
        return all;
    }
    merge(&mut marks, all);
    marks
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

pub fn add_files(text: &str, links: &mut Vec<Found>, extra: Vec<Found>) {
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
    merge(links, extra);
}

/// The links already there take precedence.
fn merge(links: &mut Vec<Found>, mut extra: Vec<Found>) {
    if !extra.is_empty() {
        extra.retain(|(r, _)| {
            let next = links.partition_point(|(t, _)| t.end <= r.start);
            links.get(next).is_none_or(|(t, _)| r.end <= t.start)
        });
        links.extend(extra);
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
