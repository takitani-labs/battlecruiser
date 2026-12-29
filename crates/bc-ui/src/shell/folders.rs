use crate::format::{count, counted, has_drive, is_whole, short_path};
use crate::rank;
use crate::store::CallFailed;
use bc_proto::{Entry, ErrorCode, Folder, Millis, Project, ProjectId, Recent};
use std::collections::HashMap;
use std::path::Path;

pub(super) fn parent(dir: &str) -> &str {
    Path::new(dir)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("/")
}

/// Beside the project that was added last.
pub(super) fn start<'a>(projects: impl Iterator<Item = &'a Project>, home: &'a str) -> &'a str {
    projects
        .filter(|p| is_whole(&p.path))
        .max_by_key(|p| p.id)
        .map_or(home, |p| parent(&p.path))
}

pub(super) fn with_slash(dir: &str) -> String {
    format!("{}/", short_path(dir).trim_end_matches('/'))
}

/// What a person types, with the slashes that all paths have here.
pub(super) fn typed(text: &str) -> String {
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into()
    }
}

/// Without a slash at its end, unless it is the top.
fn folder(path: &str) -> String {
    let path = path.trim_end_matches('/');
    let top = format!("{path}/");
    if path.is_empty() || top.len() == 3 && has_drive(&top) {
        top
    } else {
        path.into()
    }
}

pub(super) fn resolve(text: &str, base: &str, home: &str) -> (String, String) {
    // A whole path that is pasted or typed behind the one in the field takes its place.
    let mut slashes = text.rmatch_indices('/').map(|(at, _)| at);
    let drive = slashes.find(|at| has_drive(&text[at + 1..]));
    let again = text.rfind("//").max(text.rfind("/~/")).max(drive);
    let text = &text[again.map_or(0, |i| i + 1)..];
    if text == "~" {
        return (home.to_owned(), String::new());
    }
    let (prefix, filter) = text.rsplit_once('/').unwrap_or(("", text));
    let dir = if is_whole(text) {
        prefix.to_owned()
    } else if prefix == "~" {
        home.to_owned()
    } else if let Some(rest) = prefix.strip_prefix("~/") {
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        format!("{}/{prefix}", base.trim_end_matches('/'))
    };
    (folder(&dir), filter.into())
}

/// A folder that a word can find.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Known {
    pub path: String,
    pub name: String,
    /// 0 when nobody knows.
    pub last: Millis,
    pub repo: bool,
    pub project: Option<ProjectId>,
}

/// The folders that can become a project, the latest first, and behind them the projects.
#[derive(Default)]
pub(super) struct Finder {
    pub all: Vec<Known>,
    /// How many are no project yet.
    pub new: usize,
    names: Vec<String>,
    paths: Vec<String>,
}

impl Finder {
    pub fn new<'a>(recent: &[Recent], projects: impl Iterator<Item = &'a Project>) -> Self {
        let mut projects: HashMap<&str, &Project> =
            projects.map(|p| (p.path.as_str(), p)).collect();
        let (mut all, mut old) = (vec![], vec![]);
        for found in recent {
            let project = projects.remove(found.path.as_str());
            let name = project.map_or_else(|| name(&found.path), |p| p.name.clone());
            let known = Known {
                path: found.path.clone(),
                name,
                last: found.last,
                repo: found.repo,
                project: project.map(|p| p.id),
            };
            if project.is_some() {
                old.push(known)
            } else {
                all.push(known)
            }
        }
        let mut rest: Vec<_> = projects.into_values().collect();
        rest.sort_by_cached_key(|p| rank::fold(&p.name));
        old.extend(rest.into_iter().map(|p| Known {
            path: p.path.clone(),
            name: p.name.clone(),
            last: 0,
            repo: false,
            project: Some(p.id),
        }));
        let new = all.len();
        all.append(&mut old);
        Self {
            names: all.iter().map(|k| rank::fold(&k.name)).collect(),
            paths: all
                .iter()
                .map(|k| rank::fold(&short_path(&k.path)))
                .collect(),
            new,
            all,
        }
    }

    /// By name, then by words anywhere in the path.
    pub fn matches(&self, text: &str) -> Vec<usize> {
        let text = rank::fold(text.trim());
        let mut found = rank::rank(&text, &self.names);
        let words: Vec<_> = text.split_whitespace().collect();
        let mut rest = vec![true; self.all.len()];
        for i in &found {
            rest[*i] = false;
        }
        let rest = rest.into_iter().zip(&self.paths).enumerate();
        found.extend(
            rest.filter(|(_, (new, path))| *new && rank::has_words(&words, path))
                .map(|(i, _)| i),
        );
        found
    }
}

fn name(path: &str) -> String {
    let name = Path::new(path).file_name().and_then(|n| n.to_str());
    name.unwrap_or(path).into()
}

pub(super) struct Listing {
    pub path: String,
    repo: bool,
    entries: Vec<Entry>,
    names: Vec<String>,
    hidden: usize,
}

impl Listing {
    pub fn new(folder: Folder) -> Self {
        let mut rows: Vec<_> = folder
            .folders
            .into_iter()
            .map(|e| (rank::fold(&e.name), e))
            .collect();
        rows.sort_by(|a, b| rank::natural(&a.0, &b.0));
        let (names, entries): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let hidden = entries.iter().filter(|e| e.name.starts_with('.')).count();
        Self {
            path: self::folder(&folder.path),
            repo: folder.repo,
            entries,
            names,
            hidden,
        }
    }

    pub fn matches(&self, filter: &str) -> Vec<usize> {
        let mut found = if filter.is_empty() {
            (0..self.entries.len()).collect()
        } else {
            rank::rank(filter, &self.names)
        };
        if self.hidden > 0 && !filter.starts_with('.') {
            found.retain(|i| {
                self.entries
                    .get(*i)
                    .is_some_and(|e| !e.name.starts_with('.'))
            });
        }
        found
    }

    pub fn count(&self, shown: usize, dots: bool) -> String {
        let total = counted(self.entries.len() as u64, "folder");
        let mut line = format!("{} of {total}", count(shown as u64));
        if self.hidden > 0 && !dots {
            line.push_str(&format!(
                " · {} hidden, type . to show",
                count(self.hidden as u64)
            ));
        }
        line
    }

    pub fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    pub fn child(&self, e: &Entry) -> String {
        if cfg!(windows) && self.path == "/" {
            return format!("{}/", e.name);
        }
        format!("{}/{}", self.path.trim_end_matches('/'), e.name)
    }

    pub fn empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Enter {
    None,
    Garbled,
    Into(String),
    Open(ProjectId, String),
    Add(String),
}

pub(super) fn enter<'a>(
    listing: &Listing,
    selected: Option<&Entry>,
    edited: bool,
    text: &str,
    mut projects: impl Iterator<Item = &'a Project>,
) -> Enter {
    let path = match selected {
        Some(e) if e.garbled => return Enter::Garbled,
        Some(e) if !e.repo => return Enter::Into(listing.child(e)),
        Some(e) => listing.child(e),
        None if listing.repo && edited && text.ends_with('/') => listing.path.clone(),
        None => return Enter::None,
    };
    match projects.find(|p| p.path == path) {
        Some(project) => Enter::Open(project.id, project.name.clone()),
        None => Enter::Add(path),
    }
}

pub(super) fn failure(path: &str, err: CallFailed) -> String {
    let path = short_path(path);
    match err {
        CallFailed::Refused(error) => match error.code {
            ErrorCode::NotFound => format!("There is no folder {path}."),
            ErrorCode::NotAFolder => format!("{path} is a file, not a folder."),
            ErrorCode::Denied => format!("Can't read {path}: permission denied."),
            _ => error.message,
        },
        CallFailed::Offline | CallFailed::Unanswered => "Can't reach the daemon. Try again.".into(),
    }
}

#[cfg(test)]
mod tests;
