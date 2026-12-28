use super::*;

// The disk of a Mac takes only names in Unicode.
#[test]
#[cfg(target_os = "linux")]
fn a_name_can_be_any_bytes() {
    use bc_proto::ChangeKind::{self, *};
    use std::os::unix::ffi::OsStringExt as _;

    let repo = Repo::new();
    let odd: [&[u8]; 5] = [
        b"caf\xe8",
        b"caf\xe9",
        b"new\nline",
        b"tab\tand \xff",
        b"?\x01",
    ];
    for name in odd {
        repo.write(std::ffi::OsString::from_vec(name.into()), name);
    }
    let look = repo.look();
    let check = |kind: ChangeKind, first: &str| {
        let files = look.list().files;
        assert_eq!(files.len(), 5);
        for name in odd {
            let file = files.iter().find(|f| f.path.as_bytes() == name).unwrap();
            assert_eq!(file.kind, kind);
            let (_, text) = look.diff(file);
            let shown = String::from_utf8_lossy(name);
            let shown = shown.lines().next().unwrap();
            assert!(text.contains(&format!("\n{first}{shown}")), "{text}");
            // It survives the socket.
            let wire = serde_json::to_string(&file.path).unwrap();
            assert_eq!(serde_json::from_str::<FilePath>(&wire).unwrap(), file.path);
        }
    };
    check(Added, "+");
    repo.commit("odd");
    assert_eq!(look.rows(), [""; 0]);
    for name in odd {
        repo.write(
            std::ffi::OsString::from_vec(name.into()),
            [b"first\n", name].concat(),
        );
    }
    check(Changed, "+first\n ");
}

#[test]
fn a_long_diff_is_cut_and_says_how_long_it_was() {
    let repo = Repo::new();
    // Three bytes each, so that no round number of bytes is the end of a letter.
    repo.write("one line", "界".repeat(4_000_000));
    let many = "a line of twenty by\n".repeat(500_000);
    repo.write("many lines", &many);
    let look = repo.look();
    let list = look.list();
    assert_eq!(
        look.rows(),
        ["many lines Added +500000 -0", "one line Added +1 -0"]
    );
    let (part, text) = look.diff(&list.files[0]);
    assert_eq!(
        part.total,
        10_500_000 + "@@ -0,0 +1,500000 @@\n".len() as u64
    );
    let most = 8 * 1024 * 1024;
    assert_eq!((part.bytes, text.len()), (most, most as usize));
    let (part, text) = look.diff(&list.files[1]);
    let around = "@@ -0,0 +1 @@\n+\n\\ No newline at end of file\n".len() as u64;
    assert_eq!(part.total, 12_000_000 + around);
    assert!((most - 3..=most).contains(&part.bytes));
    assert_eq!(part.bytes, text.len() as u64);
    assert!(text.ends_with('界'));
}

#[test]
fn a_diff_of_very_many_short_lines_is_cut_as_well() {
    let repo = Repo::new();
    repo.write("new", "1\n".repeat(600_000));
    let look = repo.look();
    let (part, text) = look.diff(&look.list().files[0]);
    assert_eq!(text.lines().count(), 400_000);
    assert!(text.ends_with("+1\n"));
    assert_eq!(part.bytes, text.len() as u64);
    assert_eq!(
        part.total,
        1_800_000 + "@@ -0,0 +1,600000 @@\n".len() as u64
    );
}

#[test]
fn a_folder_that_nobody_ignored_is_listed_whole() {
    let repo = Repo::new();
    for n in 0..5000 {
        repo.write(format!("modules/{}/{n:04}", n / 100), "one\ntwo\n");
    }
    let list = repo.look().list();
    assert_eq!((list.files.len(), list.lines.added), (5000, 10_000));
    assert!(
        list.files
            .is_sorted_by(|a, b| a.path.as_bytes() < b.path.as_bytes())
    );

    // There can be more in them than anybody wants to wait for.
    let mut files = list.files;
    files.iter_mut().for_each(|file| file.lines = None);
    changes::new::count_all(&repo.at(""), &mut files, 8000);
    let counted = files.iter().filter(|file| file.lines.is_some()).count();
    assert_eq!((counted, files.len()), (1000, 5000));
}

#[test]
fn nobody_looks_into_a_very_large_file() {
    let repo = Repo::new();
    for (name, size) in [("file", 33 << 20), ("new", 2 << 30)] {
        // It begins like a text, and takes no room on the disk.
        repo.write(name, "text\n".repeat(20_000));
        let file = fs::File::options().write(true).open(repo.at(name));
        file.unwrap().set_len(size).unwrap();
    }
    let look = repo.look();
    assert_eq!(look.rows(), ["file Changed binary", "new Added binary"]);
    for file in look.list().files {
        let (part, text) = look.diff(&file);
        assert_eq!((part.total, text.as_str()), (0, ""));
    }
}

/// So many or so large that git would need long for them. One that moved is then a new one.
#[test]
fn too_many_new_files_are_counted_without_git() {
    let repo = Repo::new();
    repo.run("", &["rm", "--quiet", "--cached", "file"]);
    for n in 0..1000 {
        repo.write(format!("new/{n:04}"), "one\ntwo\nthree\n");
    }
    let look = repo.look();
    let rows = look.rows();
    assert_eq!(rows.len(), 1001);
    assert_eq!(rows[..2], ["file Changed +3 -3", "new/0000 Added +3 -0"]);
    // Git takes over as soon as there are fewer.
    fs::remove_file(repo.at("new/0000")).unwrap();
    assert_eq!(look.list().files.len(), 999);
    fs::rename(repo.at("file"), repo.at("new/0000")).unwrap();
    let rows = look.rows();
    assert_eq!(rows.len(), 1000);
    assert_eq!(rows[0], "file -> new/0000 Moved +0 -0");
}

/// Somebody wrote it as another user, or it went away.
#[test]
fn a_new_file_that_nobody_may_read_does_not_hide_the_others() {
    let repo = Repo::new();
    repo.write("secret", "one\n");
    repo.write("text", "one\n");
    let mode = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(repo.at("secret"), mode).unwrap();
    };
    mode(0);
    let look = repo.look();
    assert_eq!(look.rows(), ["secret Added", "text Added +1 -0"]);
    let secret = &look.list().files[0].path;
    let error = changes::diff(&repo.git, &look.folder, None, secret, None).unwrap_err();
    assert!(error.contains("Permission denied"), "{error}");
    mode(0o600);
}

#[test]
fn a_file_that_is_committed_while_somebody_looks_is_not_missing() {
    let mut repo = Repo::new();
    let worktree = repo.made("x");
    let folder = Path::new(&worktree.path);
    // Right after the first of the two things that the list is made of.
    let commit = "git add new && git commit --quiet -m now && : > \"$HOME/done\"";
    let script = "git \"$@\" || exit\ncase \"$*\" in *ls-files*|*--raw*) [ -e \"$HOME/done\" ] ||";
    repo.scripted(&format!("{script} {{ {commit}; }};; esac"));
    put(&folder.join("new"), "one\n");
    let list = changes::list(&repo.git, folder, Some(&worktree))
        .unwrap()
        .unwrap();
    assert!(repo.around().join("home/done").exists());
    let names: Vec<_> = list.files.iter().map(|f| f.path.to_string()).collect();
    assert_eq!(names, ["new"]);
}
