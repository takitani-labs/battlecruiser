use super::*;
use bc_proto::{Format, Part};

fn file(kind: ChangeKind, path: &str) -> ChangedFile {
    ChangedFile {
        path: FilePath::Text(path.into()),
        from: None,
        kind,
        lines: Some(Changed {
            added: 1,
            removed: 0,
        }),
        binary: false,
    }
}

#[test]
fn a_name_stays_in_its_line_whatever_it_is() {
    for (path, name, folder) in [
        ("a.rs", "a.rs", ""),
        ("src/deep/a.rs", "a.rs", "src/deep"),
        ("my notes/São João.md", "São João.md", "my notes"),
        ("src/a\nb\t\u{1b}[31m.rs", "a\\nb\\t\\u{1b}[31m.rs", "src"),
        ("lib/", "lib/", ""),
        ("lib/inner/", "inner/", "lib"),
        ("/", "/", ""),
        ("", "", ""),
    ] {
        let path = FilePath::Text(path.into());
        assert_eq!(split(&path), (name.into(), folder.into()), "{path:?}");
    }
    let bytes = FilePath::Bytes(b"src/caf\xe9.rs".to_vec());
    assert_eq!(split(&bytes), ("caf\u{fffd}.rs".into(), "src".into()));
}

#[test]
fn it_says_since_what() {
    let worktree = |base: Option<&str>| Worktree {
        branch: Some("x".into()),
        base: base.map(str::to_owned),
        folder: String::new(),
        removed: false,
    };
    assert_eq!(since(None), "not committed");
    assert_eq!(since(Some(&worktree(Some("main")))), "since main");
    assert_eq!(since(Some(&worktree(None))), "since the thread began");
}

#[test]
fn it_says_what_comes_back() {
    let worktree = |branch: Option<&str>| Worktree {
        branch: branch.map(str::to_owned),
        base: None,
        folder: String::new(),
        removed: true,
    };
    let back = "he next message brings the folder back.";
    assert_eq!(
        removed(&worktree(Some("x"))),
        format!("The worktree is removed. Its branch x is still there, and t{back}")
    );
    let none = format!("The worktree is removed. T{back}");
    assert_eq!(removed(&worktree(None)), none);
}

/// The words that stand above a diff.
#[test]
fn what_a_diff_cannot_show_is_said() {
    let open = |file: ChangedFile| Open {
        file,
        gone: false,
        lines: None,
        ends: false,
        failed: None,
    };
    for (kind, note) in [
        (ChangeKind::Added, ""),
        (ChangeKind::Changed, ""),
        (ChangeKind::Deleted, ""),
        (
            ChangeKind::Mode,
            "Only whether it can be executed has changed.",
        ),
        (
            ChangeKind::Submodule,
            "It is a repository of its own. Only its commit counts here.",
        ),
        (
            ChangeKind::Conflict,
            "Two sides changed it, and nobody has decided yet.",
        ),
    ] {
        assert_eq!(notes(&open(file(kind, "a"))), note, "{kind:?}");
        let binary = ChangedFile {
            binary: true,
            ..file(kind, "a")
        };
        assert_eq!(
            notes(&open(binary)),
            "It is binary or very large, so there are no lines to show."
        );
    }
    let mut moved = open(ChangedFile {
        from: Some(FilePath::Text("old/a\n.rs".into())),
        ..file(ChangeKind::Moved, "new/a.rs")
    });
    assert_eq!(notes(&moved), "It was old/a\\n.rs.");
    moved.failed = Some("Git says: fatal: no.".into());
    assert_eq!(notes(&moved), "It was old/a\\n.rs. Git says: fatal: no.");
    moved.gone = true;
    assert_eq!(notes(&moved), "This file has no changes any more.");
}

#[gpui::test]
fn what_is_cut_or_empty_is_said(cx: &mut gpui::TestAppContext) {
    use super::super::diff::{Diff, Lines};
    use gpui::AppContext as _;
    let mut notes = |kind, bytes, total| {
        let part = Part {
            format: Format::Diff,
            before: 0,
            bytes,
            total,
            file: None,
            picture: None,
        };
        let diff = cx.new(|_| Diff::new(Lines::read(String::new(), Default::default())));
        super::notes(&Open {
            file: file(kind, "a"),
            gone: false,
            lines: Some((part, diff)),
            ends: false,
            failed: None,
        })
    };
    assert_eq!(notes(ChangeKind::Changed, 100, 100), "");
    assert_eq!(notes(ChangeKind::Added, 0, 0), "There are no lines in it.");
    assert_eq!(notes(ChangeKind::Moved, 0, 0), "Nothing in it has changed.");
    assert_eq!(
        notes(ChangeKind::Changed, 8 << 20, 31 << 20),
        "Cut: the first 8.0 MB of 31.0 MB are here."
    );
}
