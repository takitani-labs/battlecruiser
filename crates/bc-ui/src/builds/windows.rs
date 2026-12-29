use std::io;
use std::path::Path;

/// The system locks the file of a program that runs, so no other build comes there while a window looks.
pub struct News;

impl News {
    pub fn new() -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn watch(&self, _: &Path) {}

    pub async fn next(&self) -> io::Result<()> {
        std::future::pending().await
    }
}
