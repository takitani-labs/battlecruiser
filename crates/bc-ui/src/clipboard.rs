//! What a paste takes from the clipboard, and a picture that goes there.
//!
//! GPUI asks for text first and never mentions the picture beside it, and it waits for the other program for as long as
//! that likes. So the types are listed, and all of them are read, over a connection of our own.

mod give;
mod offer;

use bc_proto::MAX_PICTURES;
use gpui::{App, ClipboardEntry, ClipboardItem, Global, Image, ImageFormat};
use offer::{Offer, drain};
use std::fs::File;
use std::io::{self, PipeReader, Read as _};
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// For all that is read while nothing can be drawn. A program answers within some milliseconds, unless the machine is busy.
const SOON: Duration = Duration::from_secs(2);
/// A drawing program turns a photo into a PNG only now. For a large one that takes seconds, before the first byte.
const LATER: Duration = Duration::from_secs(15);
/// Of a file before it is looked at. A screenshot as a BMP is large.
const MAX_FILE: usize = 64 * 1024 * 1024;

/// The program sets it. A test has no compositor, and must never see the clipboard of the person who runs it.
pub struct Direct;
impl Global for Direct {}

pub(crate) enum Pasted {
    Text(String),
    Pictures(Vec<Source>),
    /// Why there is nothing to paste.
    Nothing(String),
}

/// A picture that has yet to be read.
pub(crate) enum Source {
    /// Another program writes into it.
    Pipe(PipeReader),
    File(PathBuf),
    Bytes(Vec<u8>),
}

impl Source {
    pub fn name(&self) -> Option<String> {
        match self {
            Self::File(path) => Some(path.file_name()?.to_string_lossy().into()),
            _ => None,
        }
    }

    /// Waits for the other program. Only for a background thread.
    pub fn read(self) -> Result<Vec<u8>, String> {
        let file = match self {
            Self::Bytes(bytes) => Ok(bytes),
            Self::File(path) => read(&path),
            Self::Pipe(pipe) => drain(pipe, MAX_FILE, Instant::now() + LATER),
        };
        match file {
            Ok(file) if file.is_empty() => Err("The picture is empty. Copy it again.".into()),
            Ok(file) => Ok(file),
            Err(error) => Err(why("picture", &error)),
        }
    }
}

fn why(what: &str, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::FileTooLarge => format!("The {what} is too large. It can have up to 64 MB."),
        io::ErrorKind::TimedOut => {
            format!("The program that holds the {what} does not answer. Copy it again.")
        }
        _ => format!("The {what} could not be read. Copy it again."),
    }
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    // Or opening a pipe waits for its other end.
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = vec![];
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// Text comes at once: what is typed after it must not overtake it.
pub(crate) fn paste(cx: &App) -> Pasted {
    match foreign(cx) {
        Some(offer) => pick(&offer.types, |kind| offer.ask(kind)),
        None => own(cx),
    }
}

/// `false` when the compositor keeps the clipboard to itself.
pub(crate) fn copy_picture(png: Vec<u8>, cx: &App) -> bool {
    if cx.has_global::<Direct>() {
        return give::picture(png).is_some();
    }
    let image = Image::from_bytes(ImageFormat::Png, png);
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
    true
}

/// For a field that takes nothing else.
pub(crate) fn text(cx: &App) -> Option<String> {
    let text = match foreign(cx) {
        Some(offer) => {
            let end = Instant::now() + SOON;
            text_of(&offer.types, end, |kind| offer.ask(kind))?.ok()?
        }
        None => cx.read_from_clipboard()?.text()?,
    };
    (!text.is_empty()).then_some(text)
}

/// What another program copied. To read what this window itself copied would wait for this very thread.
fn foreign(cx: &App) -> Option<Offer> {
    let offer = cx.has_global::<Direct>().then(Offer::current).flatten()?;
    // GPUI marks its own.
    let own = format!("pid/{}", std::process::id());
    (!offer.types.contains(&own)).then_some(offer)
}

/// GPUI's way, also for a compositor that keeps the clipboard to itself.
fn own(cx: &App) -> Pasted {
    let Some(item) = cx.read_from_clipboard() else {
        return Pasted::Nothing(NOTHING.into());
    };
    let text = item.text().unwrap_or_default();
    let picture = item.entries.into_iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(Source::Bytes(image.bytes)),
        _ => None,
    });
    match picture {
        Some(picture) if names_picture(&text, &[]) => Pasted::Pictures(vec![picture]),
        _ if text.is_empty() => Pasted::Nothing(NOTHING.into()),
        _ => Pasted::Text(text),
    }
}

const NOTHING: &str = "There is nothing to paste.";
const FILES: &str = "text/uri-list";
/// What can be decoded, the best first. The later names of a kind are older ones that some programs still use.
const PICTURES: [&str; 10] = [
    "image/png",
    "image/webp",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    "image/bmp",
    "image/x-bmp",
    "image/x-ms-bmp",
    "image/tiff",
    "image/tif",
];
const TEXTS: [&str; 4] = [
    "text/plain;charset=utf-8",
    "utf8_string",
    "text/plain",
    "string",
];

/// With `ask` a program starts to write what it holds of a type.
fn pick(types: &[String], ask: impl Fn(&str) -> io::Result<PipeReader>) -> Pasted {
    let end = Instant::now() + SOON;
    let files = now(types, &[FILES], end, &ask).and_then(|list| pictures(&list.ok()?));
    if let Some(files) = files {
        return if files.len() > MAX_PICTURES {
            let count = files.len();
            Pasted::Nothing(format!(
                "A message can hold {MAX_PICTURES} pictures. These are {count}."
            ))
        } else {
            Pasted::Pictures(files.into_iter().map(Source::File).collect())
        };
    }
    let text = text_of(types, end, &ask);
    let picture = find(types, &PICTURES);
    match (text, picture) {
        (Some(Ok(text)), Some(_)) if !names_picture(&text, types) => Pasted::Text(text),
        (_, Some(kind)) => match ask(kind) {
            Ok(pipe) => Pasted::Pictures(vec![Source::Pipe(pipe)]),
            Err(error) => Pasted::Nothing(why("picture", &error)),
        },
        (Some(Ok(text)), None) if !text.is_empty() => Pasted::Text(text),
        (Some(Err(error)), None) => Pasted::Nothing(why("text", &error)),
        _ => Pasted::Nothing(match types.iter().find(|t| t.starts_with("image/")) {
            Some(kind) => {
                format!("A picture of the type {kind} cannot be attached. Take a screenshot of it.")
            }
            None => NOTHING.into(),
        }),
    }
}

fn text_of(
    types: &[String],
    end: Instant,
    ask: impl Fn(&str) -> io::Result<PipeReader>,
) -> Option<io::Result<String>> {
    let bytes = now(types, &TEXTS, end, ask)?;
    Some(bytes.map(|bytes| String::from_utf8_lossy(&bytes).replace("\r\n", "\n")))
}

fn now(
    types: &[String],
    kinds: &[&str],
    end: Instant,
    ask: impl Fn(&str) -> io::Result<PipeReader>,
) -> Option<io::Result<Vec<u8>>> {
    let kind = find(types, kinds)?;
    Some(ask(kind).and_then(|pipe| drain(pipe, MAX_FILE, end)))
}

fn find<'a>(types: &'a [String], kinds: &[&str]) -> Option<&'a String> {
    let find = |kind| types.iter().find(|t| t.eq_ignore_ascii_case(kind));
    kinds.iter().copied().find_map(find)
}

/// Cells of a sheet come with a picture of them, and the text is meant. A lone address only says where a picture is from,
/// unless it is what the cell holds.
fn names_picture(text: &str, types: &[String]) -> bool {
    let text = text.trim();
    let sheet = find(types, &["text/rtf"]).is_some();
    let address = ["http://", "https://", "file://", "data:"]
        .iter()
        .any(|scheme| text.starts_with(scheme));
    text.is_empty() || (address && !sheet && !text.contains(char::is_whitespace))
}

/// The files of a list when all of them are pictures.
fn pictures(list: &[u8]) -> Option<Vec<PathBuf>> {
    let files: Vec<_> = list
        .split(|b| matches!(b, b'\r' | b'\n'))
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .map(|line| {
            let path = line.strip_prefix(b"file://")?;
            let path = path.strip_prefix(b"localhost").unwrap_or(path);
            let path = PathBuf::from(std::ffi::OsString::from_vec(unescape(path)));
            let extension = path.extension()?.to_str()?.to_ascii_lowercase();
            let known = [
                "png", "webp", "jpg", "jpeg", "gif", "bmp", "tif", "tiff", "heic", "heif", "avif",
                "svg",
            ];
            (path.is_absolute() && known.contains(&extension.as_str())).then_some(path)
        })
        .collect::<Option<_>>()?;
    (!files.is_empty()).then_some(files)
}

fn unescape(path: &[u8]) -> Vec<u8> {
    let mut bytes = vec![];
    let mut rest = path;
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .first_chunk::<2>()
            .filter(|_| first == b'%')
            .and_then(|code| str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        bytes.push(code.unwrap_or(first));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    bytes
}

#[cfg(test)]
mod tests;
