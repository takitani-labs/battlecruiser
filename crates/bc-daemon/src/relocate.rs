//! Automatic discovery of moved or renamed folders for past sessions whose recorded folder is gone.

use bc_engine::{Past, in_parallel, system};
use bc_proto::Millis;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_COMMITS: usize = 5;
const MAX_ORIGINS: usize = 3;
const MAX_FILES: usize = 5;
const MAX_FILE_FALLBACKS: usize = 64;
const FILE_SCAN_LIMIT: u64 = 2 * 1024 * 1024;
const MAX_REL_PATHS: usize = 32;
const CONFIG_LIMIT: u64 = 64 * 1024;
const PACK_IDX_HEADER: usize = 8 + 256 * 4;

const SKIP_PREFIXES: &[&str] = &[
    ".git/",
    ".venv/",
    "venv/",
    "node_modules/",
    "target/",
    "__pycache__/",
    ".pytest_cache/",
    ".ruff_cache/",
    ".worktrees/",
    ".claude/",
    "dist/",
    "build/",
];

const GENERIC_FILES: &[&str] = &[
    "src/main.rs",
    "src/lib.rs",
    "src/index.ts",
    "src/index.js",
    "src/index.tsx",
    "src/app.ts",
    "src/app.tsx",
    "src/App.tsx",
    "src/App.jsx",
    "src/__init__.py",
    "app/page.tsx",
    "app/layout.tsx",
];

/// Clues gathered across all past sessions that ran in the same missing folder.
#[derive(Default)]
pub struct Clues {
    pub last: Millis,
    commits: Vec<(Millis, [u8; 20], String)>,
    origins: Vec<(Millis, String)>,
    files: Vec<(Millis, PathBuf)>,
}

impl Clues {
    pub fn record(&mut self, past: &Past) {
        self.last = self.last.max(past.last);
        if let Some(sha) = past.git_commit.as_deref().and_then(parse_sha) {
            let hex = past
                .git_commit
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            self.commits.push((past.last, sha, hex));
        }
        if let Some(origin) = past.git_origin.as_deref().and_then(normalize_origin) {
            self.origins.push((past.last, origin));
        }
        if let Some(file) = &past.file {
            self.files.push((past.last, file.clone()));
        }
    }

    fn finalize(&mut self) {
        self.commits.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut seen = HashSet::new();
        self.commits.retain(|(_, sha, _)| seen.insert(*sha));
        self.commits.truncate(MAX_COMMITS);

        self.origins.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut seen_urls = HashSet::new();
        self.origins
            .retain(|(_, url)| seen_urls.insert(url.clone()));
        self.origins.truncate(MAX_ORIGINS);

        self.files.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut seen_files = HashSet::new();
        self.files
            .retain(|(_, path)| seen_files.insert(path.clone()));
        self.files.truncate(MAX_FILES);
    }
}

/// Resolves missing folders to their current locations on disk.
/// Every returned path exists and is canonicalized.
pub fn resolve(
    missing: &mut HashMap<PathBuf, Clues>,
    projects: &[PathBuf],
    person: Option<&Path>,
    far: &[PathBuf],
) -> HashMap<PathBuf, PathBuf> {
    resolve_inner(missing, projects, person, far, Some(MAX_FILE_FALLBACKS))
}

/// Resolves a single session's missing folder when continuing without a pre-resolved path.
pub fn resolve_one(
    past: &Past,
    projects: &[PathBuf],
    person: Option<&Path>,
    far: &[PathBuf],
) -> Option<PathBuf> {
    let gone = past.folder.as_ref()?.clone();
    let mut clues = Clues::default();
    clues.record(past);
    let mut missing = HashMap::from([(gone.clone(), clues)]);
    resolve_inner(&mut missing, projects, person, far, None).remove(&gone)
}

fn resolve_inner(
    missing: &mut HashMap<PathBuf, Clues>,
    projects: &[PathBuf],
    person: Option<&Path>,
    far: &[PathBuf],
    file_fallback_cap: Option<usize>,
) -> HashMap<PathBuf, PathBuf> {
    if missing.is_empty() {
        return HashMap::new();
    }
    for clues in missing.values_mut() {
        clues.finalize();
    }

    let temp = std::env::temp_dir();
    let mut dir_cache = HashMap::<PathBuf, bool>::new();
    let mut is_dir = |path: &Path| -> bool {
        if let Some(&yes) = dir_cache.get(path) {
            return yes;
        }
        let yes = !is_far(path, far) && path.is_dir();
        dir_cache.insert(path.to_path_buf(), yes);
        yes
    };

    let registered: HashSet<PathBuf> = projects
        .iter()
        .filter(|p| !is_far(p, far) && p.is_dir())
        .filter_map(|p| system::real(p).ok())
        .collect();
    let registered_git: Vec<PathBuf> = registered
        .iter()
        .filter(|p| p.join(".git").is_dir())
        .cloned()
        .collect();

    // Local scan roots for each missing folder (first existing ancestor, plus its parent if not a git repo).
    let mut roots_by_gone: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let mut unique_roots: HashSet<PathBuf> = HashSet::new();
    for gone in missing.keys() {
        let roots = scan_roots(gone, person, &temp, far, &mut is_dir);
        for root in &roots {
            unique_roots.insert(root.clone());
        }
        if !roots.is_empty() {
            roots_by_gone.insert(gone.clone(), roots);
        }
    }

    // Scan each unique root once for main git repos (.git dir, skipping worktree .git files) and child dirs.
    let mut git_repos_by_root: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    let mut child_dirs_by_root: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for root in unique_roots {
        let mut repos = vec![];
        let mut children = vec![];
        if root.join(".git").is_dir()
            && let Ok(real) = system::real(&root)
        {
            repos.push(real);
        }
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let Ok(ty) = entry.file_type() else {
                    continue;
                };
                if !ty.is_dir() {
                    continue;
                }
                let path = entry.path();
                if is_far(&path, far) {
                    continue;
                }
                let git = path.join(".git");
                if git.is_dir() {
                    if let Ok(real) = system::real(&path) {
                        repos.push(real.clone());
                        children.push(real);
                    }
                } else if !git.is_file()
                    && let Ok(real) = system::real(&path)
                {
                    children.push(real);
                }
            }
        }
        git_repos_by_root.insert(root.clone(), repos);
        child_dirs_by_root.insert(root, children);
    }

    let tier1_repos = |gone: &Path| -> Vec<PathBuf> {
        let mut out = vec![];
        let mut seen = HashSet::new();
        if let Some((base, _)) = worktree_base(gone)
            && !is_far(&base, far)
            && base.join(".git").is_dir()
            && let Ok(real) = system::real(&base)
            && seen.insert(real.clone())
        {
            out.push(real);
        }
        if let Some(roots) = roots_by_gone.get(gone) {
            for root in roots {
                if let Some(repos) = git_repos_by_root.get(root) {
                    for repo in repos {
                        if seen.insert(repo.clone()) {
                            out.push(repo.clone());
                        }
                    }
                }
            }
        }
        out
    };

    let mut resolved: HashMap<PathBuf, PathBuf> = HashMap::new();

    // Pass 1: Git commit hash lookup (inverted by repo, run in parallel).
    // Check worktree-base hints first so worktrees don't trigger full sibling scans.
    let mut hint_queries: HashMap<PathBuf, HashMap<[u8; 20], String>> = HashMap::new();
    let mut hinted: Vec<(PathBuf, PathBuf)> = vec![];
    for (gone, clues) in missing.iter() {
        if clues.commits.is_empty() {
            continue;
        }
        if let Some((base, _)) = worktree_base(gone)
            && !is_far(&base, far)
            && base.join(".git").is_dir()
            && let Ok(real) = system::real(&base)
        {
            let entry = hint_queries.entry(real.clone()).or_default();
            for (_, sha, hex) in &clues.commits {
                entry.insert(*sha, hex.clone());
            }
            hinted.push((gone.clone(), real));
        }
    }
    if !hint_queries.is_empty() {
        let hits = batch_check_repos(hint_queries);
        for (gone, repo) in hinted {
            let Some(found_shas) = hits.get(&repo) else {
                continue;
            };
            if let Some(clues) = missing.get(&gone)
                && clues
                    .commits
                    .iter()
                    .any(|(_, sha, _)| found_shas.contains(sha))
            {
                resolved.insert(gone, repo);
            }
        }
    }

    // Full inverted commit lookup for remaining folders with git commits (Tier 1 siblings + Tier 2 projects).
    let mut repo_queries: HashMap<PathBuf, HashMap<[u8; 20], String>> = HashMap::new();
    let mut tier1_by_gone: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for (gone, clues) in missing.iter() {
        if resolved.contains_key(gone) || clues.commits.is_empty() {
            continue;
        }
        let cands = tier1_repos(gone);
        for repo in cands.iter().chain(&registered_git) {
            let entry = repo_queries.entry(repo.clone()).or_default();
            for (_, sha, hex) in &clues.commits {
                entry.insert(*sha, hex.clone());
            }
        }
        tier1_by_gone.insert(gone.clone(), cands);
    }
    if !repo_queries.is_empty() {
        let hits = batch_check_repos(repo_queries);
        for (gone, cands) in &tier1_by_gone {
            let Some(clues) = missing.get(gone) else {
                continue;
            };
            let found = best_by_commits(&clues.commits, cands, &hits, &registered)
                .or_else(|| best_by_commits(&clues.commits, &registered_git, &hits, &registered));
            if let Some(repo) = found {
                resolved.insert(gone.clone(), repo);
            }
        }
    }

    // Pass 2: Git remote origin URL match (catches rebased/GC'd commits when the remote URL didn't change).
    let need_origin: Vec<PathBuf> = missing
        .iter()
        .filter(|(gone, clues)| !resolved.contains_key(*gone) && !clues.origins.is_empty())
        .map(|(gone, _)| gone.clone())
        .collect();
    if !need_origin.is_empty() {
        let mut all_repos: HashSet<PathBuf> = registered_git.iter().cloned().collect();
        let mut cands_by_gone: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for gone in &need_origin {
            let cands = tier1_repos(gone);
            all_repos.extend(cands.iter().cloned());
            cands_by_gone.insert(gone.clone(), cands);
        }
        let origins: HashMap<PathBuf, String> = all_repos
            .into_iter()
            .filter_map(|repo| Some((repo.clone(), repo_origin(&repo)?)))
            .collect();
        for gone in need_origin {
            let Some(clues) = missing.get(&gone) else {
                continue;
            };
            let cands = cands_by_gone.get(&gone).map(Vec::as_slice).unwrap_or(&[]);
            let found = best_by_origin(&clues.origins, cands, &origins, &registered)
                .or_else(|| best_by_origin(&clues.origins, &registered_git, &origins, &registered));
            if let Some(repo) = found {
                resolved.insert(gone, repo);
            }
        }
    }

    // Pass 3: Structural worktree-parent and transitive propagation (e.g. harbor/.worktrees/x -> lighthouse,
    // or beacon--worktrees/x -> beacon for Claude/Grok sessions that record no git metadata).
    let unresolved: Vec<PathBuf> = missing
        .keys()
        .filter(|gone| !resolved.contains_key(*gone))
        .cloned()
        .collect();
    for gone in unresolved {
        if let Some((base, sub)) = worktree_base(&gone) {
            if let Some(moved_base) = resolved.get(&base).cloned() {
                let target = apply_sub(&moved_base, &sub);
                resolved.insert(gone, target);
                continue;
            }
            if !is_far(&base, far)
                && base.join(".git").is_dir()
                && let Ok(real) = system::real(&base)
            {
                let target = apply_sub(&real, &sub);
                resolved.insert(gone, target);
                continue;
            }
        }
        // Subdirectory of an already-resolved renamed folder (e.g. harbor/frontend -> lighthouse/frontend).
        for anc in gone.ancestors().skip(1) {
            if let Some(moved_anc) = resolved.get(anc)
                && let Ok(rel) = gone.strip_prefix(anc)
            {
                let cand = moved_anc.join(rel);
                if !is_far(&cand, far)
                    && cand.is_dir()
                    && let Ok(real) = system::real(&cand)
                {
                    resolved.insert(gone, real);
                    break;
                }
            }
        }
    }

    // Pass 4: File-path fingerprint fallback for renamed Claude/Grok/non-git folders that have no git commit clues.
    let mut need_files: Vec<(Millis, PathBuf)> = missing
        .iter()
        .filter(|(gone, clues)| {
            !resolved.contains_key(*gone) && clues.commits.is_empty() && !clues.files.is_empty()
        })
        .map(|(gone, clues)| (clues.last, gone.clone()))
        .collect();
    need_files.sort_by_key(|a| std::cmp::Reverse(a.0));
    if let Some(cap) = file_fallback_cap {
        need_files.truncate(cap);
    }
    let registered_list: Vec<PathBuf> = registered.iter().cloned().collect();
    let jobs: Vec<(PathBuf, Vec<PathBuf>, Vec<PathBuf>)> = need_files
        .into_iter()
        .filter_map(|(_, gone)| {
            let clues = missing.get(&gone)?;
            let mut cands = vec![];
            let mut seen = HashSet::new();
            if let Some(roots) = roots_by_gone.get(&gone)
                && let Some(first) = roots.first()
                && let Some(children) = child_dirs_by_root.get(first)
            {
                for child in children {
                    if seen.insert(child.clone()) {
                        cands.push(child.clone());
                    }
                }
            }
            if cands.is_empty() && registered_list.is_empty() {
                return None;
            }
            let files: Vec<PathBuf> = clues.files.iter().map(|(_, p)| p.clone()).collect();
            Some((gone, files, cands))
        })
        .collect();

    if !jobs.is_empty() {
        let matched = in_parallel(&jobs, |(gone, files, cands)| {
            let rels = extract_relative_paths(gone, files);
            if rels.len() < 2 {
                return None;
            }
            let hit = best_by_files(&rels, cands, &registered)
                .or_else(|| best_by_files(&rels, &registered_list, &registered))?;
            Some((gone.clone(), hit))
        });
        for hit in matched.into_iter().flatten() {
            resolved.insert(hit.0, hit.1);
        }
        // Re-propagate worktrees/subdirectories of anything newly found in Pass 4.
        let remaining: Vec<PathBuf> = missing
            .keys()
            .filter(|gone| !resolved.contains_key(*gone))
            .cloned()
            .collect();
        for gone in remaining {
            if let Some((base, sub)) = worktree_base(&gone)
                && let Some(moved_base) = resolved.get(&base).cloned()
            {
                resolved.insert(gone, apply_sub(&moved_base, &sub));
            }
        }
    }

    resolved
}

fn apply_sub(base: &Path, sub: &Path) -> PathBuf {
    if !sub.as_os_str().is_empty() {
        let cand = base.join(sub);
        if cand.is_dir()
            && let Ok(real) = system::real(&cand)
        {
            return real;
        }
    }
    base.to_path_buf()
}

fn is_far(path: &Path, far: &[PathBuf]) -> bool {
    far.iter().any(|mount| path.starts_with(mount))
}

fn is_forbidden_root(dir: &Path, person: Option<&Path>, temp: &Path, far: &[PathBuf]) -> bool {
    dir.parent().is_none()
        || dir == temp
        || person.is_some_and(|p| p != dir && p.starts_with(dir))
        || is_far(dir, far)
}

fn scan_roots(
    gone: &Path,
    person: Option<&Path>,
    temp: &Path,
    far: &[PathBuf],
    is_dir: &mut impl FnMut(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut cur = gone.parent();
    while let Some(dir) = cur {
        if is_dir(dir) {
            break;
        }
        cur = dir.parent();
    }
    let Some(anc) = cur else {
        return vec![];
    };
    if is_forbidden_root(anc, person, temp, far) {
        return vec![];
    }
    let mut roots = vec![anc.to_path_buf()];
    if !anc.join(".git").is_dir()
        && let Some(parent) = anc.parent()
        && !is_forbidden_root(parent, person, temp, far)
        && is_dir(parent)
    {
        roots.push(parent.to_path_buf());
    }
    roots
}

/// Extracts `(main_repo_path, sub_path_inside_worktree)` if `gone` follows a standard worktree layout.
fn worktree_base(gone: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut suffix: Vec<&std::ffi::OsStr> = vec![];
    let mut cur = gone;
    for _ in 0..4 {
        let name = cur.file_name()?.to_str()?;
        let parent = cur.parent()?;
        // <repo>/.claude/worktrees/<wt>
        if parent.file_name().and_then(|n| n.to_str()) == Some("worktrees")
            && let Some(claude) = parent.parent()
            && claude.file_name().and_then(|n| n.to_str()) == Some(".claude")
            && let Some(repo) = claude.parent()
        {
            return Some((repo.to_path_buf(), build_sub(&suffix)));
        }
        // <repo>/.worktrees/<wt>
        if parent.file_name().and_then(|n| n.to_str()) == Some(".worktrees")
            && let Some(repo) = parent.parent()
        {
            return Some((repo.to_path_buf(), build_sub(&suffix)));
        }
        // <repo>--worktrees/<wt> or <repo>-wt/<wt>
        if let Some(parent_name) = parent.file_name().and_then(|n| n.to_str())
            && let Some(grandparent) = parent.parent()
        {
            for tag in ["--worktrees", "-wt"] {
                if let Some(prefix) = parent_name.strip_suffix(tag)
                    && !prefix.is_empty()
                {
                    return Some((grandparent.join(prefix), build_sub(&suffix)));
                }
            }
        }
        // <dir>/<repo>-wt-<wt>
        if let Some((prefix, rest)) = name.split_once("-wt-")
            && !prefix.is_empty()
            && !rest.is_empty()
        {
            return Some((parent.join(prefix), build_sub(&suffix)));
        }
        suffix.push(cur.file_name()?);
        cur = parent;
    }
    None
}

fn build_sub(reversed: &[&std::ffi::OsStr]) -> PathBuf {
    let mut out = PathBuf::new();
    for part in reversed.iter().rev() {
        out.push(part);
    }
    out
}

fn is_worktree_clone(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.contains("-wt-")
        || name.contains("--worktrees")
        || name.contains("-worktree-")
        || name.ends_with("-wt")
}

fn pick_best(matches: Vec<PathBuf>, registered: &HashSet<PathBuf>) -> Option<PathBuf> {
    if matches.len() == 1 {
        return matches.into_iter().next();
    }
    if matches.is_empty() {
        return None;
    }
    let known: Vec<_> = matches
        .iter()
        .filter(|p| registered.contains(*p))
        .cloned()
        .collect();
    if known.len() == 1 {
        return known.into_iter().next();
    }
    let main: Vec<_> = matches
        .into_iter()
        .filter(|p| !is_worktree_clone(p))
        .collect();
    if main.len() == 1 {
        return main.into_iter().next();
    }
    None
}

fn best_by_commits(
    commits: &[(Millis, [u8; 20], String)],
    cands: &[PathBuf],
    hits: &HashMap<PathBuf, HashSet<[u8; 20]>>,
    registered: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    for (_, sha, _) in commits {
        let matches: Vec<PathBuf> = cands
            .iter()
            .filter(|repo| hits.get(*repo).is_some_and(|set| set.contains(sha)))
            .cloned()
            .collect();
        if let Some(best) = pick_best(matches, registered) {
            return Some(best);
        }
    }
    None
}

fn best_by_origin(
    urls: &[(Millis, String)],
    cands: &[PathBuf],
    origins: &HashMap<PathBuf, String>,
    registered: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    for (_, url) in urls {
        let matches: Vec<PathBuf> = cands
            .iter()
            .filter(|repo| origins.get(*repo).is_some_and(|found| found == url))
            .cloned()
            .collect();
        if let Some(best) = pick_best(matches, registered) {
            return Some(best);
        }
    }
    None
}

type RepoQuery = (PathBuf, Vec<([u8; 20], String)>);

fn batch_check_repos(
    queries: HashMap<PathBuf, HashMap<[u8; 20], String>>,
) -> HashMap<PathBuf, HashSet<[u8; 20]>> {
    let items: Vec<RepoQuery> = queries
        .into_iter()
        .map(|(repo, map)| (repo, map.into_iter().collect()))
        .collect();
    in_parallel(&items, |(repo, shas)| {
        let found = check_repo_objects(repo, shas);
        (!found.is_empty()).then(|| (repo.clone(), found))
    })
    .into_iter()
    .flatten()
    .collect()
}

fn check_repo_objects(repo: &Path, shas: &[([u8; 20], String)]) -> HashSet<[u8; 20]> {
    let git_dir = repo.join(".git");
    let objects = git_dir.join("objects");
    let mut loose_buckets = [false; 256];
    if let Ok(entries) = fs::read_dir(&objects) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if let Some(s) = name.to_str()
                && s.len() == 2
                && let (Some(hi), Some(lo)) = (nibble(s.as_bytes()[0]), nibble(s.as_bytes()[1]))
            {
                loose_buckets[((hi << 4) | lo) as usize] = true;
            }
        }
    }
    let mut found = HashSet::new();
    let mut remaining: Vec<[u8; 20]> = Vec::new();
    for (sha, hex) in shas {
        if loose_buckets[sha[0] as usize]
            && hex.len() == 40
            && objects.join(&hex[..2]).join(&hex[2..]).is_file()
        {
            found.insert(*sha);
        } else {
            remaining.push(*sha);
        }
    }
    if remaining.is_empty() {
        return found;
    }
    let Ok(entries) = fs::read_dir(objects.join("pack")) else {
        return found;
    };
    for entry in entries.flatten() {
        if remaining.is_empty() {
            break;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("idx") {
            continue;
        }
        search_pack_idx(&path, &mut remaining, &mut found);
    }
    found
}

const IN_MEMORY_IDX_LIMIT: usize = 8 * 1024 * 1024;

fn search_pack_idx(path: &Path, remaining: &mut Vec<[u8; 20]>, found: &mut HashSet<[u8; 20]>) {
    let Ok(mut file) = File::open(path) else {
        return;
    };
    let mut header = [0u8; PACK_IDX_HEADER];
    if file.read_exact(&mut header).is_err() || &header[..8] != b"\xfftOc\x00\x00\x00\x02" {
        return;
    }
    let mut fanout = [0u32; 256];
    for (slot, chunk) in fanout.iter_mut().zip(header[8..].as_chunks::<4>().0) {
        *slot = u32::from_be_bytes(*chunk);
    }
    let total = fanout[255] as usize;
    let table_bytes = total.saturating_mul(20);
    if remaining.len() >= 8 && table_bytes > 0 && table_bytes <= IN_MEMORY_IDX_LIMIT {
        let mut table = vec![0u8; table_bytes];
        if file.read_exact(&mut table).is_ok() {
            let (hashes, _) = table.as_chunks::<20>();
            remaining.retain(|sha| {
                let first = sha[0] as usize;
                let lo = if first == 0 {
                    0
                } else {
                    fanout[first - 1] as usize
                };
                let hi = fanout[first] as usize;
                if lo > hi || hi > hashes.len() {
                    return true;
                }
                if hashes[lo..hi].binary_search(sha).is_ok() {
                    found.insert(*sha);
                    false
                } else {
                    true
                }
            });
            return;
        }
    }
    let mut cand = [0u8; 20];
    remaining.retain(|sha| {
        let first = sha[0] as usize;
        let mut lo = if first == 0 { 0 } else { fanout[first - 1] };
        let mut hi = fanout[first];
        if lo > hi || hi as usize > total {
            return true;
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let offset = PACK_IDX_HEADER as u64 + u64::from(mid) * 20;
            if file.seek(SeekFrom::Start(offset)).is_err() || file.read_exact(&mut cand).is_err() {
                return true;
            }
            match cand.cmp(sha) {
                std::cmp::Ordering::Equal => {
                    found.insert(*sha);
                    return false;
                }
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        true
    });
}

fn parse_sha(hex: &str) -> Option<[u8; 20]> {
    let bytes = hex.trim().as_bytes();
    if bytes.len() != 40 {
        return None;
    }
    let mut out = [0u8; 20];
    for (slot, pair) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *slot = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(out)
}

fn nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn repo_origin(repo: &Path) -> Option<String> {
    let file = File::open(repo.join(".git/config")).ok()?;
    let mut text = String::new();
    file.take(CONFIG_LIMIT).read_to_string(&mut text).ok()?;
    let mut in_origin = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            in_origin = inner.eq_ignore_ascii_case(r#"remote "origin""#);
        } else if in_origin
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
        {
            return normalize_origin(value);
        }
    }
    None
}

pub(crate) fn normalize_origin(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('/');
    let s = s
        .strip_suffix(".git")
        .or_else(|| s.strip_suffix(".GIT"))
        .unwrap_or(s);
    let (host, path) = if let Some((_, rest)) = s.split_once("://") {
        let (authority, path) = rest.split_once('/')?;
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, h)| h)
            .split_once(':')
            .map_or(
                authority.rsplit_once('@').map_or(authority, |(_, h)| h),
                |(h, _)| h,
            );
        (host, path)
    } else if let Some((left, path)) = s.split_once(':')
        && !left.contains('/')
    {
        let host = left.rsplit_once('@').map_or(left, |(_, h)| h);
        (host, path)
    } else {
        return None;
    };
    let host = host.to_ascii_lowercase();
    let host = if host.ends_with(".github.com") {
        "github.com".to_owned()
    } else if host.ends_with(".gitlab.com") {
        "gitlab.com".to_owned()
    } else {
        host
    };
    let path = path.trim_start_matches('/').to_ascii_lowercase();
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("{host}/{path}"))
}

fn extract_relative_paths(gone: &Path, files: &[PathBuf]) -> Vec<String> {
    let gone_text = system::text(gone);
    let gone_text = gone_text.trim_end_matches('/');
    if gone_text.is_empty() {
        return vec![];
    }
    let prefix = format!("{gone_text}/");
    let needle = prefix.as_bytes();
    let mut rels = Vec::new();
    let mut seen = HashSet::new();
    let mut buf = Vec::new();
    for path in files {
        let Ok(file) = File::open(path) else {
            continue;
        };
        buf.clear();
        if file.take(FILE_SCAN_LIMIT).read_to_end(&mut buf).is_err() {
            continue;
        }
        collect_paths(&buf, needle, &mut seen, &mut rels);
        if rels.len() >= MAX_REL_PATHS {
            break;
        }
    }
    rels
}

fn collect_paths(data: &[u8], needle: &[u8], seen: &mut HashSet<String>, out: &mut Vec<String>) {
    let Some((&first, rest)) = needle.split_first() else {
        return;
    };
    let mut i = 0;
    while i + needle.len() < data.len() && out.len() < MAX_REL_PATHS {
        let Some(offset) = data[i..].iter().position(|&b| b == first) else {
            break;
        };
        i += offset;
        if i + needle.len() >= data.len() {
            break;
        }
        if !data[i + 1..].starts_with(rest) {
            i += 1;
            continue;
        }
        let start = i + needle.len();
        let mut end = start;
        while end < data.len() && !is_path_delimiter(data[end]) {
            end += 1;
        }
        i = end;
        let Ok(raw) = std::str::from_utf8(&data[start..end]) else {
            continue;
        };
        let rel = raw.trim_end_matches(['.', ',', ':']);
        if is_distinctive_rel(rel) && seen.insert(rel.to_owned()) {
            out.push(rel.to_owned());
        }
    }
}

fn is_path_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'"' | b'\''
            | b'\\'
            | b'\n'
            | b'\r'
            | b'\t'
            | b' '
            | b'`'
            | b','
            | b';'
            | b'('
            | b')'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'<'
            | b'>'
    )
}

fn is_distinctive_rel(rel: &str) -> bool {
    if !(5..200).contains(&rel.len()) || !rel.contains('/') || rel.contains("..") {
        return false;
    }
    if SKIP_PREFIXES.iter().any(|p| rel.starts_with(p)) {
        return false;
    }
    !GENERIC_FILES.contains(&rel)
}

fn best_by_files(
    rels: &[String],
    cands: &[PathBuf],
    registered: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    let mut best_score = 0usize;
    let mut winners: Vec<PathBuf> = Vec::new();
    for cand in cands {
        let mut score = 0usize;
        for rel in rels {
            if cand.join(rel).is_file() {
                score += 1;
            }
        }
        if score < 2 {
            continue;
        }
        match score.cmp(&best_score) {
            std::cmp::Ordering::Greater => {
                best_score = score;
                winners.clear();
                winners.push(cand.clone());
            }
            std::cmp::Ordering::Equal => winners.push(cand.clone()),
            std::cmp::Ordering::Less => {}
        }
    }
    pick_best(winners, registered)
}

#[cfg(test)]
mod tests;
