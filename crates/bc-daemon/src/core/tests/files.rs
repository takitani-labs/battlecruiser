use super::*;
use crate::files::Wanted;

fn file(thread: ThreadId, path: &str) -> Call {
    Call::File {
        thread,
        path: path.into(),
        beside: Some("/r/README.md".into()),
    }
}

/// A call that shows the file and its folder as the rows of the conversation do.
fn tool(key: u64, parent: Option<u64>, kind: ToolKind, label: &str, folder: &str) -> Event {
    Event::Item {
        key: Key(key),
        parent: parent.map(Key),
        status: Status::Done,
        content: Content::Tool(Tool {
            name: "test".into(),
            kind,
            label: label.into(),
            detail: folder.into(),
            note: String::new(),
            changed: None,
            outside: None,
        }),
        parts: None,
    }
}

#[test]
fn a_file_is_looked_for_where_the_agents_had_it() {
    let mut c = started();
    c.ev(begin());
    c.ev(tool(1, None, ToolKind::Edit, "Edit plan.md", "/old"));
    c.ev(tool(2, None, ToolKind::Agent, "Agent: look", "Explore"));
    c.ev(tool(3, Some(2), ToolKind::Read, "Read plan.md", "~/brain"));
    c.ev(tool(4, None, ToolKind::Edit, "Edit plan.md", "/new"));
    c.ev(tool(5, None, ToolKind::Read, "Read plan.md", "/new"));
    c.ev(tool(6, None, ToolKind::Read, "Read theplan.md", "/other"));
    c.ev(tool(7, None, ToolKind::Command, "Run cat plan.md", "/run"));
    c.ev(tool(8, None, ToolKind::Edit, "Edit x.markdown", "/last"));
    c.ev(tool(9, None, ToolKind::Read, "Read main.rs", "/code"));
    let out = c.call_as(1, file(T, "docs/plan.md"));
    let wanted = Wanted {
        find: false,
        path: "docs/plan.md".into(),
        beside: Some("/r/README.md".into()),
        folder: "/p".into(),
        touched: ["/new", "~/brain", "/old"].map(Into::into).into(),
        others: ["/last", "/other"].map(Into::into).into(),
    };
    let [Out::File(_, asked)] = out.as_slice() else {
        panic!()
    };
    assert_eq!(*asked, wanted);
    assert_eq!(
        c.err(file(ThreadId(99), "docs/plan.md")),
        ErrorCode::NotFound
    );
}

#[test]
fn only_folders_where_the_agents_used_this_name_count_for_code() {
    let mut c = started();
    c.ev(begin());
    c.ev(tool(1, None, ToolKind::Read, "Read main.rs", "/old"));
    c.ev(tool(2, None, ToolKind::Edit, "Edit main.rs", "/new"));
    c.ev(tool(3, None, ToolKind::Read, "Read other.rs", "/other"));
    c.ev(tool(4, None, ToolKind::Edit, "Edit main.rs", "/new"));
    c.ev(tool(5, None, ToolKind::Read, "Read plan.md", "/docs"));
    c.ev(tool(6, None, ToolKind::Read, "Read domain.rs", "/similar"));
    c.ev(tool(7, None, ToolKind::Read, "Read my main.rs", "/space"));
    c.ev(tool(8, None, ToolKind::Command, "Run main.rs", "/run"));
    let find = |thread| Call::Find {
        thread,
        path: "src/main.rs".into(),
        beside: None,
    };
    for call in [file(T, "src/main.rs"), find(T)] {
        let out = c.call_as(1, call.clone());
        let [Out::File(_, wanted)] = out.as_slice() else {
            panic!()
        };
        assert_eq!(wanted.find, matches!(call, Call::Find { .. }));
        assert_eq!(wanted.touched, ["/new", "/old"]);
        assert!(wanted.others.is_empty());
    }
    assert_eq!(c.err(find(ThreadId(99))), ErrorCode::NotFound);
}

#[test]
fn one_edit_can_name_several_files() {
    let mut c = started();
    c.ev(begin());
    c.ev(tool(
        1,
        None,
        ToolKind::Edit,
        "Edit 2 files",
        "src/a.rs, ~/other/b.rs",
    ));
    c.ev(tool(
        2,
        None,
        ToolKind::Edit,
        "Edit 3 files",
        "docs/plan.md, ~/old/notes.markdown, lib/a.rs",
    ));
    for (name, folders, others) in [
        ("a.rs", vec!["lib", "src"], vec![]),
        ("b.rs", vec!["~/other"], vec![]),
        ("plan.md", vec!["docs"], vec!["~/old"]),
    ] {
        let out = c.call_as(1, file(T, name));
        let [Out::File(_, wanted)] = out.as_slice() else {
            panic!()
        };
        assert_eq!(wanted.touched, folders);
        assert_eq!(wanted.others, others);
    }
}
