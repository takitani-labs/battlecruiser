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
        ("\"../a b/plan.markdown\"", "b/plan.markdown"),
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
        ("plan.md", "plan.md"),
        ("../plan.md#goals", "../plan.md"),
        ("/tmp/my%20plan.md", "/tmp/my plan.md"),
        ("file:///tmp/plan.md", "/tmp/plan.md"),
        ("plan.md:12-20", "plan.md"),
        ("plan.md:12:4", "plan.md"),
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
        "main.rs",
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
    let text = "a.md [Image #1]\n".repeat(60_000);
    let start = crate::clock::worked();
    let found = all(&text, 1);
    assert_eq!(found.len(), 120_000);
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
