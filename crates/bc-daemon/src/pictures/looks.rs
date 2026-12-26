//! What agents looked at. All of it comes from an agent, or from a tool that it called.

use super::{Pictures, digest, media_type, size::size};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_engine::{Event, NewPart, NewPicture, rows};
use bc_proto::{Format, Look, MAX_PICTURE_BYTES, MAX_PICTURES, Picture};
use std::fs::{self, File};
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

const MOST: u64 = MAX_PICTURE_BYTES as u64;
/// No path is longer. Everybody who opens the thread gets the names.
const LONGEST_NAME: usize = 4096;

pub fn any(events: &[Event]) -> bool {
    events
        .iter()
        .any(|event| parts(event).is_some_and(|parts| parts.iter().any(|p| p.picture.is_some())))
}

fn parts(event: &Event) -> Option<&Vec<NewPart>> {
    match event {
        Event::Item { parts, .. } => parts.as_ref(),
        _ => None,
    }
}

impl Pictures {
    /// Keeps the pictures in `events` and leaves in their place what a client needs to read them.
    pub fn take_in(&self, events: &mut [Event]) {
        for event in events {
            let Event::Item {
                parts: Some(parts), ..
            } = event
            else {
                continue;
            };
            let mut count = 0;
            parts.retain_mut(|part| {
                let Some(new) = part.picture.take() else {
                    return true;
                };
                count += 1;
                part.picture = (count <= MAX_PICTURES).then(|| NewPicture::Kept(self.look(new)));
                part.picture.is_some()
            });
            let more = match count.saturating_sub(MAX_PICTURES) {
                0 => continue,
                1 => "1 more picture was".into(),
                more => format!("{more} more pictures were"),
            };
            let text = format!("{more} left out: {MAX_PICTURES} of one result are kept.");
            rows::add(parts, Format::Plain, text);
        }
    }

    fn look(&self, new: NewPicture) -> Look {
        let (kept, file, original) = match new {
            NewPicture::Kept(look) => return look,
            NewPicture::Sent {
                base64,
                media_type,
                file,
                original,
            } => {
                let kind = rows::line(&media_type);
                let picture = decode(&base64).and_then(|bytes| self.keep_seen(&bytes, &kind));
                (picture, file, original)
            }
            NewPicture::Named(path) => {
                let picture = read(&path).and_then(|bytes| self.keep_seen(&bytes, ""));
                (picture, Some(path.to_string_lossy().into_owned()), None)
            }
        };
        // Some tools say the whole picture once more where its address belongs.
        let file = file.filter(|name| name.len() <= LONGEST_NAME && !name.starts_with("data:"));
        Look {
            kept,
            file,
            original,
        }
    }

    fn keep_seen(&self, file: &[u8], kind: &str) -> Result<Picture, String> {
        let bytes = file.len() as u64;
        if bytes == 0 {
            return Err("The picture is empty.".into());
        }
        if media_type(file).is_none() {
            let comma = if kind.is_empty() { "" } else { ", " };
            let size = in_words(bytes);
            return Err(format!(
                "A picture of a kind that cannot be shown ({kind}{comma}{size})."
            ));
        }
        let id = digest(file);
        let _one = self.alone();
        // Also when a person sent the same one: a phone can ask for that.
        if !self.path(id, false).is_file() {
            self.write(id, Some((self.seen(id), file)), None)
                .map_err(|error| format!("The picture could not be stored: {error}."))?;
        }
        let (width, height) = size(file).unwrap_or_default();
        Ok(Picture {
            id,
            width,
            height,
            bytes,
        })
    }
}

fn decode(base64: &str) -> Result<Vec<u8>, String> {
    if base64.len() as u64 / 4 * 3 > MOST + 2 {
        return Err(too_large());
    }
    let file = BASE64_STANDARD.decode(base64);
    let file = file.map_err(|_| "The picture arrived damaged.".to_owned())?;
    if file.len() as u64 > MOST {
        return Err(too_large());
    }
    Ok(file)
}

/// The path comes from an agent. Only a file is opened: another thing can wait for ever or do something when it is.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    let cannot = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => "The file is no longer there.".into(),
        _ => format!("The file can't be read: {error}."),
    };
    let no_file = "This is not a file.";
    if !fs::metadata(path).map_err(cannot)?.is_file() {
        return Err(no_file.into());
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(cannot)?;
    // It can be something else by now.
    if !file.metadata().map_err(cannot)?.is_file() {
        return Err(no_file.into());
    }
    let mut bytes = Vec::new();
    // What it says about its size can be wrong.
    file.take(MOST + 1)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    if bytes.len() as u64 > MOST {
        return Err(too_large());
    }
    Ok(bytes)
}

fn too_large() -> String {
    let most = MOST / 1_000_000;
    format!("The picture has more than {most} MB, which is the most that is kept.")
}

/// As the window writes it.
pub fn in_words(bytes: u64) -> String {
    match bytes {
        1 => "1 byte".into(),
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_064 => format!("{} KB", (bytes + 512) / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

#[cfg(test)]
mod tests;
