mod cdp;
mod files;
mod read;
#[cfg(test)]
mod tests;

use crate::links::sync::ImportedLink;
use bc_proto::{CallError, ErrorCode, Reply};
use cdp::Connection;
pub use cdp::directory;
pub use files::expand;
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{OnceCell, Semaphore};

type Answer<T> = Result<T, CallError>;
const NO_CHROME: &str = "Can't reach Chrome. Open it and turn on remote debugging at chrome://inspect/#remote-debugging.";
const REFUSED: &str = "Chrome didn't allow it. Read again, and it asks once more.";
const ENDED: &str = "The connection to Chrome ended. Try again.";
const GONE: &str = "This tab is no longer there. Read the list again.";
const SLOW: &str = "The page doesn't answer. Look at it in Chrome.";
const LARGE: &str = "The page is too large. Select a part of it, and only that is read.";
const EMPTY: &str = "The page has no text to read.";

fn fault(message: &str) -> CallError {
    let code = match message {
        GONE | NO_CHROME => ErrorCode::NotFound,
        REFUSED => ErrorCode::Denied,
        _ => ErrorCode::Internal,
    };
    CallError {
        code,
        message: message.into(),
    }
}

#[derive(Debug)]
pub enum Wish {
    /// With those of private windows too, or without.
    Tabs { private: bool },
    /// Read this one and keep a copy.
    Keep(String),
}

type Attempt = Shared<BoxFuture<'static, Answer<Connection>>>;

pub struct Browser {
    pub home: PathBuf,
    chrome: Option<PathBuf>,
    connection: Option<Attempt>,
    reads: Arc<Semaphore>,
    previous: Arc<OnceCell<u64>>,
    issued: u64,
}

impl Browser {
    pub fn new(home: &Path, chrome: Option<PathBuf>) -> Self {
        Self {
            home: home.to_owned(),
            chrome,
            connection: None,
            reads: Arc::new(Semaphore::new(4)),
            previous: Arc::default(),
            issued: 0,
        }
    }

    // The hub gives out places before any task can overtake another.
    pub fn call(&mut self, wish: Wish) -> impl Future<Output = Answer<Reply>> + Send + 'static {
        let connection = self.connect(|chrome| cdp::connect(chrome).boxed().shared());
        let home = self.home.clone();
        let reads = self.reads.clone();
        let previous = self.previous.clone();
        if matches!(wish, Wish::Keep(_)) {
            self.issued += 1;
        }
        let issued = self.issued;
        async move {
            let connection = connection.await?;
            let target = match wish {
                Wish::Tabs { private } => return connection.list(private).await,
                Wish::Keep(target) => target,
            };
            let _permit = reads.acquire().await.map_err(|_| fault(ENDED))?;
            let base = previous
                .get_or_try_init(|| {
                    let home = home.clone();
                    async move {
                        tokio::task::spawn_blocking(move || files::last(&home))
                            .await
                            .map_err(files::failure)?
                            .map_err(files::failure)
                    }
                })
                .await?;
            let number = base
                .checked_add(issued)
                .ok_or_else(|| files::failure("No tab numbers left"))?;
            let page = connection.read(&target).await?;
            tokio::task::spawn_blocking(move || files::keep(&home, number, page))
                .await
                .map_err(files::failure)?
                .map(Reply::Tab)
                .map_err(files::failure)
        }
    }

    /// What still waits for an answer gets it. After that nobody holds the connection.
    pub fn leave(&mut self) {
        self.connection = None;
    }

    /// Reads X bookmarks via Chrome remote debugging, reusing the open CDP connection.
    pub fn bookmarks(
        &mut self,
        max_items: u32,
    ) -> impl Future<Output = Answer<Vec<ImportedLink>>> + Send + 'static {
        let connection = self.connect(|chrome| cdp::connect(chrome).boxed().shared());
        async move {
            let connection = connection.await?;
            connection.bookmarks(max_items).await
        }
    }

    fn connect(&mut self, start: impl FnOnce(Option<PathBuf>) -> Attempt) -> Attempt {
        if let Some(connection) = &self.connection {
            match connection.peek() {
                None => return connection.clone(),
                Some(Ok(open)) if !open.closed() => return connection.clone(),
                _ => {}
            }
        }
        self.connection.insert(start(self.chrome.clone())).clone()
    }
}
