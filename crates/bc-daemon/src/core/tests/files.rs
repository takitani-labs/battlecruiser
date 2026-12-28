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
