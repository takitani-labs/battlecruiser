//! The conversations that agents have on disk. The engines read them, and a thread can go on with one.

use crate::core::past::{Found, News, Which};
use crate::hub::{Engines, person};
use crate::orchestrators::{self, TakenPast};
use crate::pictures::Pictures;
use crate::relocate::{self, Clues};
use crate::system::{free, mounts};
use crate::worktree::{Git, Worktree, make};
use crate::{db, folders};
use bc_engine::{Engine, Event, NewPart, Past, Telling, Told, system::text};
use bc_proto::{Account, Blocked, CallError, Content, ErrorCode, Session, Sessions};
use std::collections::{HashMap, HashSet};
use std::io;
use std::iter::Peekable;
use std::path::{Path, PathBuf};
use tokio::sync::{oneshot, watch};

/// So much comes at once: others wait for the daemon meanwhile.
const EVENTS: usize = 64;
const BYTES: usize = 256 * 1024;
/// So much goes into the log of the database before it is brought in, with what the row of an event takes at least.
const LOG: usize = 4 * 1024 * 1024;
const ROW: usize = 256;
/// So much has to stay free besides: the daemon writes for other threads meanwhile, and everything twice for a while.
const SPARE: u64 = 16 * 1024 * 1024;

fn homes(accounts: &[Account], engine: &dyn Engine) -> Vec<PathBuf> {
    let accounts = accounts.iter().filter(|a| a.engine == engine.name());
    accounts.map(|a| a.home.clone().into()).collect()
}

/// All that `accounts` have, without those that a thread has.
pub fn list(
    engines: &Engines,
    accounts: &[Account],
    taken: &HashSet<Which>,
    unused: &[String],
    projects: &[PathBuf],
    scratch: &Path,
) -> Sessions {
    let far = mounts().into_iter().filter(|m| m.far);
    let far: Vec<_> = far.map(|m| m.path).collect();
    let mut exists_cache = HashMap::<PathBuf, bool>::new();
    let mut is_there = |folder: &Path| -> bool {
        if let Some(&yes) = exists_cache.get(folder) {
            return yes;
        }
        // Nobody waits for a server that is gone.
        let far = far.iter().any(|mount| folder.starts_with(mount));
        let yes = folder.is_absolute() && (far || folder.is_dir());
        exists_cache.insert(folder.to_path_buf(), yes);
        yes
    };
    let mut result = Sessions::default();
    let mut raw: Vec<(usize, Past)> = Vec::new();
    let mut taken_past: Vec<TakenPast> = Vec::new();
    let mut missing: HashMap<PathBuf, Clues> = HashMap::new();
    let mut any_relocates = false;

    for (index, engine) in engines.iter().enumerate() {
        let name = engine.name();
        let Some(list) = engine.past(&homes(accounts, &**engine)) else {
            continue;
        };
        result.unused += unused.iter().filter(|e| *e == name).count();
        let mut errors = list.errors.into_iter();
        if let Some(mut first) = errors.next() {
            if errors.len() > 0 {
                first.push_str(&format!(", and {} more", errors.len()));
            }
            result.failed.push((engine.title().into(), first));
        }
        for past in list.sessions {
            if taken.contains(&(name.to_owned(), past.id.clone())) {
                taken_past.push(TakenPast {
                    engine: name.to_owned(),
                    title: past.title,
                    folder: past.folder.as_deref().map(text).unwrap_or_default(),
                });
                continue;
            }
            if let Some(folder) = &past.folder {
                if crate::brief::is_brief_dir(folder, scratch) {
                    continue;
                }
                if !is_there(folder) && folder.is_absolute() {
                    if engine.relocates() {
                        any_relocates = true;
                    }
                    missing.entry(folder.clone()).or_default().record(&past);
                }
            }
            raw.push((index, past));
        }
    }

    let relocated = if any_relocates && !missing.is_empty() {
        let person = person();
        relocate::resolve(&mut missing, projects, person.as_deref(), &far)
    } else {
        HashMap::new()
    };

    for (index, past) in raw {
        let engine = &engines[index];
        let name = engine.name();
        let can = |home: &PathBuf| {
            accounts
                .iter()
                .any(|a| a.in_use() && a.engine == name && home == Path::new(&a.home))
        };
        let orig = past.folder.unwrap_or_default();
        let (folder, moved_from, exists) = if is_there(&orig) {
            (text(&orig), None, true)
        } else if engine.relocates()
            && let Some(found) = relocated.get(&orig)
        {
            (text(found), Some(text(&orig)), true)
        } else {
            (text(&orig), None, false)
        };
        let blocked = if !exists {
            Some(Blocked::NoFolder)
        } else if !past.homes.iter().any(can) {
            Some(Blocked::NoAccount)
        } else {
            None
        };
        result.sessions.push(Session {
            engine: name.into(),
            agent: engine.title().into(),
            copies: engine.copies(),
            id: past.id,
            title: past.title,
            folder,
            moved_from,
            last: past.last,
            person: past.person,
            running: past.running,
            blocked,
        });
    }
    result.sources = orchestrators::list(
        engines,
        accounts,
        taken,
        unused,
        &result.sessions,
        &taken_past,
        &mut result.failed,
    );
    result
}

/// Reads one of `accounts` from its beginning and says how that ended, unless nobody wants to know any more. The thread
/// goes into `database`. What its agent looked at is kept, as while one runs.
#[allow(clippy::too_many_arguments)]
pub fn read(
    engines: &Engines,
    pictures: &Pictures,
    accounts: &[Account],
    stop: watch::Receiver<bool>,
    id: &Which,
    folder: Option<&str>,
    projects: &[PathBuf],
    database: &Path,
    tell: impl Fn(News),
) {
    let (found, mut told) = match begin(engines, accounts, stop, id, folder, projects, database) {
        Ok(Some(begun)) => begun,
        Ok(None) => return,
        Err(error) => return tell(News::Over(Err(error))),
    };
    let copies = found.copies;
    let over = pass_on(found, &mut told, pictures, database, &tell);
    // An agent can need seconds to end. That matters only to a thread that goes on in the session itself.
    let _ends = copies.then_some(told);
    if let Some(over) = over {
        tell(News::Over(over));
    }
}

/// Nothing if nobody wants to know any more.
fn begin(
    engines: &Engines,
    accounts: &[Account],
    stop: watch::Receiver<bool>,
    id: &Which,
    folder: Option<&str>,
    projects: &[PathBuf],
    database: &Path,
) -> Result<Option<(Found, Peekable<Told>)>, CallError> {
    let (found, bytes, told) = find(engines, accounts, id, folder, projects)?;
    // A thread takes less than the file that it is made of. The daemon ends when the disk is full.
    let need = bytes.saturating_add(SPARE);
    if free(database).is_some_and(|free| free < need) {
        let message = format!(
            "The disk is almost full. To continue this session, {} MB have to be free.",
            need.div_ceil(1_000_000)
        );
        let code = ErrorCode::Internal;
        return Err(CallError { code, message });
    }
    if *stop.borrow() {
        return Ok(None);
    }
    let told = match told {
        Telling::File(told) => told,
        Telling::Agent(launch, teller) => {
            crate::agent::past::start(launch, teller, stop).map_err(|why| unreadable(&why))?
        }
    };
    let mut told = told.peekable();
    match told.peek() {
        Some(Ok(_)) => Ok(Some((found, told))),
        Some(Err(error)) => Err(unreadable(error)),
        None => {
            let message = "Nobody said anything in this session.".into();
            let code = ErrorCode::Internal;
            Err(CallError { code, message })
        }
    }
}

fn pass_on(
    found: Found,
    told: &mut Peekable<Told>,
    pictures: &Pictures,
    database: &Path,
    tell: impl Fn(News),
) -> Option<Result<(), CallError>> {
    let (more, mut room) = oneshot::channel();
    tell(News::Found(found, more));
    let pictures = pictures.for_many();
    let mut log = 0_usize;
    loop {
        let (mut part, mut bytes) = (vec![], 0);
        while part.len() < EVENTS
            && bytes < BYTES
            && let Some(next) = told.next()
        {
            let (at, mut event) = match next {
                Ok(next) => next,
                Err(why) => {
                    room.blocking_recv().ok()?;
                    return Some(Err(unreadable(&why)));
                }
            };
            pictures.take_in(std::slice::from_mut(&mut event));
            bytes = bytes.saturating_add(size(&event));
            part.push((at, event));
        }
        room.blocking_recv().ok()?;
        if part.is_empty() || log >= LOG {
            // The core does it itself when this fails.
            let _ = db::settle(database);
            log = 0;
        }
        if part.is_empty() {
            // Its end waits for the disk, and so for all of it.
            return Some(pictures.settle().map_err(|why| unreadable(&why)));
        }
        log = log.saturating_add(bytes + part.len() * ROW);
        let (more, next) = oneshot::channel();
        tell(News::Told(part, more));
        room = next;
    }
}

fn find(
    engines: &Engines,
    accounts: &[Account],
    id: &Which,
    override_folder: Option<&str>,
    projects: &[PathBuf],
) -> Result<(Found, u64, Telling), CallError> {
    let env: bc_engine::Env = std::env::vars_os().collect();
    let Some(engine) = engines.iter().find(|engine| engine.name() == id.0) else {
        return Err(CallError {
            code: ErrorCode::NotFound,
            message: "This session is not there any more.".into(),
        });
    };
    let target = match override_folder.filter(|_| engine.relocates()) {
        Some(path) => {
            Some(folders::project(path).map_err(|why| folder_error(Path::new(path), why))?)
        }
        None => None,
    };
    let override_path = target.as_ref().map(|(path, _)| Path::new(path.as_str()));
    let Some(found) = engine
        .tell(&homes(accounts, &**engine), &env, &id.1, override_path)
        .transpose()
    else {
        return Err(CallError {
            code: ErrorCode::NotFound,
            message: "This session is not there any more.".into(),
        });
    };
    let (past, mut told) = found.map_err(|why| unreadable(&why))?;
    let folder = match target {
        Some(target) => target,
        None => {
            let orig = past.folder.clone().unwrap_or_default();
            match folders::project(&text(&orig)) {
                Ok(folder) => folder,
                Err(why)
                    if why.code == ErrorCode::NotFound
                        && engine.relocates()
                        && orig.is_absolute() =>
                {
                    let far: Vec<_> = mounts()
                        .into_iter()
                        .filter(|m| m.far)
                        .map(|m| m.path)
                        .collect();
                    let person = person();
                    match relocate::resolve_one(&past, projects, person.as_deref(), &far) {
                        Some(moved) => {
                            let resolved = folders::project(&text(&moved))
                                .map_err(|err| folder_error(&moved, err))?;
                            if let Some((_, retold)) = engine
                                .tell(
                                    &homes(accounts, &**engine),
                                    &env,
                                    &id.1,
                                    Some(Path::new(&resolved.0)),
                                )
                                .map_err(|err| unreadable(&err))?
                            {
                                told = retold;
                            }
                            resolved
                        }
                        None => return Err(folder_error(&orig, why)),
                    }
                }
                Err(why) => return Err(folder_error(&orig, why)),
            }
        }
    };
    let found = Found {
        copies: engine.copies(),
        worktree: worktree(Path::new(&folder.0)).map(Box::new),
        folder,
        title: past.title,
        homes: past.homes,
    };
    Ok((found, past.bytes, told))
}

/// A session goes on without it when git does not answer.
fn worktree(folder: &Path) -> Option<((String, String), Worktree)> {
    let (project, worktree) = make::found(&Git::new(), folder).ok()??;
    Some((folders::project(&text(&project)).ok()?, worktree))
}

fn folder_error(folder: &Path, why: CallError) -> CallError {
    CallError {
        message: match why.code {
            ErrorCode::Denied => format!("Permission denied: {}", folder.display()),
            _ => format!("The folder of this session is gone: {}", folder.display()),
        },
        ..why
    }
}

fn unreadable(why: &io::Error) -> CallError {
    CallError {
        code: ErrorCode::Internal,
        message: format!("This session can't be read: {why}"),
    }
}

fn size(event: &Event) -> usize {
    match event {
        Event::Append { text, .. } => text.len(),
        Event::Item { content, parts, .. } => {
            let parts = parts
                .iter()
                .flatten()
                .map(|NewPart { text, .. }| text.len());
            let text = match content {
                Content::User(prompt) => prompt.text.len(),
                Content::Text(text) | Content::Thinking(text) => text.len(),
                Content::Tool(_) | Content::Notice(_) => 0,
            };
            parts.fold(text, usize::saturating_add)
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests;
