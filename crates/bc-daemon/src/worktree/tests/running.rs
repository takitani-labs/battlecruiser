use super::*;
use std::time::Instant;

/// Git in the hands of a script.
fn scripted(script: &str) -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("git");
    program(&path, script);
    let git = Git {
        program: path,
        env: vec![("PATH".into(), std::env::var_os("PATH").unwrap())],
        look: Duration::from_secs(60),
        work: Duration::from_secs(60),
    };
    // Another test that starts a program at this moment can hold the file open for a moment.
    while let Err(why) = git.ask(dir.path(), &[]) {
        assert!(why.contains("Text file busy"), "{why}");
    }
    (dir, git)
}

/// Waits until it is dead: it lets go of its files a moment before that.
fn dies(pid: &Path) {
    let pid: i32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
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
        let (dir, mut git) = scripted(&format!(
            "[ $# = 11 ] && exit 0\necho $$ > pid\n(echo; while :; do sleep 1000; done) & echo $! > helper\n{script}"
        ));
        git.look = Duration::from_millis(100);
        // On a busy machine it may take longer until it hangs.
        while !dir.path().join("helper").exists() {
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
    let (dir, git) = scripted("[ $# = 11 ] && exit 0\nsleep 1000 & echo $! > helper\necho answer");
    assert_eq!(git.line(dir.path(), &[&"x"]).unwrap(), "answer");
    dies(&dir.path().join("helper"));
}

#[test]
fn much_output_on_both_ends_does_not_stop_it() {
    let (dir, git) = scripted(
        "[ $# = 11 ] && exit 0\nyes 'warning: something' | head -c 3000000 >&2\n\
         yes 1234567 | head -c 4000000\necho >&2\necho 'fatal: the end.' >&2\nexit 3",
    );
    let said = git.ask(dir.path(), &[&"x"]).unwrap();
    assert_eq!(said.out.len(), 4_000_000);
    assert_eq!(said.why, "Git says: the end.");
}

#[test]
fn another_git_at_the_same_moment_is_waited_for() {
    let (dir, git) = scripted(
        "[ $# = 11 ] && exit 0\necho x >> tries\n[ $(wc -l < tries) = 3 ] && echo answer && exit\n\
         echo half\necho 'fatal: failed to read .git/worktrees/x/commondir: Success' >&2\nexit 128",
    );
    assert_eq!(git.line(dir.path(), &[&"x"]).unwrap(), "answer");
    // One that stays so is an error.
    let error = git.work(dir.path(), &[&"x"]).unwrap_err();
    assert!(error.starts_with("Git says: failed to read"), "{error}");
}

#[test]
fn git_has_no_settings_of_the_daemon_and_asks_nobody() {
    let (dir, git) = scripted("env; cat");
    let env = String::from_utf8(git.get(dir.path(), &[]).unwrap()).unwrap();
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
