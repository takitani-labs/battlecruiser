//! The pictures that people wrote about and that agents looked at, as files named by what is in them. One that is there
//! is whole and never changes.

pub mod looks;
mod size;

use base64::{Engine as _, prelude::BASE64_STANDARD};
use bc_engine::Image;
use bc_proto::{CallError, ErrorCode, MAX_PICTURE_BYTES, Picture, PictureId};
use sha2::{Digest as _, Sha256};
use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub struct Pictures {
    dir: PathBuf,
    /// One at a time: two windows can hand over the same picture at once, or a person sends what an agent looks at.
    writing: Arc<Mutex<()>>,
    /// Every picture is on disk before anybody hears of it. For whoever brings many of them, `settle` does that at once.
    waits: bool,
}

/// What a file is says its start. Its name or the program it came from can be wrong.
fn media_type(file: &[u8]) -> Option<&'static str> {
    match file {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

fn digest(file: &[u8]) -> PictureId {
    PictureId(Sha256::digest(file).into())
}

fn no_picture(message: String) -> CallError {
    CallError {
        code: ErrorCode::NotAPicture,
        message,
    }
}

fn file(base64: &str) -> Result<Vec<u8>, CallError> {
    let file = BASE64_STANDARD
        .decode(base64)
        .map_err(|_| no_picture("The picture arrived damaged. Try adding it again.".into()))?;
    if file.len() > MAX_PICTURE_BYTES {
        let most = MAX_PICTURE_BYTES / 1_000_000;
        return Err(no_picture(format!("A picture can have {most} MB at most.")));
    }
    if media_type(&file).is_none() {
        return Err(no_picture(
            "Only PNG, JPEG, GIF and WebP pictures can be sent.".into(),
        ));
    }
    Ok(file)
}

fn gone() -> CallError {
    CallError {
        code: ErrorCode::NotFound,
        message: "This picture is no longer there.".into(),
    }
}

/// There is one writer, so what it has not finished has one name.
const PART: &str = "part";

fn put(path: &Path, bytes: &[u8], waits: bool) -> io::Result<()> {
    let part = path.with_file_name(PART);
    let result = put_by(&part, path, bytes, waits);
    if result.is_err() {
        // On a full disk every other one would leave its part too.
        let _ = fs::remove_file(part);
    }
    result
}

fn put_by(part: &Path, path: &Path, bytes: &[u8], waits: bool) -> io::Result<()> {
    if let Err(error) = fs::remove_file(part)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error);
    }
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(part)?;
    file.write_all(bytes)?;
    if waits {
        file.sync_all()?;
    }
    fs::rename(part, path)
}

impl Pictures {
    pub fn new(dir: PathBuf) -> Self {
        // A daemon that ended in the middle left it.
        let _ = fs::remove_file(dir.join(PART));
        Self {
            dir,
            writing: Arc::default(),
            waits: true,
        }
    }

    /// The same ones, for whoever brings many.
    pub fn for_many(&self) -> Self {
        Self {
            dir: self.dir.clone(),
            writing: self.writing.clone(),
            waits: false,
        }
    }

    /// Waits until all that was written is on disk.
    pub fn settle(&self) -> io::Result<()> {
        match File::open(&self.dir) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            dir => Ok(rustix::fs::syncfs(dir?)?),
        }
    }

    fn path(&self, id: PictureId, small: bool) -> PathBuf {
        let end = if small { ".small" } else { "" };
        self.dir.join(format!("{id}{end}"))
    }

    /// One that only an agent had. A phone reads what people sent, and by its file it is known which one that is.
    fn seen(&self, id: PictureId) -> PathBuf {
        self.dir.join(format!("{id}.seen"))
    }

    pub fn keep(
        &self,
        data: &str,
        small: Option<&str>,
        width: u32,
        height: u32,
    ) -> Result<Picture, CallError> {
        let data = file(data)?;
        let small = small.map(file).transpose()?;
        let id = digest(&data);
        let _one = self.alone();
        self.write(id, Some((self.path(id, false), &data)), small.as_deref())
            .map_err(|error| CallError {
                code: ErrorCode::Internal,
                message: format!("The picture could not be stored: {error}"),
            })?;
        // It has the other name now.
        let _ = fs::remove_file(self.seen(id));
        Ok(Picture {
            id,
            width,
            height,
            bytes: data.len() as u64,
        })
    }

    /// The version for lists of a picture that is there without one.
    pub fn keep_small(&self, id: PictureId, small: &str) -> Result<(), CallError> {
        let small = file(small)?;
        let _one = self.alone();
        if !self.has(id) {
            return Err(gone());
        }
        self.write(id, None, Some(&small))
            .map_err(|error| CallError {
                code: ErrorCode::Internal,
                message: format!("The small picture could not be stored: {error}"),
            })
    }

    pub fn alone(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Only for who is `alone`.
    fn write(
        &self,
        id: PictureId,
        original: Option<(PathBuf, &[u8])>,
        small: Option<&[u8]>,
    ) -> io::Result<()> {
        let original =
            original.filter(|(path, data)| !fs::read(path).is_ok_and(|kept| kept == *data));
        let small = small.filter(|_| !self.path(id, true).is_file());
        if original.is_none() && small.is_none() {
            return Ok(());
        }
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        if let Some(small) = small {
            put(&self.path(id, true), small, self.waits)?;
        }
        if let Some((path, data)) = original {
            put(&path, data, self.waits)?;
        }
        // What names the picture may be on disk a moment later.
        match self.waits {
            true => File::open(&self.dir)?.sync_all(),
            false => Ok(()),
        }
    }

    fn has(&self, id: PictureId) -> bool {
        self.seen(id).is_file() || self.path(id, false).is_file()
    }

    /// As it was kept. What somebody wrote into its file later is not the picture.
    fn original(&self, id: PictureId) -> io::Result<Vec<u8>> {
        // It gets the other name before it loses this one.
        let file = match fs::read(self.seen(id)) {
            Err(error) if error.kind() == ErrorKind::NotFound => fs::read(self.path(id, false)),
            read => read,
        }?;
        if digest(&file) != id {
            let why = "The file of a picture was changed";
            return Err(io::Error::new(ErrorKind::InvalidData, why));
        }
        Ok(file)
    }

    /// The version for lists where there is one.
    fn small(&self, id: PictureId) -> io::Result<Vec<u8>> {
        match fs::read(self.path(id, true)) {
            Err(error) if error.kind() == ErrorKind::NotFound => self.original(id),
            // It is a version of nothing.
            Ok(_) if !self.has(id) => Err(ErrorKind::NotFound.into()),
            read => read,
        }
    }

    /// `sent`: only if a person sent it.
    pub fn data(&self, id: PictureId, small: bool, sent: bool) -> Result<String, CallError> {
        if sent && !self.path(id, false).is_file() {
            return Err(gone());
        }
        let file = if small {
            self.small(id)
        } else {
            self.original(id)
        };
        let file = file.map_err(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::InvalidData => gone(),
            _ => CallError {
                code: ErrorCode::Internal,
                message: format!("This picture can't be read: {error}"),
            },
        })?;
        Ok(BASE64_STANDARD.encode(file))
    }

    /// In the order in which the message has them.
    pub fn images(&self, pictures: &[Picture]) -> io::Result<Vec<Image>> {
        let image = |picture: &Picture| {
            let file = self.original(picture.id)?;
            let media_type = media_type(&file).ok_or(ErrorKind::InvalidData)?;
            Ok(Image {
                media_type,
                base64: BASE64_STANDARD.encode(file),
            })
        };
        pictures.iter().map(image).collect()
    }
}

#[cfg(test)]
mod tests;
