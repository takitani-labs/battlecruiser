use super::{Found, LONGEST, Link, Named};
use bc_proto::{MEDIA, PAGES};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

const TEXT: &[&str] = &[
    "sh", "bash", "zsh", "fish", "rs", "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "go",
    "c", "h", "cc", "cpp", "hpp", "cs", "java", "kt", "kts", "swift", "php", "dart", "scala",
    "groovy", "gradle", "proto", "zig", "py", "pyi", "rb", "sql", "lua", "json", "jsonc", "json5",
    "jsonl", "tf", "hcl", "tfvars", "toml", "yaml", "yml", "ini", "conf", "html", "htm", "xml",
    "vue", "svelte", "astro", "xaml", "csproj", "sln", "slnx", "props", "razor", "cshtml", "css",
    "scss", "less", "diff", "patch", "ps1", "txt",
];

impl Named {
    pub fn reads(&self) -> bool {
        super::is_document(&self.path)
            || ending(&self.path).is_some_and(|ext| TEXT.contains(&ext.as_str()))
    }

    /// Whether a browser shows it. One with lines is about its source.
    pub fn is_page(&self) -> bool {
        self.lines.is_none() && ending(&self.path).is_some_and(|ext| PAGES.contains(&ext.as_str()))
    }
}

fn ending(path: &str) -> Option<String> {
    let (stem, ext) = path.rsplit_once('.')?;
    (!stem.is_empty() && !stem.ends_with(['/', '.'])).then(|| ext.to_ascii_lowercase())
}

pub(super) fn rooted(path: &str) -> bool {
    static ROOTS: LazyLock<HashSet<String>> = LazyLock::new(|| {
        std::fs::read_dir("/")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    });
    path.split('/')
        .nth(1)
        .is_some_and(|part| ROOTS.contains(part))
}

fn word(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn number(text: &str) -> Option<(u32, &str)> {
    let end = text.bytes().take_while(u8::is_ascii_digit).count();
    (end > 0).then(|| (text[..end].parse().unwrap_or(u32::MAX), &text[end..]))
}

pub(super) fn lines(text: &str) -> Option<(usize, (u32, u32))> {
    let hash = text.starts_with("#L");
    let position = |s| {
        let (line, rest) = number(s)?;
        let column = if hash { 'C' } else { ':' };
        if let Some((_, after)) = rest.strip_prefix(column).and_then(number)
            && !after.starts_with(word)
        {
            return Some((line, after));
        }
        (!rest.starts_with(word)).then_some((line, rest))
    };
    let start = text.strip_prefix("#L").or_else(|| text.strip_prefix(':'))?;
    let (first, rest) = position(start)?;
    let range = rest.strip_prefix('-').and_then(|last| {
        let last = if hash {
            last.strip_prefix('L').unwrap_or(last)
        } else {
            last
        };
        position(last)
    });
    let (last, rest) = range.unwrap_or((first, rest));
    Some((text.len() - rest.len(), (first, first.max(last))))
}

fn names(path: &str, code: bool) -> bool {
    if path.starts_with(['-', '%'])
        || path.starts_with("//")
        || path.contains(['$', '\\', '…'])
        || !path.contains(word)
        || path
            .split('/')
            .any(|p| p.len() >= 3 && p.bytes().all(|b| b == b'.'))
    {
        return false;
    }
    if path.starts_with('/') {
        return rooted(path);
    }
    if path.starts_with("~/") || path.starts_with("./") || path.starts_with("../") {
        return true;
    }
    if path.ends_with('/') {
        return code;
    }
    let Some(ext) = ending(path) else {
        return false;
    };
    if !(1..=10).contains(&ext.len())
        || !ext.as_bytes()[0].is_ascii_alphabetic()
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return false;
    }
    path.contains('/') || code && (TEXT.contains(&ext.as_str()) || MEDIA.contains(&ext.as_str()))
}

/// One run of prose or one span of inline code.
pub fn paths(text: &str, part: Range<usize>, code: bool, out: &mut Vec<Found>) {
    let base = part.start;
    let text = &text[part];
    let around = |c: char| {
        c.is_whitespace()
            || c <= '\u{1f}'
            || c == '\u{7f}'
            || "\"'`<>()[]{}|,;:*=!?#“”‘’«»".contains(c)
    };
    let mut next = 0;
    for (end, separator) in text.match_indices(around).chain([(text.len(), "")]) {
        let mut start = next;
        next = end + separator.len();
        if start == end || out.last().is_some_and(|(r, _)| base + start < r.end) {
            continue;
        }
        let before = &text[..start];
        if before.ends_with(['*', '>', '}', ')', ']'])
            || before
                .strip_suffix(':')
                .is_some_and(|s| s.ends_with(|c: char| !c.is_whitespace()))
        {
            continue;
        }
        start += usize::from(text[start..].starts_with('@'));
        let path = text[start..end].trim_end_matches(['.', '…']);
        let whole = start + path.len() == end;
        if path.is_empty()
            || path.len() > LONGEST
            || path.ends_with(".md")
            || path.ends_with(".markdown")
            || !whole && path.ends_with('/')
            || whole && text[end..].starts_with(['*', '<', '{', '[', '('])
            || !names(path, code)
        {
            continue;
        }
        let mut to = start + path.len();
        let mut named = Named::from(path);
        if whole
            && !path.ends_with('/')
            && let Some((n, range)) = lines(&text[end..])
        {
            to += n;
            named.lines = Some(range);
        }
        out.push((base + start..base + to, Link::File(named)));
    }
}
