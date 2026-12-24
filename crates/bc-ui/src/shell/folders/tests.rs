use super::*;
use crate::shell::tests::project;
use bc_proto::CallError;

#[test]
fn paths_expand_home_and_use_the_last_folder_as_base() {
    for (input, dir, filter) in [
        ("~/", "/person", ""),
        ("~", "/person", ""),
        ("~/código/a", "/person/código", "a"),
        ("/", "/", ""),
        ("//", "/", ""),
        ("/mnt/archive/", "/mnt/archive", ""),
        ("/tmp/fo", "/tmp", "fo"),
        ("code", "/work", "code"),
        ("", "/work", ""),
        ("./a", "/work/.", "a"),
        ("repo/part", "/work/repo", "part"),
        ("a/b/", "/work/a/b", ""),
        ("../test", "/work/..", "test"),
        ("~/work//mnt/archive/a", "/mnt/archive", "a"),
        ("/tmp/~/code/a", "/person/code", "a"),
        ("/tmp/~", "/tmp", "~"),
    ] {
        assert_eq!(
            resolve(input, "/work", "/person"),
            (dir.into(), filter.into()),
            "{input}"
        );
    }
    assert_eq!(
        resolve("xyz/a", "/", "/person"),
        ("/xyz".into(), "a".into())
    );
    assert_eq!(parent("/"), "/");
    assert_eq!(parent("/work/a"), "/work");
    assert_eq!(start([].into_iter(), "/me"), "/me");
    let mut projects = [project(1, "a"), project(2, "b"), project(3, "c")];
    projects[0].path = "/else/a".into();
    assert_eq!(start(projects.iter(), "/me"), "/work");
}

fn entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        link: false,
        garbled: false,
    }
}

#[test]
fn no_selection_before_an_edit_cannot_add_the_parent() {
    let list = Listing::new(Folder {
        path: "/work".into(),
        folders: vec![],
    });
    let bad = Entry {
        garbled: true,
        ..entry("wrong")
    };
    for (selected, touched, text, expected) in [
        (None, false, "/work/", Enter::None),
        (None, true, "/work/", Enter::Add("/work".into())),
        (None, true, "/work/no", Enter::None),
        (None, true, "", Enter::None),
        (
            Some(entry("name")),
            false,
            "/work/",
            Enter::Add("/work/name".into()),
        ),
        (
            Some(entry("known")),
            true,
            "kn",
            Enter::Open(ProjectId(2), "known".into()),
        ),
        (Some(bad), true, "wrong", Enter::Garbled),
    ] {
        assert_eq!(
            enter(
                &list,
                selected.as_ref(),
                touched,
                text,
                [project(2, "known")].iter()
            ),
            expected
        );
    }
}

#[test]
fn all_folders_count_and_links_stay_in_natural_order() {
    let list = Listing::new(Folder {
        path: "/".into(),
        folders: vec![
            entry("v10"),
            entry(".secret"),
            Entry {
                link: true,
                ..entry("v2")
            },
            entry("v1"),
        ],
    });
    assert_eq!(
        list.count(3, false),
        "3 of 4 folders · 1 hidden, type . to show"
    );
    let found = |filter| {
        list.matches(filter)
            .iter()
            .map(|i| list.entry(*i).unwrap().name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(found(""), ["v1", "v2", "v10"]);
    assert_eq!(found("V1"), ["v1", "v10"]);
    assert!(found("secret").is_empty());
    assert_eq!(found(".s"), [".secret"]);
    assert_eq!(list.count(1, true), "1 of 4 folders");
    assert_eq!(list.child(&entry("v10")), "/v10");
}

#[test]
fn a_combining_mark_before_a_dot_does_not_hide_a_folder() {
    let list = Listing::new(Folder {
        path: "/".into(),
        folders: vec![entry("\u{301}.visible"), entry(".hidden")],
    });
    let shown = list.matches("");
    assert_eq!(
        list.count(shown.len(), false),
        "1 of 2 folders · 1 hidden, type . to show"
    );
}

#[test]
fn read_errors_name_the_path_and_cause() {
    for (code, expected) in [
        (ErrorCode::NotFound, "There is no folder /docs."),
        (ErrorCode::Denied, "Can't read /docs: permission denied."),
        (ErrorCode::NotAFolder, "/docs is a file, not a folder."),
        (ErrorCode::Internal, "Broken link."),
    ] {
        let err = CallFailed::Refused(CallError {
            code,
            message: "Broken link.".into(),
        });
        assert_eq!(failure("/docs", err), expected);
    }
}
