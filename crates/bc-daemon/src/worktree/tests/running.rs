use super::*;
use std::time::Instant;

/// Git in the hands of a script, in a folder of its own.
fn with(text: &str) -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    let mut git = Git {
        env: vec![("PATH".into(), std::env::var_os("PATH").unwrap())],
        ..Git::new()
    };
    scripted(&mut git, dir.path().join("git"), text);
    (dir, git)
}

/// What a script wrote. The file is there before anything is in it.
fn number(file: &Path) -> Option<i32> {
    let text = fs::read_to_string(file).ok()?;
    text.strip_suffix('\n')?.parse().ok()
}

/// Waits until it is dead: it lets go of its files a moment before that.
fn dies(pid: &Path) {
    let pid = number(pid).unwrap();
    let start = Instant::now();
    loop {
        // A dead one stays in the list until its parent asks.
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat.rsplit(") ").next().and_then(|s| s.chars().next());
        if matches!(state, None | Some('Z' | 'X')) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "{pid} is still there"
        );
        std::thread::yield_now();
    }
}

#[test]
fn a_git_that_hangs_ends_with_its_helpers() {
    for (name, script) in [
        ("waits", "sleep 1000"),
        (
            "does not want to end",
            "trap '' TERM; sleep 1000 & wait; sleep 1000",
        ),
        ("has closed its output", "exec >&- 2>&-; sleep 1000"),
    ] {
        let (dir, mut git) = with(&format!(
            "echo $$ > pid\n(echo; while :; do sleep 1000; done) & echo $! > helper\n{script}"
        ));
        git.look = Duration::from_millis(100);
        // On a busy machine it may take longer until it hangs.
        while number(&dir.path().join("helper")).is_none() {
            git.look *= 2;
            let error = git.get(dir.path(), &[&"status"]).unwrap_err();
            assert!(
                error.starts_with("Git did not finish within "),
                "{name}: {error}"
            );
        }
        dies(&dir.path().join("pid"));
        dies(&dir.path().join("helper"));
    }
}

#[test]
fn a_helper_that_stays_behind_does_not_hold_the_answer() {
    let (dir, git) = with("sleep 1000 & echo $! > helper\necho answer");
    assert_eq!(git.line(dir.path(), &[&"x"]).unwrap(), "answer");
    dies(&dir.path().join("helper"));
}

#[test]
fn much_output_on_both_ends_does_not_stop_it() {
    let (dir, git) = with(
        "yes 'warning: something' | head -c 3000000 >&2\n\
         yes 1234567 | head -c 4000000\necho >&2\necho 'fatal: the end.' >&2\nexit 3",
    );
    let said = git.ask(dir.path(), &[&"x"]).unwrap();
    assert_eq!(said.out.len(), 4_000_000);
    assert_eq!(said.why, "Git says: the end.");
}

#[test]
fn why_it_failed_has_the_reason_and_not_only_what_did_not_work() {
    for (says, why) in [
        (
            "error: unable to write file big\nfatal: Could not reset index file to revision 'HEAD'.",
            "Git says: unable to write file big. Could not reset index file to revision 'HEAD'.",
        ),
        (
            "warning: a\nerror: first\nerror: second;\nhint: b",
            "Git says: second.",
        ),
        ("fatal: no\n\n", "Git says: no."),
        ("something else\n", "Git says: something else."),
        ("\n", "Git failed and did not say why."),
    ] {
        let (dir, git) = with(&format!("cat >&2 <<'END'\n{says}\nEND\nexit 1"));
        assert_eq!(git.ask(dir.path(), &[&"x"]).unwrap().why, why);
    }
}

#[test]
fn another_git_at_the_same_moment_is_waited_for() {
    for says in [
        "failed to read .git/worktrees/x/commondir: Success",
        "failed to read '.git/worktrees/x/locked': No such file or directory",
    ] {
        let (dir, git) = with(&format!(
            "echo x >> tries\n[ $(wc -l < tries) = 3 ] && echo answer && exit\n\
             echo half\necho \"fatal: {says}\" >&2\nexit 128"
        ));
        assert_eq!(git.line(dir.path(), &[&"x"]).unwrap(), "answer", "{says}");
        // One that stays so is an error.
        let error = git.work(dir.path(), &[&"x"]).unwrap_err();
        assert_eq!(error, format!("Git says: {says}."));
    }
}

#[test]
fn git_has_no_settings_of_the_daemon_and_asks_nobody() {
    let (dir, git) = with("env; cat");
    let env = String::from_utf8(git.get(dir.path(), &[&"x"]).unwrap()).unwrap();
    for set in ["LC_ALL=C", "GIT_OPTIONAL_LOCKS=0", "GIT_TERMINAL_PROMPT=0"] {
        assert!(env.lines().any(|line| line == set), "{env}");
    }
    assert!(!env.contains("GIT_DIR"));
    let own = Git::new().env;
    assert!(
        own.iter()
            .all(|(name, _)| !name.to_string_lossy().starts_with("GIT_"))
    );
}

/// Bash takes functions from the environment, also when it runs as `sh`.
#[test]
fn a_function_with_the_name_of_git_does_not_run() {
    let mut repo = Repo::new();
    repo.git = repo.git.with("BASH_FUNC_git%%", "() { exit 3; }");
    assert_eq!(repo.made("x").branch(), "x");
}
