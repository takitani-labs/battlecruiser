//! Mirrors project-assigned links into `<project>/.battlecruiser/links.md` without dirtying git.

use bc_proto::{LinkSource, SavedLink, home};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

const REL_DIR: &str = ".battlecruiser";
const REL_FILE: &str = ".battlecruiser/links.md";

fn resolve_git_common_dir(project_path: &Path) -> Option<PathBuf> {
    let mut cur = Some(project_path);
    while let Some(dir) = cur {
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        if dot_git.is_file() {
            let text = fs::read_to_string(&dot_git).ok()?;
            let raw = text.trim().strip_prefix("gitdir:")?.trim();
            let gitdir = if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                dir.join(raw)
            };
            let commondir_file = gitdir.join("commondir");
            if let Ok(common_rel) = fs::read_to_string(&commondir_file) {
                let common_rel = common_rel.trim();
                if !common_rel.is_empty() {
                    let common = if Path::new(common_rel).is_absolute() {
                        PathBuf::from(common_rel)
                    } else {
                        gitdir.join(common_rel)
                    };
                    return Some(common);
                }
            }
            return Some(gitdir);
        }
        cur = dir.parent();
    }
    None
}

fn ensure_git_excluded(project_path: &Path) {
    let Some(common_dir) = resolve_git_common_dir(project_path) else {
        return;
    };
    let info_dir = common_dir.join("info");
    if fs::create_dir_all(&info_dir).is_err() {
        return;
    }
    let exclude = info_dir.join("exclude");
    let existing = fs::read_to_string(&exclude).unwrap_or_default();
    if existing
        .lines()
        .any(|line| line.trim() == REL_FILE || line.trim() == "/.battlecruiser/links.md")
    {
        return;
    }
    let mut next = existing;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(REL_FILE);
    next.push('\n');
    let _ = fs::write(&exclude, next);
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let mut part = tempfile::NamedTempFile::new_in(dir)?;
    part.write_all(bytes)?;
    part.as_file().sync_all()?;
    part.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Rewrites `<project_path>/.battlecruiser/links.md` with all active links assigned to the project.
/// Removes the mirror file when no active links remain.
pub fn sync_project(
    bc_home: &Path,
    project_name: &str,
    project_path: &Path,
    links: &[SavedLink],
) -> io::Result<()> {
    if !project_path.is_dir() {
        return Ok(());
    }
    let dir = project_path.join(REL_DIR);
    let target = project_path.join(REL_FILE);
    if links.is_empty() {
        if target.is_file() {
            let _ = fs::remove_file(&target);
        }
        let _ = fs::remove_dir(&dir);
        return Ok(());
    }

    ensure_git_excluded(project_path);
    fs::create_dir_all(&dir)?;

    let mut md = format!(
        "# Battlecruiser Links ({project_name})\n\nSaved links assigned to this project. Full Markdown and HTML copies live in Battlecruiser.\n"
    );
    for link in links {
        let num = link.id.0.max(0) as u64;
        let title = link.display_title();
        let src = match link.source {
            LinkSource::Phone => "Phone",
            LinkSource::Bookmarks => "X",
            LinkSource::Manual => "Manual",
        };
        md.push_str(&format!("\n## [Link #{num}] {title}\n\n"));
        md.push_str(&format!("- URL: {}\n", link.url));
        md.push_str(&format!("- Source: {src}\n"));
        if !link.summary.trim().is_empty() {
            md.push_str(&format!("- Summary: {}\n", link.summary.trim()));
        }
        if !link.note.trim().is_empty() {
            md.push_str(&format!("- Note: {}\n", link.note.trim()));
        }
        if link.noise {
            md.push_str("- Triage: low-signal / noise\n");
        }
        md.push_str(&format!(
            "- Markdown: {}\n",
            home::link(bc_home, num).display()
        ));
        let html_path = home::link_html(bc_home, num);
        if link.content_saved && html_path.is_file() {
            md.push_str(&format!("- HTML: {}\n", html_path.display()));
        }
        if !link.body.trim().is_empty() {
            md.push('\n');
            let excerpt: String = link.body.trim().chars().take(400).collect();
            md.push_str(&excerpt);
            md.push('\n');
        }
    }
    write_atomic(&target, md.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bc_proto::{LinkId, ProjectId};

    #[test]
    fn mirrors_project_links_and_excludes_from_git() {
        let bc_home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        fs::create_dir_all(repo.path().join(".git/info")).unwrap();

        let item = SavedLink {
            id: LinkId(4),
            url: "https://github.com/org/horizon".into(),
            canonical: "https://github.com/org/horizon".into(),
            source: LinkSource::Phone,
            title: "Horizon AI radar".into(),
            author: String::new(),
            body: "Tracks feeds from X and GitHub".into(),
            expanded_urls: vec![],
            note: "test for lighthouse".into(),
            project: Some(ProjectId(1)),
            summary: "Radar open-source de noticias de IA".into(),
            noise: false,
            noise_reason: String::new(),
            content_saved: false,
            triaged: true,
            archived: false,
            enriched: true,
            created_at: 1,
            updated_at: 1,
            used_in: vec![],
        };
        sync_project(bc_home.path(), "lighthouse", repo.path(), &[item]).unwrap();

        let mirror = repo.path().join(".battlecruiser/links.md");
        let text = fs::read_to_string(&mirror).unwrap();
        assert!(text.contains("## [Link #4] Horizon AI radar"));
        assert!(text.contains("Summary: Radar open-source de noticias de IA"));
        assert!(text.contains("Note: test for lighthouse"));

        let exclude = fs::read_to_string(repo.path().join(".git/info/exclude")).unwrap();
        assert!(exclude.contains(".battlecruiser/links.md"));

        // Removing all active links removes the mirror cleanly.
        sync_project(bc_home.path(), "lighthouse", repo.path(), &[]).unwrap();
        assert!(!mirror.exists());
    }
}
