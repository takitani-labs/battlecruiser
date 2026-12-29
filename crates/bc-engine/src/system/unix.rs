use std::fs::Metadata;
use std::io;
pub use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

/// The number of the person that this process runs for.
pub fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

pub fn is_program(file: &Metadata) -> bool {
    file.is_file() && file.permissions().mode() & 0o111 != 0
}

/// The names that a program can have in a folder.
pub fn names(program: &str) -> Vec<String> {
    vec![program.into()]
}

/// The same for two links to one file.
pub fn identity(_: &Path, file: &Metadata) -> Option<(u64, u64)> {
    Some((file.dev(), file.ino()))
}

/// Without links and dots.
pub fn real(path: &Path) -> io::Result<PathBuf> {
    path.canonicalize()
}

/// A path as the windows know it.
pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The path that a window means.
pub fn native(path: &str) -> PathBuf {
    path.into()
}

/// A command line that signs in to an account: `var` set to its home, or to nothing for the usual one, then `command`.
pub fn sign_in(var: &str, home: Option<&Path>, person: Option<&Path>, command: &str) -> String {
    let Some(home) = home else {
        return format!("env -u {var} {command}");
    };
    let relative = person.and_then(|p| home.strip_prefix(p).ok());
    let name = relative.unwrap_or(home).to_string_lossy();
    let prefix = if relative.is_some() {
        if name.is_empty() { "~" } else { "~/" }
    } else {
        ""
    };
    let quoted = if name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c))
    {
        name.into_owned()
    } else {
        format!("'{}'", name.replace('\'', "'\\''"))
    };
    format!("{var}={prefix}{quoted} {command}")
}
