//! Read-only readers for external orchestrators (Herdr and T3 Code) so the person can browse and pick
//! sessions from them inside Continue.

mod herdr;
mod t3;
#[cfg(test)]
mod tests;

use crate::core::past::Which;
use crate::hub::{Engines, person};
use bc_engine::system::text;
use bc_proto::{Account, Blocked, Millis, Session, Source, SourceGroup, SourceSession};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Where external orchestrators keep their state on disk.
#[derive(Debug, Clone, Default)]
pub struct Locations {
    pub herdr: Option<PathBuf>,
    pub t3: Option<PathBuf>,
}

impl Locations {
    /// Looks beside `$HOME` only, so tests that override `HOME` never read the developer's live tools.
    pub fn discover() -> Self {
        let Some(home) = person() else {
            return Self::default();
        };
        let herdr = herdr_dir(&home);
        let t3 = {
            let dir = home.join(".t3").join("userdata");
            dir.join("statev2.sqlite").is_file().then_some(dir)
        };
        Self { herdr, t3 }
    }
}

fn herdr_dir(home: &Path) -> Option<PathBuf> {
    if let Some(config) = std::env::var_os("HERDR_CONFIG_PATH").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(config);
        if path.starts_with(home)
            && let Some(parent) = path.parent()
            && herdr::has_state(parent)
        {
            return Some(parent.to_path_buf());
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        let dir = PathBuf::from(xdg).join("herdr");
        if dir.starts_with(home) && herdr::has_state(&dir) {
            return Some(dir);
        }
    }
    let default = home.join(".config").join("herdr");
    herdr::has_state(&default).then_some(default)
}

/// Minimal metadata of sessions already imported into Battlecruiser, used so title-matched
/// orchestrator panes recognize them as already imported instead of showing as unmatched.
#[derive(Debug, Clone)]
pub struct TakenPast {
    pub engine: String,
    pub title: String,
    pub folder: String,
}

/// Reads all external orchestrators present on this machine, cross-referencing them against the
/// sessions already discovered by the engines on disk.
pub fn list(
    engines: &Engines,
    accounts: &[Account],
    taken: &HashSet<Which>,
    unused: &[String],
    disk: &[Session],
    taken_past: &[TakenPast],
    failed: &mut Vec<(String, String)>,
) -> Vec<Source> {
    list_from(
        &Locations::discover(),
        engines,
        accounts,
        taken,
        unused,
        disk,
        taken_past,
        failed,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn list_from(
    locations: &Locations,
    engines: &Engines,
    accounts: &[Account],
    taken: &HashSet<Which>,
    unused: &[String],
    disk: &[Session],
    taken_past: &[TakenPast],
    failed: &mut Vec<(String, String)>,
) -> Vec<Source> {
    let catalog = Catalog::new(engines, accounts, taken, unused, disk, taken_past);
    let mut sources = Vec::new();
    if let Some(dir) = &locations.herdr {
        match herdr::read(dir, &catalog) {
            Ok(Some(source)) => sources.push(source),
            Ok(None) => {}
            Err(why) => failed.push(("Herdr".into(), why)),
        }
    }
    if let Some(dir) = &locations.t3 {
        match t3::read(dir, &catalog) {
            Ok(Some(source)) => sources.push(source),
            Ok(None) => {}
            Err(why) => failed.push(("T3 Code".into(), why)),
        }
    }
    sources
}

pub(crate) enum Resolved {
    AlreadyImported,
    Session(Box<SourceSession>),
}

pub(crate) struct Catalog<'a> {
    by_key: HashMap<(&'a str, &'a str), &'a Session>,
    by_engine: HashMap<&'a str, Vec<&'a Session>>,
    taken_by_engine: HashMap<&'a str, Vec<&'a TakenPast>>,
    titles: HashMap<&'a str, &'a str>,
    copies: HashMap<&'a str, bool>,
    used_engines: HashSet<&'a str>,
    unused_engines: HashSet<&'a str>,
    taken: &'a HashSet<Which>,
}

impl<'a> Catalog<'a> {
    fn new(
        engines: &'a Engines,
        accounts: &'a [Account],
        taken: &'a HashSet<Which>,
        unused: &'a [String],
        disk: &'a [Session],
        taken_past: &'a [TakenPast],
    ) -> Self {
        let mut by_key = HashMap::with_capacity(disk.len());
        let mut by_engine: HashMap<&'a str, Vec<&'a Session>> = HashMap::new();
        for session in disk {
            by_key.insert((session.engine.as_str(), session.id.as_str()), session);
            by_engine
                .entry(session.engine.as_str())
                .or_default()
                .push(session);
        }
        let mut taken_by_engine: HashMap<&'a str, Vec<&'a TakenPast>> = HashMap::new();
        for past in taken_past {
            taken_by_engine
                .entry(past.engine.as_str())
                .or_default()
                .push(past);
        }
        let mut titles = HashMap::new();
        let mut copies = HashMap::new();
        for engine in engines.iter() {
            titles.insert(engine.name(), engine.title());
            copies.insert(engine.name(), engine.copies());
        }
        let used_engines = accounts
            .iter()
            .filter(|a| a.in_use())
            .map(|a| a.engine.as_str())
            .collect();
        let unused_engines = unused.iter().map(String::as_str).collect();
        Self {
            by_key,
            by_engine,
            taken_by_engine,
            titles,
            copies,
            used_engines,
            unused_engines,
            taken,
        }
    }

    pub(crate) fn agent_title(&self, engine: &str) -> String {
        if let Some(&title) = self.titles.get(engine) {
            return title.into();
        }
        match engine {
            "claude" => "Claude Code".into(),
            "codex" => "Codex".into(),
            "antigravity" => "Antigravity".into(),
            "kimi" => "Kimi".into(),
            "grok" => "Grok".into(),
            "gemini" => "Gemini".into(),
            "opencode" => "OpenCode".into(),
            "muse" => "Muse".into(),
            other => other.into(),
        }
    }

    pub(crate) fn engine_copies(&self, engine: &str) -> bool {
        self.copies.get(engine).copied().unwrap_or(false)
    }

    pub(crate) fn is_taken(&self, engine: &str, id: &str) -> bool {
        self.taken.contains(&(engine.to_owned(), id.to_owned()))
    }

    /// Resolves an explicit `(engine, id)` recorded by an orchestrator against the disk sessions.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_explicit(
        &self,
        engine: &str,
        id: &str,
        title: Option<&str>,
        detail: Option<String>,
        folder: &str,
        last: Millis,
        status: Option<String>,
        running: bool,
    ) -> Resolved {
        if self.is_taken(engine, id) {
            return Resolved::AlreadyImported;
        }
        if let Some(&disk) = self.by_key.get(&(engine, id)) {
            let mut session = disk.clone();
            if let Some(name) = title.map(str::trim).filter(|s| !s.is_empty()) {
                session.title = name.to_owned();
            }
            session.running |= running;
            let detail = detail.filter(|d| !same_text(d, &session.title));
            return Resolved::Session(Box::new(SourceSession {
                session,
                detail,
                status,
                suggested: false,
            }));
        }
        let blocked = if !self.used_engines.contains(engine) || self.unused_engines.contains(engine)
        {
            Some(Blocked::NoAccount)
        } else {
            Some(Blocked::NoSession)
        };
        let title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_owned();
        let detail = detail.filter(|d| !same_text(d, &title));
        Resolved::Session(Box::new(SourceSession {
            session: Session {
                engine: engine.into(),
                agent: self.agent_title(engine),
                copies: self.engine_copies(engine),
                id: id.into(),
                title,
                folder: normalize_path(folder),
                moved_from: None,
                last,
                person: true,
                running,
                blocked,
            },
            detail,
            status,
            suggested: false,
        }))
    }

    /// Conservatively matches an agent pane without an explicit session id (such as a live Codex
    /// pane in Herdr) against disk sessions by folder and title. Recognizes already-imported
    /// sessions and returns `Blocked::NoSession` when no unique match is found.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_by_title(
        &self,
        engine: &str,
        tab_title: Option<&str>,
        terminal_title: Option<&str>,
        folder: &str,
        status: Option<String>,
        running: bool,
    ) -> Resolved {
        let topic = terminal_title
            .map(|raw| extract_topic(engine, raw))
            .filter(|s| !s.is_empty());
        let matched = topic.and_then(|topic| self.match_unique(engine, topic, folder));

        if let Some(disk) = matched {
            let mut session = disk.clone();
            let chosen_title = tab_title.map(str::trim).filter(|s| !s.is_empty()).or(topic);
            if let Some(name) = chosen_title {
                session.title = name.to_owned();
            }
            session.running |= running;
            let detail = topic
                .map(str::to_owned)
                .or_else(|| {
                    terminal_title
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                })
                .filter(|d| !same_text(d, &session.title));
            return Resolved::Session(Box::new(SourceSession {
                session,
                detail,
                status,
                suggested: true,
            }));
        }

        if topic.is_some_and(|topic| self.matches_taken(engine, topic, folder)) {
            return Resolved::AlreadyImported;
        }

        let title = tab_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(topic)
            .unwrap_or_default()
            .to_owned();
        let detail = topic.map(str::to_owned).filter(|d| !same_text(d, &title));
        let blocked = if !self.used_engines.contains(engine) {
            Some(Blocked::NoAccount)
        } else {
            Some(Blocked::NoSession)
        };
        Resolved::Session(Box::new(SourceSession {
            session: Session {
                engine: engine.into(),
                agent: self.agent_title(engine),
                copies: self.engine_copies(engine),
                id: String::new(),
                title,
                folder: normalize_path(folder),
                moved_from: None,
                last: 0,
                person: true,
                running,
                blocked,
            },
            detail,
            status,
            suggested: false,
        }))
    }

    fn matches_taken(&self, engine: &str, topic: &str, folder: &str) -> bool {
        let Some(taken) = self.taken_by_engine.get(engine) else {
            return false;
        };
        let wanted = fold_key(topic);
        if wanted.chars().count() < 4 {
            return false;
        }
        let folder = normalize_path(folder);
        taken.iter().any(|past| {
            let title = fold_key(&past.title);
            title == wanted
                || (wanted.chars().count() >= 15
                    && !folder.is_empty()
                    && same_folder(&past.folder, &folder)
                    && title.starts_with(&wanted))
        })
    }

    fn match_unique(&self, engine: &str, topic: &str, folder: &str) -> Option<&'a Session> {
        let candidates = self.by_engine.get(engine)?;
        let wanted = fold_key(topic);
        if wanted.chars().count() < 4 {
            return None;
        }
        let folder = normalize_path(folder);
        let in_folder = |s: &&Session| {
            !folder.is_empty()
                && (same_folder(&s.folder, &folder)
                    || s.moved_from
                        .as_deref()
                        .is_some_and(|old| same_folder(old, &folder)))
        };

        // Pass 1: exact title + same folder.
        let exact_folder = unique(
            candidates
                .iter()
                .copied()
                .filter(|s| in_folder(s) && fold_key(&s.title) == wanted),
        );
        if exact_folder.is_some() {
            return exact_folder;
        }

        // Pass 2: exact title unique across the whole engine (handles moved/renamed repos).
        let exact_any = unique(
            candidates
                .iter()
                .copied()
                .filter(|s| fold_key(&s.title) == wanted),
        );
        if exact_any.is_some() {
            return exact_any;
        }

        // Pass 3: long truncated terminal title prefix in the same folder.
        if wanted.chars().count() >= 15 {
            let prefix_folder = unique(
                candidates
                    .iter()
                    .copied()
                    .filter(|s| in_folder(s) && fold_key(&s.title).starts_with(&wanted)),
            );
            if prefix_folder.is_some() {
                return prefix_folder;
            }
        }
        None
    }
}

fn unique<T>(mut iter: impl Iterator<Item = T>) -> Option<T> {
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}

/// Codex formats its OSC terminal title as `<thread title> | <folder name>`.
pub(crate) fn extract_topic<'a>(engine: &str, terminal_title: &'a str) -> &'a str {
    let trimmed = terminal_title.trim();
    if engine == "codex"
        && let Some((head, _)) = trimmed.rsplit_once(" | ")
        && !head.trim().is_empty()
    {
        return head.trim();
    }
    trimmed
}

pub(crate) fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let normalized = text(Path::new(trimmed));
    if normalized.len() > 1 {
        normalized.trim_end_matches('/').to_owned()
    } else {
        normalized
    }
}

pub(crate) fn folder_name(path: &str) -> String {
    let normalized = normalize_path(path);
    normalized
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(&normalized)
        .to_owned()
}

fn same_folder(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    let b = b.trim_end_matches('/');
    !a.is_empty() && a == b
}

pub(crate) fn same_text(a: &str, b: &str) -> bool {
    let a = fold_key(a);
    let b = fold_key(b);
    !a.is_empty() && a == b
}

pub(crate) fn fold_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for ch in s.trim().chars() {
        if ch.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
                space = true;
            }
        } else {
            space = false;
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

pub(crate) fn finish_source(
    id: &str,
    name: &str,
    groups: Vec<SourceGroup>,
    imported: usize,
) -> Option<Source> {
    let groups: Vec<_> = groups
        .into_iter()
        .filter(|g| !g.sessions.is_empty())
        .collect();
    if groups.is_empty() && imported == 0 {
        return None;
    }
    Some(Source {
        id: id.into(),
        name: name.into(),
        groups,
        imported,
    })
}
