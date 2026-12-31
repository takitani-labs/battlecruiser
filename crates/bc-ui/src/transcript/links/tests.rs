use super::*;

fn files(text: &str) -> Vec<&str> {
    let all = all(text, 0).into_iter();
    let files = all.filter(|(_, link)| matches!(link, Link::File(_)));
    files.map(|(r, _)| &text[r]).collect()
}

#[test]
fn a_file_is_found_wherever_a_text_names_it() {
    for (text, named) in [
        ("See docs/plan.md.", "docs/plan.md"),
        ("(~/notes/café.md)", "~/notes/café.md"),
        ("Leia o plano.md: está lá", "plano.md"),
        ("plan.md:12 and more", "plan.md"),
        ("plan.md#goals", "plan.md"),
        ("read @docs/plan.md", "docs/plan.md"),
        ("**/tmp/plan.md", ""),
        ("/tmp/plan.md", "/tmp/plan.md"),
        ("file=/tmp/plan.md", "/tmp/plan.md"),
        ("plan.md's end", "plan.md"),
        ("CHANGELOG-1.2.md…", "CHANGELOG-1.2.md"),
    ] {
        let wanted = Some(named).filter(|named| !named.is_empty());
        assert_eq!(files(text), Vec::from_iter(wanted), "{text}");
    }
    assert_eq!(
        files("\"../a b/plan.markdown\""),
        ["../a", "b/plan.markdown"]
    );
    assert_eq!(files("a.md, b.md\nc.md"), ["a.md", "b.md", "c.md"]);
}

#[test]
fn what_only_looks_like_a_file_is_none() {
    for text in [
        "a .md file",
        "*.md",
        "docs/*.md",
        "plan.mdx",
        "plan.md.bak",
        "plan.md/index",
        "plan.md-old",
        "$HOME/plan.md",
        "<name>/README.md",
        "{one,two}/README.md",
        "docs/**/README.md",
        "ssh://host/plan.md",
        "main.rs",
        ".md",
        "../.md",
    ] {
        assert_eq!(files(text), [""; 0], "{text}");
    }
}

#[test]
fn an_address_stays_whole() {
    let text = "https://a.org/README.md then b.md, http://c.org/d.md?raw and e.md";
    let all: Vec<_> = all(text, 0)
        .into_iter()
        .map(|(r, link)| (&text[r], link))
        .collect();
    let web = |s: &'static str| (s, Link::Web(s.into()));
    let file = |s: &'static str| (s, Link::File(s.into()));
    assert_eq!(
        all,
        [
            web("https://a.org/README.md"),
            file("b.md"),
            web("http://c.org/d.md?raw"),
            file("e.md"),
        ]
    );
}

#[test]
fn an_address_ends_at_an_unmatched_closing_sign() {
    let short = "https://a.example/x";
    for (text, url) in [
        ("`curl 'https://a.example/x'`", short),
        ("[https://a.example/x]", short),
        ("fetch('https://a.example/x').then(f)", short),
        ("(see https://a.example/x).", short),
        ("https://a.example/x.,;:!?' ]", short),
        ("https://a.example/x]suffix[", short),
        ("https://a.example/x_(y)", "https://a.example/x_(y)"),
        ("https://a.example/?ids[]=1", "https://a.example/?ids[]=1"),
        ("http://[::1]", "http://[::1]"),
        ("https://a.example/it's", "https://a.example/it's"),
    ] {
        let start = text.find(url).unwrap();
        assert_eq!(
            all(text, 0),
            [(start..start + url.len(), Link::Web(url.into()))],
            "{text}"
        );
    }
}

#[test]
fn a_link_leads_to_the_web_or_to_a_document() {
    for (address, path) in [
        ("main.rs", "main.rs"),
        ("plan.md", "plan.md"),
        ("../plan.md#goals", "../plan.md"),
        ("/tmp/my%20plan.md", "/tmp/my plan.md"),
        ("file:///tmp/plan.md", "/tmp/plan.md"),
        ("plan.md:12-20", "plan.md"),
        ("plan.md:12:4", "plan.md"),
        ("a%0ab.md", "a\nb.md"),
        ("my plan.markdown", "my plan.markdown"),
    ] {
        assert_eq!(
            Link::to(address),
            Some(Link::File(path.into())),
            "{address}"
        );
    }
    for address in ["https://a.org/plan.md", "HTTP://a.org", "mailto:a@b"] {
        assert_eq!(Link::to(address), Some(Link::Web(address.into())));
    }
    for address in [
        "",
        "#goals",
        "http:",
        "javascript:a.md//",
        "ftp://a.org/plan.md",
        ".md",
        "a\nb.md",
        "%ff.md",
    ] {
        assert_eq!(Link::to(address), None, "{address}");
    }
}

#[test]
fn a_tag_leads_to_a_picture_that_the_message_has() {
    let text = "[Image #2] is https://a.org/[Image #1] and [Image #3] a.md";
    let links = |pictures| {
        let all = all(text, pictures).into_iter();
        all.map(|(r, link)| (r.start, link)).collect::<Vec<_>>()
    };
    let file = (text.len() - 4, Link::File("a.md".into()));
    let address = (14, Link::Web("https://a.org/[Image".into()));
    assert_eq!(links(0), [address.clone(), file.clone()]);
    assert_eq!(
        links(2),
        [(0, Link::Picture(1)), (28, Link::Picture(0)), file]
    );
}

#[test]
fn names_do_not_overlap() {
    assert_eq!(files("a.md..b.md and c.md"), ["a.md", "c.md"]);
}

#[test]
fn every_tag_and_every_address_of_a_long_text_is_found_at_once() {
    let text = "a.md [Image #1] crates/bc-ui/src/main.rs:12-20\n".repeat(60_000);
    let start = crate::clock::worked();
    let found = all(&text, 1);
    assert_eq!(found.len(), 180_000);
    assert!(found.is_sorted_by_key(|(r, _)| r.start));
    assert!((crate::clock::worked() - start).as_millis() < 500);
}

#[test]
fn a_tab_is_one_link_even_when_its_title_names_other_things() {
    let text = "see [Tab #12 https://a.org/plan.md] [Image #1] and [Tab #4 b.md] then c.md";
    let found: Vec<_> = all(text, 1)
        .into_iter()
        .map(|(r, l)| (&text[r], l))
        .collect();
    let file = |number| {
        Link::File(
            home::tab(&home::home().unwrap(), number)
                .to_string_lossy()
                .into_owned()
                .into(),
        )
    };
    assert_eq!(
        found,
        [
            ("[Tab #12 https://a.org/plan.md]", file(12)),
            ("[Image #1]", Link::Picture(0)),
            ("[Tab #4 b.md]", file(4)),
            ("c.md", Link::File("c.md".into()))
        ]
    );
}

#[test]
#[cfg_attr(windows, ignore = "a path from the top begins with a drive there")]
fn paths_in_prose_and_code() {
    for (code, text, shown, path, lines) in [
        (
            false,
            "see /tmp/build-before.",
            "/tmp/build-before",
            "",
            None,
        ),
        (
            true,
            "/tmp/claude-1000/-home-x/scratchpad/build-before",
            "/tmp/claude-1000/-home-x/scratchpad/build-before",
            "",
            None,
        ),
        (false, "~/.zshrc,", "~/.zshrc", "", None),
        (false, "../dd-wt/x", "../dd-wt/x", "", None),
        (false, "./dev.sh", "./dev.sh", "", None),
        (
            false,
            "crates/bc-ui/src/links.rs:12-20.",
            "crates/bc-ui/src/links.rs:12-20",
            "crates/bc-ui/src/links.rs",
            Some((12, 20)),
        ),
        (
            true,
            "links.rs:7:3",
            "links.rs:7:3",
            "links.rs",
            Some((7, 7)),
        ),
        (
            false,
            "src/a.rs#L10-L14",
            "src/a.rs#L10-L14",
            "src/a.rs",
            Some((10, 14)),
        ),
        (true, "crates/bc-ui/", "crates/bc-ui/", "", None),
        (true, "Cargo.toml", "Cargo.toml", "", None),
        (false, "(see @src/main.rs)", "src/main.rs", "", None),
        (true, "report.pdf", "report.pdf", "", None),
        (true, "--out=/tmp/x.csv", "/tmp/x.csv", "", None),
        (
            true,
            "/etc/hosts:3",
            "/etc/hosts:3",
            "/etc/hosts",
            Some((3, 3)),
        ),
        (false, "/home", "/home", "", None),
        (true, "./data:/var/lib/x", "./data", "", None),
        (true, "a.rs:0", "a.rs:0", "a.rs", Some((0, 0))),
        (true, "a.rs:20-12", "a.rs:20-12", "a.rs", Some((20, 20))),
        (true, "a.rs:12abc", "a.rs", "", None),
        (false, "src/foo.rs...", "src/foo.rs", "", None),
        (true, "foo.rs::tests", "foo.rs", "", None),
        (true, "tests/test_a.py::test_b", "tests/test_a.py", "", None),
        (false, "\"/tmp/x.pdf\"", "/tmp/x.pdf", "", None),
        (false, "Path: /tmp/x.pdf", "/tmp/x.pdf", "", None),
        (true, "relatório.pdf", "relatório.pdf", "", None),
        (true, "docs/relatório final.pdf", "final.pdf", "", None),
        (
            true,
            "A.RS#L12C3-15C2",
            "A.RS#L12C3-15C2",
            "A.RS",
            Some((12, 15)),
        ),
        (
            true,
            "a.rs:1:4-20:7",
            "a.rs:1:4-20:7",
            "a.rs",
            Some((1, 20)),
        ),
        (true, "a.rs:1:4-20:7x", "a.rs:1:4-20", "a.rs", Some((1, 20))),
        (true, "a.rs#L12-L15x", "a.rs#L12", "a.rs", Some((12, 12))),
        (true, "a.rs:99_1", "a.rs", "", None),
        (
            false,
            "src/tests.abcdefghij",
            "src/tests.abcdefghij",
            "",
            None,
        ),
        (false, "src/λ.x1", "src/λ.x1", "", None),
        (true, "file.PDF", "file.PDF", "", None),
        (false, "«~/x»", "~/x", "", None),
        (false, "@./a…", "./a", "", None),
    ] {
        let mut out = vec![];
        paths(text, 0..text.len(), code, &mut out);
        let at = text.find(shown).unwrap();
        let path = if path.is_empty() { shown } else { path };
        let named = Named {
            path: path.into(),
            lines,
        };
        assert_eq!(out, [(at..at + shown.len(), Link::File(named))], "{text}");
    }
    let mut out = vec![];
    paths("cat /etc/hosts && ls ~/work", 0..27, true, &mut out);
    assert_eq!(
        out,
        [
            (4..14, Link::File("/etc/hosts".into())),
            (21..27, Link::File("~/work".into()))
        ]
    );
}

#[test]
fn what_looks_like_a_path_is_often_something_else() {
    for text in [
        "/compact",
        "/api/users/list.json",
        "origin/master",
        "text/html",
        "24/12/2026",
        "and/or",
        "/tmp/claude-1000/...",
        "/tmp/…/x.rs",
        "./...",
        "../..",
        "src/…",
        "root@host:/etc/x.conf",
        "$HOME/x.rs",
        "${HOME}/x.rs",
        "<name>/main.rs",
        "src/*.rs",
        "src/*/main.rs",
        "~/work/<name>",
        "/tmp/{a,b}.rs",
        "res.json()",
        "console.log",
        "a@b.com",
        "example.digital",
        "https://a.org/x.rs",
        r"C:\x\y.cs",
        "C:/x/y.cs",
        "-I/usr/include",
        "//server/x.rs",
        "v1.2/3.4",
        "docs/plan.md",
        "**/tmp/x.pdf**",
        "/",
        "~",
        "~/",
        ".env",
        "apps/web/.env",
        "Makefile",
        "a/b.abcdefghijk",
        "a/b..rs",
        "a/b.1rs",
        "a/....../b.pdf",
        "src/f.rs[0]",
        "/tmp/a*/x",
        "%20foo.rs",
        "src/λ.ç",
    ] {
        for code in [false, true] {
            let mut out = vec![];
            paths(text, 0..text.len(), code, &mut out);
            assert!(out.is_empty(), "{text} {out:?}");
        }
    }
    for text in ["links.rs", "crates/bc-ui/", "Node.js", "`file.py`"] {
        assert!(files(text).is_empty(), "{text}");
    }
    let path = format!("./{}", "é".repeat(511));
    assert_eq!(files(&path), [path.as_str()]);
    assert!(files(&format!("{path}x")).is_empty());
}

#[test]
#[cfg_attr(windows, ignore = "a path from the top begins with a drive there")]
fn markdown_destinations_accept_names_that_prose_does_not() {
    for (address, path, lines) in [
        ("main.rs:12", "main.rs", Some((12, 12))),
        ("main.rs:12:5", "main.rs", Some((12, 12))),
        ("main.rs:12-20", "main.rs", Some((12, 20))),
        ("main.rs#L12-L20", "main.rs", Some((12, 20))),
        ("main.rs#L12", "main.rs", Some((12, 12))),
        ("src/main.rs?raw=1#L42", "src/main.rs", Some((42, 42))),
        ("LICENSE", "LICENSE", None),
        ("src/", "src/", None),
        ("../x", "../x", None),
        ("my%20file.pdf", "my file.pdf", None),
        ("file:///tmp/x", "/tmp/x", None),
        ("v12", "v12", None),
        ("caf%C3%A9", "café", None),
        ("src/main.rs#L12.end", "src/main.rs", None),
        ("x%23y%3F.txt", "x#y?.txt", None),
    ] {
        assert_eq!(
            Link::to(address),
            Some(Link::File(Named {
                path: path.into(),
                lines
            })),
            "{address}"
        );
    }
    for address in [
        "#goals",
        "javascript:x",
        "tel:123",
        "vscode://file/x",
        "//host/x",
        "/docs/guide",
        "%2F%2Fhost/x",
        "ftp%3Ax",
        "/tmp/x%00",
        "a%0ab",
        "...",
        "_",
        "?q=x",
    ] {
        assert_eq!(Link::to(address), None, "{address}");
    }
}

#[test]
#[cfg_attr(windows, ignore = "a path from the top begins with a drive there")]
fn a_path_does_not_take_a_piece_of_another_link() {
    let text = "src/a.rs:1 [Tab #2 /tmp/a.png] https://a.org/?x=src/c.rs b.md /tmp/end";
    assert_eq!(
        files(text),
        ["src/a.rs:1", "[Tab #2 /tmp/a.png]", "b.md", "/tmp/end"]
    );
    let links = all(text, 0);
    assert!(links.windows(2).all(|w| w[0].0.end <= w[1].0.start));
}

#[test]
fn a_line_number_cannot_start_another_link() {
    assert_eq!(files("src/a.rs#L5/b.rs"), ["src/a.rs#L5"]);
}

#[test]
fn text_files_need_a_name_before_the_dot() {
    for path in ["~/.zsh", "~/.fish", "x/.c", "src/", "LICENSE", "a.pdf"] {
        assert!(!Named::from(path).reads(), "{path}");
    }
    for path in ["a/b.RS", "plan.md"] {
        assert!(Named::from(path).reads(), "{path}");
    }
}
