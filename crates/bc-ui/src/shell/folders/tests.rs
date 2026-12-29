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
    let mut projects = [project(3, "c"), project(1, "a"), project(2, "b")];
    projects[0].path = "/work/repos/c".into();
    assert_eq!(start(projects.iter(), "/me"), "/work/repos");
}

fn entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        link: false,
        garbled: false,
        repo: false,
    }
}

#[test]
fn enter_goes_into_a_folder_and_adds_a_repository() {
    let list = |repo| {
        Listing::new(Folder {
            path: "/work".into(),
            repo,
            folders: vec![],
        })
    };
    let repo = |name| Entry {
        repo: true,
        ..entry(name)
    };
    let bad = Entry {
        garbled: true,
        ..repo("wrong")
    };
    let add = |path: &str| Enter::Add(path.into());
    let into = |path: &str| Enter::Into(path.into());
    let known = || Enter::Open(ProjectId(2), "known".into());
    for (selected, inside, touched, text, expected) in [
        (
            Some(entry("name")),
            false,
            false,
            "/work/",
            into("/work/name"),
        ),
        (
            Some(repo("name")),
            false,
            false,
            "/work/",
            add("/work/name"),
        ),
        // A folder that was added by mistake must not stand in the way.
        (Some(entry("known")), false, true, "kn", into("/work/known")),
        (Some(repo("known")), false, true, "kn", known()),
        (Some(bad), false, true, "wrong", Enter::Garbled),
        (None, false, true, "/work/", Enter::None),
        (None, true, true, "/work/", add("/work")),
        // Before anything was typed, and while a name matches nothing.
        (None, true, false, "/work/", Enter::None),
        (None, true, true, "/work/no", Enter::None),
        (None, true, true, "", Enter::None),
    ] {
        let projects = [project(2, "known")];
        let action = enter(
            &list(inside),
            selected.as_ref(),
            touched,
            text,
            projects.iter(),
        );
        assert_eq!(action, expected, "{selected:?} {inside} {touched} {text}");
    }
}

#[test]
fn all_folders_count_and_links_stay_in_natural_order() {
    let list = Listing::new(Folder {
        path: "/srv".into(),
        repo: false,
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
    assert_eq!(list.child(&entry("v10")), "/srv/v10");
}

#[test]
fn a_combining_mark_before_a_dot_does_not_hide_a_folder() {
    let list = Listing::new(Folder {
        path: "/".into(),
        repo: false,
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

#[test]
fn a_word_finds_what_is_new_before_what_is_a_project() {
    let found = |path: &str, last| Recent {
        path: path.into(),
        last,
        repo: true,
    };
    let recent = [
        found("/work/fruit/mango", 90),
        found("/work/known", 80),
        found("/work/lab/Café", 70),
        found("/other/mango-web", 60),
        found("/", 50),
    ];
    let mut projects = [
        project(1, "zebra"),
        project(2, "known"),
        project(3, "apple"),
    ];
    projects[1].name = "renamed".into();
    let finder = Finder::new(&recent, projects.iter());
    let named = |text| {
        let found = finder.matches(text).into_iter();
        found
            .map(|i| finder.all[i].name.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(finder.new, 4);
    assert_eq!(
        named(""),
        [
            "mango",
            "Café",
            "mango-web",
            "/",
            "renamed",
            "apple",
            "zebra"
        ]
    );
    assert_eq!(named(" MANGO "), ["mango", "mango-web"]);
    assert_eq!(named("web"), ["mango-web"]);
    assert_eq!(named("cafe"), ["Café"]);
    // Words from the path, in any order. The name wins.
    assert_eq!(named("mango fruit"), ["mango"]);
    assert_eq!(named("lab"), ["Café"]);
    assert_eq!(named("known"), ["renamed"]);
    assert!(named("nothing").is_empty());
    let project = &finder.all[4];
    assert_eq!((project.project, project.last), (Some(ProjectId(2)), 80));
    assert_eq!(Finder::new(&[], [].iter()).matches(""), [0; 0]);
}

#[cfg(windows)]
#[test]
fn every_drive_has_a_top_of_its_own() {
    for (input, dir, filter) in [
        ("C:/", "C:/", ""),
        ("C:/Us", "C:/", "Us"),
        ("C:/Users/", "C:/Users", ""),
        ("~/code/D:/work/a", "D:/work", "a"),
        ("//D:/work/", "D:/work", ""),
        ("/", "/", ""),
        ("code/a", "C:/work/code", "a"),
    ] {
        assert_eq!(
            resolve(input, "C:/work", "C:/Users/person"),
            (dir.into(), filter.into()),
            "{input}"
        );
    }
    assert_eq!(typed(r"C:\Users\a"), "C:/Users/a");
    assert_eq!(parent("C:/Users"), "C:/");
    assert_eq!(parent("C:/"), "/");
    let list = |path: &str| {
        Listing::new(Folder {
            path: path.into(),
            repo: false,
            folders: vec![],
        })
    };
    assert_eq!(list("/").child(&entry("D:")), "D:/");
    assert_eq!(list("D:/").child(&entry("work")), "D:/work");
}
