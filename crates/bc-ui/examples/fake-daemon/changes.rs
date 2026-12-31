//! Threads in worktrees of their own, and what git would say about them.

use crate::{data, error, not_found};
use bc_proto::*;
use std::time::Duration;

/// Not in a repository.
const LOOSE: ProjectId = ProjectId(9);

/// Every third thread has one, besides those that show something of their own.
pub fn worktree(thread: ThreadId, title: &str, project: &str) -> Option<Worktree> {
    let has = match thread.0 {
        3 | 4 | 6 | 9 | 10 => true,
        1..12 => false,
        n => n % 3 == 0,
    };
    let shown = has.then(|| new(title, project));
    shown.map(|worktree| Worktree {
        removed: thread.0 == 9,
        // Its agent has checked out a commit.
        branch: worktree.branch.filter(|_| thread.0 != 10),
        ..worktree
    })
}

pub fn new(title: &str, project: &str) -> Worktree {
    let words = title.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).take(6).collect();
    let branch = words.join("-").to_lowercase();
    Worktree {
        folder: format!("{project}--worktrees/{branch}"),
        branch: Some(branch),
        base: Some("master".into()),
        removed: false,
    }
}

/// Thread 2 has gone to a worktree that its agent made, and so has every seventh.
pub fn elsewhere(thread: ThreadId, project: &str) -> Option<Tree> {
    let name = match thread.0 {
        2 => "custom-shortcuts".into(),
        n if n > 12 && n % 7 == 0 => format!("made-by-agent-{n}"),
        _ => return None,
    };
    Some(Tree {
        folder: format!("{project}--worktrees/{name}"),
        branch: Some(name),
        gone: false,
    })
}

pub fn trees<'a>(
    project: &Project,
    threads: impl Iterator<Item = &'a Thread>,
) -> Option<Vec<Tree>> {
    if project.id == LOOSE {
        return None;
    }
    let tree = |name: &str, branch: Option<&str>, gone| Tree {
        folder: format!("{}--worktrees/{name}", project.path),
        branch: branch.map(Into::into),
        gone,
    };
    let own = threads.filter_map(|thread| {
        let own = thread.worktree.as_ref().filter(|own| !own.removed);
        let own = own.map(|own| Tree {
            folder: own.folder.clone(),
            branch: own.branch.clone(),
            gone: false,
        });
        thread.elsewhere.clone().or(own)
    });
    let mut all: Vec<_> = own.collect();
    all.push(tree("nobody-works-here", Some("spike"), false));
    all.push(tree("deleted-by-hand", None, true));
    all.sort_by(|a, b| a.folder.cmp(&b.folder));
    all.dedup();
    let home = Tree {
        folder: project.path.clone(),
        branch: Some("master".into()),
        gone: false,
    };
    all.insert(0, home);
    Some(all)
}

/// How long git works on it. A message with "full disk" can't start in a worktree.
pub fn pause(call: &Call) -> Duration {
    Duration::from_millis(match call {
        Call::Start { worktree: true, .. } | Call::StartInteractive { worktree: true, .. } => 1500,
        Call::RemoveWorktree { .. } => 700,
        Call::Changes { .. } => 60,
        Call::Worktrees { .. } => 8,
        Call::Diff { .. } => 20,
        _ => 0,
    })
}

pub fn cannot_start(prompt: &Prompt) -> Result<(), CallError> {
    if prompt.text.contains("full disk") {
        return Err(git(
            "The worktree could not be created. Git says: error: unable to write file src/parser.rs: No space left on \
             device. fatal: Could not reset index file to revision 'HEAD'.",
        ));
    }
    Ok(())
}

fn git(message: &str) -> CallError {
    error(ErrorCode::Internal, message)
}

pub fn in_repository(project: ProjectId) -> Reply {
    Reply::InRepository(project != LOOSE)
}

/// Why the worktree of this thread has to stay.
pub fn keeps(thread: &Thread) -> Option<CallError> {
    let why = match thread.id.0 {
        _ if !matches!(thread.state, State::Idle | State::Failed) => {
            "An agent still works in this worktree."
        }
        6 => {
            "Some of it is not committed: generated/part-0/table-00000.rs, generated/part-0/table-00001.rs, \
              generated/part-0/table-00002.rs and 19997 more."
        }
        _ => return None,
    };
    Some(error(ErrorCode::Busy, why))
}

fn row(kind: ChangeKind, path: &str, lines: impl Into<Option<(u32, u32)>>) -> ChangedFile {
    let lines = lines.into();
    ChangedFile {
        path: FilePath::Text(path.into()),
        from: None,
        kind,
        lines: lines.map(|(added, removed)| Changed { added, removed }),
        binary: false,
    }
}

fn moved(from: &str, path: &str, lines: (u32, u32)) -> ChangedFile {
    ChangedFile {
        from: Some(FilePath::Text(from.into())),
        ..row(ChangeKind::Moved, path, lines)
    }
}

const LONG: &str = "importer/a_folder_with_a_long_name/and_another_one_inside_it/that_goes_on/\
                    a_file_whose_name_does_not_fit_either_into_a_narrow_panel.py";

fn every_kind() -> Vec<ChangedFile> {
    use ChangeKind::*;
    vec![
        row(Changed, ".github/workflows/ci.yml", (4, 1)),
        ChangedFile {
            binary: true,
            ..row(Added, "assets/logo.png", None)
        },
        ChangedFile {
            binary: true,
            ..row(Changed, "data/rates.sqlite", None)
        },
        row(Added, "data/rows.json", (81_920, 0)),
        row(Conflict, "importer/client.py", (14, 5)),
        row(Added, "importer/empty.py", (0, 0)),
        row(Changed, "importer/retry.py", (38, 2)),
        moved("importer/util.py", "importer/time/parse.py", (3, 3)),
        moved("importer/limits.py", "importer/limits/bulk.py", (0, 0)),
        row(Changed, LONG, (1, 1)),
        row(Deleted, "importer/old_client.py", (0, 212)),
        row(Mode, "scripts/release.sh", (0, 0)),
        row(Added, "tests/line\nbreak.txt", (1, 0)),
        row(Changed, "tests/test_retry.py", (6, 2)),
        row(Added, "tests/recorded/everything.jsonl", None),
        row(Submodule, "vendor/protocol", None),
    ]
}

/// `turns` is how many the thread had, so that there is news after each.
pub fn list(thread: &Thread, turns: usize) -> Result<Option<Changes>, CallError> {
    use ChangeKind::*;
    let mut files = match thread.id.0 {
        1 | 10 => vec![],
        3 => every_kind(),
        5 => return Err(git("Git says: fatal: index file corrupt.")),
        6 => {
            let file = |i: u32| {
                let path = format!("generated/part-{}/table-{i:05}.rs", i / 1000);
                row(
                    if i.is_multiple_of(7) { Changed } else { Added },
                    &path,
                    (i % 90 + 1, 0),
                )
            };
            let first = row(Added, "all_tables.rs", (50_000, 0));
            [first].into_iter().chain((0..19_999).map(file)).collect()
        }
        7 => return Err(git("The folder /tmp/ledger is gone.")),
        _ if thread.project == LOOSE => return Ok(None),
        _ => vec![
            row(Changed, "docs/steps.md", (turns as u32, 0)),
            row(Changed, "importer/retry.py", (6, 2)),
            row(Added, "notes.txt", (1, 0)),
            row(Changed, "windows.txt", (3, 3)),
        ],
    };
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut lines = bc_proto::Changed::default();
    for some in files.iter().filter_map(|file| file.lines) {
        lines.added += some.added;
        lines.removed += some.removed;
    }
    Ok(Some(Changes {
        files,
        committed: thread.worktree.is_some() && !matches!(thread.id.0, 3 | 6),
        lines,
    }))
}

pub fn diff(thread: &Thread, turns: usize, path: &FilePath) -> Result<Reply, CallError> {
    let files = list(thread, turns)?.unwrap_or_default().files;
    let Some(file) = files.into_iter().find(|file| file.path == *path) else {
        return Err(not_found("file"));
    };
    let count = file.lines.unwrap_or_default();
    let new = |line: &dyn Fn(u32) -> String| {
        let mut text = format!("@@ -0,0 +1,{} @@\n", count.added);
        text.extend((1..=count.added).map(|n| format!("+{}\n", line(n))));
        text
    };
    let mut total = None;
    let text = match (file.kind, path.to_string().as_str()) {
        _ if file.binary || count.added + count.removed == 0 => String::new(),
        (_, "data/rows.json") => {
            total = Some(31 * 1024 * 1024);
            new(&|n| format!("{{\"row\": {n}, \"state\": \"open\"}},"))
        }
        (ChangeKind::Deleted, _) => {
            let lines = (1..=count.removed).map(|n| format!("-value_{n} = compute({n})\n"));
            format!("@@ -1,{} +0,0 @@\n", count.removed) + &lines.collect::<String>()
        }
        (ChangeKind::Conflict, _) => "\
@@ -11,4 +11,10 @@ class Client:
     def fetch(self, url):
-        return self.session.get(url)
+<<<<<<< HEAD
+        return self.session.get(url, timeout=90)
+=======
+        with self.limit:
+            return self.session.get(url)
+>>>>>>> master
 
     def close(self):
"
        .into(),
        (_, "notes.txt") => {
            "@@ -0,0 +1 @@\n+One line without an end\n\\ No newline at end of file\n".into()
        }
        (_, "windows.txt") => {
            let lines = ["[server]", "port = 8080", "name = \"studio\""];
            let old = lines.map(|line| format!("-{line}\r\n")).concat();
            format!(
                "@@ -1,3 +1,3 @@\n{old}{}",
                old.replace('-', "+").replace('\r', "")
            )
        }
        (ChangeKind::Added, "all_tables.rs") => new(&|n| {
            format!(
                "    pub const ROW_{n}: Row = Row::new({n}, \"maçã número {n}\", Some({}));",
                n * 7
            )
        }),
        (ChangeKind::Added, _) => new(&|n| format!("pub const VALUE_{n}: u32 = {n};")),
        (_, "docs/steps.md") => new(&|n| format!("Step {n} is done.")),
        _ => data::DIFF.into(),
    };
    let bytes = text.len() as u64;
    Ok(Reply::Diff {
        part: Part {
            format: Format::Diff,
            before: 0,
            bytes,
            total: total.unwrap_or(bytes),
            file: None,
            picture: None,
        },
        text,
    })
}
