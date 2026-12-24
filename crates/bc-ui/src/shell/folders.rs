use crate::format::{count, counted, short_path};
use crate::rank;
use crate::store::CallFailed;
use bc_proto::{Entry, ErrorCode, Folder, Project, ProjectId};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) fn parent(dir: &str) -> &str {
    Path::new(dir)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("/")
}

pub(super) fn start<'a>(projects: impl Iterator<Item = &'a Project>, home: &'a str) -> &'a str {
    let mut parents = BTreeMap::new();
    for project in projects.filter(|p| p.path.starts_with('/')) {
        *parents.entry(parent(&project.path)).or_insert(0usize) += 1;
    }
    parents
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map_or(home, |(dir, _)| dir)
}

pub(super) fn with_slash(dir: &str) -> String {
    format!("{}/", short_path(dir).trim_end_matches('/'))
}

pub(super) fn resolve(text: &str, base: &str, home: &str) -> (String, String) {
    // A whole path that is pasted or typed behind the one in the field takes its place.
    let again = text.rfind("//").max(text.rfind("/~/"));
    let text = &text[again.map_or(0, |i| i + 1)..];
    if text == "~" {
        return (home.to_owned(), String::new());
    }
    let (prefix, filter) = text.rsplit_once('/').unwrap_or(("", text));
    let dir = if text.starts_with('/') {
        prefix.to_owned()
    } else if prefix == "~" {
        home.to_owned()
    } else if let Some(rest) = prefix.strip_prefix("~/") {
        format!("{}/{rest}", home.trim_end_matches('/'))
    } else {
        format!("{}/{prefix}", base.trim_end_matches('/'))
    };
    let dir = dir.trim_end_matches('/');
    (
        if dir.is_empty() {
            "/".into()
        } else {
            dir.into()
        },
        filter.into(),
    )
}

pub(super) struct Listing {
    pub path: String,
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
        let path = folder.path.trim_end_matches('/');
        Self {
            path: if path.is_empty() {
                "/".into()
            } else {
                path.into()
            },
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
        Some(e) => listing.child(e),
        None if edited && text.ends_with('/') => listing.path.clone(),
        None => return Enter::None,
    };
    if !path.starts_with('/') {
        return Enter::None;
    }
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
