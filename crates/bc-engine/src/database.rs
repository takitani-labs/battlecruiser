//! The databases of agents. They are only read.

use crate::system::OsStrExt as _;
use rusqlite::{Connection, OpenFlags};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Without a trace beside the database.
pub fn open(path: &Path) -> io::Result<Connection> {
    let path = crate::system::real(path)?;
    let mut header = [0; 19];
    File::open(&path)?.read_exact(&mut header)?;
    // Even a read-only connection can create the log and its shared memory.
    let options = if header[18] == 2 {
        let sibling = |suffix: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        if sibling("-wal").try_exists()? {
            if !sibling("-shm").try_exists()? {
                return Err(io::Error::other("The write-ahead log has no -shm file."));
            }
            "mode=ro&readonly_shm=1"
        } else {
            "immutable=1"
        }
    } else {
        "mode=ro"
    };
    let mut uri = String::from("file:");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let db =
        Connection::open_with_flags(format!("{uri}?{options}"), flags).map_err(io::Error::other)?;
    db.busy_timeout(Duration::from_secs(1))
        .map_err(io::Error::other)?;
    Ok(db)
}
