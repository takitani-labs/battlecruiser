use super::*;
use bc_engine::system;
use std::process::Command;
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("git must run in tests");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn init_repo(dir: &Path, remote: &str, files: &[(&str, &str)]) -> String {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["remote", "add", "origin", remote]);
    for (rel, body) in files {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "initial"]);
    git(dir, &["rev-parse", "HEAD"])
}

fn past(folder: PathBuf) -> Past {
    Past {
        id: "s1".into(),
        title: "session".into(),
        folder: Some(folder),
        last: 1000,
        bytes: 10,
        person: true,
        running: false,
        homes: vec![],
        git_commit: None,
        git_origin: None,
        file: None,
    }
}

#[test]
fn git_commit_finds_renamed_repo_even_when_remote_changed_and_objects_are_packed() {
    let root = tempdir().unwrap();
    let repos = root.path().join("repos");
    let old = repos.join("datajud");
    let sha = init_repo(
        &old,
        "https://github.com/exatodigital-legacy/datajud.git",
        &[("flows/trf5.py", "print('ok')\n")],
    );
    // Pack objects so we exercise .idx v2 binary search as well as loose objects.
    git(&old, &["gc", "--aggressive", "--prune=now"]);
    // Also create an unrelated sibling repo.
    init_repo(
        &repos.join("other"),
        "https://github.com/exatodigital/other.git",
        &[("README.md", "other\n")],
    );
    // Rename both folder and remote origin URL.
    let new = repos.join("lexradar");
    fs::rename(&old, &new).unwrap();
    git(
        &new,
        &[
            "remote",
            "set-url",
            "origin",
            "git@exato.github.com:exatodigital/lexradar.git",
        ],
    );
    // Create a git worktree beside lexradar — it shares the commit via .git file and must be skipped.
    let wt = repos.join("datajud-wt-old");
    git(
        &new,
        &["worktree", "add", "-b", "old", wt.to_str().unwrap()],
    );

    let mut p = past(old.clone());
    p.git_commit = Some(sha);
    p.git_origin = Some("https://github.com/exatodigital-legacy/datajud.git".into());

    let mut missing = HashMap::new();
    missing
        .entry(old.clone())
        .or_insert_with(Clues::default)
        .record(&p);

    let resolved = resolve(&mut missing, &[], Some(root.path()), &[]);
    assert_eq!(resolved.get(&old), Some(&system::real(&new).unwrap()));
}

#[test]
fn disambiguates_stale_worktree_clones_and_registered_projects_without_guessing() {
    let root = tempdir().unwrap();
    let repos = root.path().join("repos");
    let main = repos.join("lexradar");
    let sha = init_repo(
        &main,
        "https://github.com/exatodigital/lexradar.git",
        &[("flows/a.py", "1\n")],
    );
    // Full standalone clone named with -wt- that shares the older commit.
    let wt_clone = repos.join("datajud-wt-backfill");
    git(
        &repos,
        &["clone", main.to_str().unwrap(), wt_clone.to_str().unwrap()],
    );

    let gone = repos.join("datajud");
    let mut p = past(gone.clone());
    p.git_commit = Some(sha.clone());

    let mut missing = HashMap::new();
    missing
        .entry(gone.clone())
        .or_insert_with(Clues::default)
        .record(&p);
    // Non-worktree main repo wins over -wt- standalone clone.
    let resolved = resolve(&mut missing, &[], Some(root.path()), &[]);
    assert_eq!(resolved.get(&gone), Some(&system::real(&main).unwrap()));

    // Now add a second non-worktree clone of the same repo: without a registered project it is ambiguous.
    let copy = repos.join("lexradar-backup");
    git(
        &repos,
        &["clone", main.to_str().unwrap(), copy.to_str().unwrap()],
    );
    let mut missing = HashMap::new();
    missing
        .entry(gone.clone())
        .or_insert_with(Clues::default)
        .record(&p);
    let ambiguous = resolve(&mut missing, &[], Some(root.path()), &[]);
    assert!(!ambiguous.contains_key(&gone));

    // When only `main` is a registered Battlecruiser project, it wins unambiguously.
    let mut missing = HashMap::new();
    missing
        .entry(gone.clone())
        .or_insert_with(Clues::default)
        .record(&p);
    let known = resolve(
        &mut missing,
        std::slice::from_ref(&main),
        Some(root.path()),
        &[],
    );
    assert_eq!(known.get(&gone), Some(&system::real(&main).unwrap()));
}

#[test]
fn origin_url_resolves_when_commit_is_missing_and_across_directories_via_projects() {
    let root = tempdir().unwrap();
    let moved = root.path().join("elsewhere/app-renamed");
    init_repo(
        &moved,
        "git@exato.github.com:ExatoDigital/Billing.git",
        &[("src/billing.rs", "fn main() {}\n")],
    );

    let gone = root.path().join("old_place/billing");
    fs::create_dir_all(gone.parent().unwrap()).unwrap();
    let mut p = past(gone.clone());
    p.git_commit = Some("0123456789abcdef0123456789abcdef01234567".into());
    p.git_origin = Some("https://github.com/exatodigital/billing.git".into());

    let found = resolve_one(&p, std::slice::from_ref(&moved), Some(root.path()), &[]);
    assert_eq!(found, Some(system::real(&moved).unwrap()));
}

#[test]
fn deleted_worktrees_and_subdirectories_propagate_to_main_or_renamed_repo() {
    let root = tempdir().unwrap();
    let repos = root.path().join("repos");
    let mantis = repos.join("mantis");
    init_repo(
        &mantis,
        "https://github.com/exatodigital/mantis.git",
        &[("scrapers/tj.py", "pass\n")],
    );
    let lexradar = repos.join("lexradar");
    let sha = init_repo(
        &lexradar,
        "https://github.com/exatodigital/lexradar.git",
        &[("frontend/index.ts", "export {}\n")],
    );

    let wt_cases = [
        repos.join("mantis--worktrees/feat-a"),
        repos.join("mantis-wt/feat-b"),
        repos.join("mantis-wt-soax"),
        mantis.join(".worktrees/feat-c"),
        mantis.join(".claude/worktrees/feat-d"),
    ];
    let gone_datajud = repos.join("datajud");
    let gone_datajud_wt = gone_datajud.join(".worktrees/cnj-web");
    let gone_datajud_sub = gone_datajud.join("frontend");

    let mut missing = HashMap::new();
    for wt in &wt_cases {
        missing
            .entry(wt.clone())
            .or_insert_with(Clues::default)
            .record(&past(wt.clone()));
    }
    let mut datajud_session = past(gone_datajud.clone());
    datajud_session.git_commit = Some(sha);
    missing
        .entry(gone_datajud.clone())
        .or_insert_with(Clues::default)
        .record(&datajud_session);
    // Worktree and subdirectory of renamed datajud have no git clues of their own (like Claude sessions).
    missing
        .entry(gone_datajud_wt.clone())
        .or_insert_with(Clues::default)
        .record(&past(gone_datajud_wt.clone()));
    missing
        .entry(gone_datajud_sub.clone())
        .or_insert_with(Clues::default)
        .record(&past(gone_datajud_sub.clone()));

    let resolved = resolve(&mut missing, &[], Some(root.path()), &[]);
    let mantis_real = system::real(&mantis).unwrap();
    let lexradar_real = system::real(&lexradar).unwrap();
    for wt in &wt_cases {
        assert_eq!(resolved.get(wt), Some(&mantis_real), "failed for {wt:?}");
    }
    assert_eq!(resolved.get(&gone_datajud), Some(&lexradar_real));
    assert_eq!(resolved.get(&gone_datajud_wt), Some(&lexradar_real));
    assert_eq!(
        resolved.get(&gone_datajud_sub),
        Some(&lexradar_real.join("frontend"))
    );
}

#[test]
fn file_fingerprint_finds_renamed_non_git_folder_and_ignores_generic_paths() {
    let root = tempdir().unwrap();
    let repos = root.path().join("repos");
    let renamed = repos.join("lexradar");
    fs::create_dir_all(renamed.join("docs")).unwrap();
    fs::create_dir_all(renamed.join("scripts/auth")).unwrap();
    fs::write(renamed.join("docs/COVERAGE_MATRIX.md"), "ok").unwrap();
    fs::write(renamed.join("scripts/auth/govbr.py"), "ok").unwrap();

    let unrelated = repos.join("other-rust");
    fs::create_dir_all(unrelated.join("src")).unwrap();
    fs::write(unrelated.join("src/main.rs"), "fn main() {}").unwrap();
    fs::write(unrelated.join("src/lib.rs"), "").unwrap();

    let gone = repos.join("datajud");
    let session_file = root.path().join("session.jsonl");
    let body = format!(
        r#"{{"tool":"Read","file_path":"{}/docs/COVERAGE_MATRIX.md"}}
{{"tool":"Read","file_path":"{}/scripts/auth/govbr.py"}}"#,
        system::text(&gone),
        system::text(&gone)
    );
    fs::write(&session_file, body).unwrap();

    let mut p = past(gone.clone());
    p.file = Some(session_file);
    let found = resolve_one(&p, &[], Some(root.path()), &[]);
    assert_eq!(found, Some(system::real(&renamed).unwrap()));

    // Generic src/main.rs + src/lib.rs must NOT false-match an unrelated repo.
    let gone_rust = repos.join("deleted-rust");
    let rust_file = root.path().join("rust.jsonl");
    let rust_body = format!(
        r#"{{"file_path":"{}/src/main.rs"}}
{{"file_path":"{}/src/lib.rs"}}"#,
        system::text(&gone_rust),
        system::text(&gone_rust)
    );
    fs::write(&rust_file, rust_body).unwrap();
    let mut p_rust = past(gone_rust);
    p_rust.file = Some(rust_file);
    assert_eq!(resolve_one(&p_rust, &[], Some(root.path()), &[]), None);
}

#[test]
fn normalize_origin_matches_ssh_aliases_and_https() {
    let urls = [
        "https://github.com/ExatoDigital/LexRadar.git",
        "https://github.com/exatodigital/lexradar/",
        "git@github.com:exatodigital/lexradar.git",
        "git@exato.github.com:exatodigital/lexradar.git",
        "ssh://git@github.com:22/exatodigital/lexradar.git",
    ];
    for url in urls {
        assert_eq!(
            normalize_origin(url).as_deref(),
            Some("github.com/exatodigital/lexradar"),
            "failed for {url}"
        );
    }
    assert_eq!(normalize_origin("/local/path"), None);
}
