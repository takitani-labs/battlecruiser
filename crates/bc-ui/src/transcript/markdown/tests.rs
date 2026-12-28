use super::*;
use crate::transcript::document::{Checkpoint, Document, Marker, Segment, Shape};

fn web(style: &Style) -> Option<&str> {
    match style.link.as_ref()? {
        Link::Web(address) => Some(address),
        _ => None,
    }
}

const RICH: &str = r#"# Title

A **bold *and italic*** ~~word~~ with `a b` and [the docs](https://example.org).
Next line  
and a hard break.

3. one
   - two

     > in a quote

     ```rust
     let a = 1;
     ```

     | name | n |
     |:---|---:|
     | `a` | 2 |
4. next

- [ ] todo
- [x] done

---

<div>literal</div>

![photo](https://example.org/image) [later][ref] and https://a.org/a(b)).

[ref]: mailto:hello@example.org
"#;

#[test]
fn nested_blocks_and_inlines() {
    let blocks = parse(RICH);
    assert!(matches!(blocks[0].1, Block::Heading(1, _)));
    let Block::Paragraph(text) = &blocks[1].1 else {
        panic!()
    };
    assert_eq!(
        text.text,
        "A bold and italic word with a b and the docs.\nNext line\nand a hard break."
    );
    let has = |s: &str, test: fn(&Style) -> bool| {
        text.spans
            .iter()
            .any(|(r, style)| &text.text[r.clone()] == s && test(style))
    };
    assert!(has("and italic", |s| s.bold && s.italic));
    assert!(has("word", |s| s.strike));
    assert!(has("a b", |s| s.code));
    assert!(has("the docs", |s| web(s) == Some("https://example.org")));
    let Block::List(Some(3), items) = &blocks[2].1 else {
        panic!("{blocks:?}")
    };
    let Block::Item(_, outer) = &items[0] else {
        panic!()
    };
    let Block::List(None, inner) = &outer[1] else {
        panic!()
    };
    let Block::Item(_, nested) = &inner[0] else {
        panic!()
    };
    assert!(matches!(
        nested.as_slice(),
        [
            Block::Paragraph(_),
            Block::Quote(_),
            Block::Code(..),
            Block::Table(..)
        ]
    ));
    let doc = Document::parse(RICH, Checkpoint::default());
    let rows = doc.rows;
    for marker in [
        Marker::Dot,
        Marker::Number(3),
        Marker::Number(4),
        Marker::Task(false),
        Marker::Task(true),
    ] {
        assert!(rows.iter().any(|r| r.marker.as_ref() == Some(&marker)));
    }
    assert!(
        rows.iter()
            .any(|r| r.indent == 2 && r.quotes == 1 && r.text.text == "in a quote")
    );
    assert!(rows.iter().any(|r| r.indent == 2
        && matches!(r.shape, Shape::Code { .. })
        && r.text.text == "let a = 1;"));
    assert!(rows.iter().any(|r| r.indent == 2
        && matches!(&r.shape,Shape::Table{columns,..} if columns[1].1==Alignment::Right)
        && r.text.text == "a\t2"));
    assert!(rows.iter().any(|r| matches!(r.shape, Shape::Rule)));
    assert!(
        rows.iter()
            .any(|r| r.text.text.contains("<div>literal</div>"))
    );
    let last = &rows.last().unwrap().text;
    assert_eq!(last.text, "photo later and https://a.org/a(b)).");
    assert_eq!(web(&last.spans[0].1), Some("https://example.org/image"));
    assert_eq!(web(&last.spans[1].1), Some("mailto:hello@example.org"));
    assert_eq!(web(&last.spans[2].1), Some("https://a.org/a(b)"));
}

#[test]
fn links_have_safe_schemes_and_balanced_trailing_parentheses() {
    let input = r#"https://a.,;:!? "http://b" (http://c/d(e)) <https://d> https://e`code`
`https://no` [no](file:///tmp) [no](javascript:alert) [yes](mailto:a@b) <b>x</b>"#;
    let doc = Document::parse(input, Checkpoint::default());
    let text = &doc.rows[0].text;
    assert!(text.text.contains("<b>x</b>"));
    let urls: Vec<_> = text.spans.iter().filter_map(|(_, s)| web(s)).collect();
    assert_eq!(
        urls,
        [
            "https://a",
            "http://b",
            "http://c/d(e)",
            "https://d",
            "https://e",
            "https://no",
            "mailto:a@b"
        ]
    );
}

#[test]
fn the_lines_of_a_file_end_only_where_it_says_so() {
    let input =
        "---\nname: retry\nkind: plan\n---\n# Retry\n\nOne\ntwo  \nthree\n\n- four\n  five\n";
    let rows = |doc: Document| {
        let code = |row: &Segment| matches!(row.shape, Shape::Code { .. });
        let rows = doc.rows.iter();
        rows.map(|row| (row.text.text.to_string(), code(row)))
            .collect::<Vec<_>>()
    };
    let expected = [
        ("name: retry", true),
        ("kind: plan", true),
        ("Retry", false),
        ("One two\nthree", false),
        ("four five", false),
    ];
    assert_eq!(
        rows(Document::file(input)),
        expected.map(|(text, code)| (text.to_owned(), code))
    );
    let answer = rows(Document::parse(input, Checkpoint::default()));
    assert!(answer.contains(&("One\ntwo\nthree".into(), false)));
}

#[test]
fn a_document_is_a_link_also_in_code_and_under_other_words() {
    let input = "Read **docs/plan.md**, `cat a.md` and [the b](sub/b.md#x) or `https://c.org/c.md`. \
        [d.md](main.rs) [https://e.org/e.md](f.md)";
    let doc = Document::parse(input, Checkpoint::default());
    let text = &doc.rows[0].text;
    let links = text.spans.iter().filter_map(|(r, s)| {
        let link = s.link.clone()?;
        Some((&text.text[r.clone()], link, s.bold, s.code))
    });
    let file = |path: &'static str| Link::File(path.into());
    assert_eq!(
        links.collect::<Vec<_>>(),
        [
            ("docs/plan.md", file("docs/plan.md"), true, false),
            ("a.md", file("a.md"), false, true),
            ("the b", file("sub/b.md"), false, false),
            (
                "https://c.org/c.md",
                Link::Web("https://c.org/c.md".into()),
                false,
                true
            ),
            ("d.md", file("main.rs"), false, false),
            ("https://e.org/e.md", file("f.md"), false, false),
        ]
    );
}

#[test]
fn a_file_name_can_cross_the_edge_of_inline_code() {
    let doc = Document::file("`<repo>`/README.md `docs`/plan.md `cat docs/plan.md`");
    let text = &doc.rows[0].text;
    let files = text.spans.iter().filter_map(|(range, style)| {
        Some((&text.text[range.clone()], style.link.as_ref()?, style.code))
    });
    let plan = Link::File("docs/plan.md".into());
    assert_eq!(
        files.collect::<Vec<_>>(),
        [
            ("docs", &plan, true),
            ("/plan.md", &plan, false),
            ("docs/plan.md", &plan, true)
        ]
    );
}

#[test]
fn every_prefix_can_be_extended() {
    for source in [
        RICH,
        "hello\n\n```rust,ignore\n/*\n */ fn hello() {}\n```\n\nlast",
        "one\r\rtwo\r\rthree\r\nfour\r\r\nlast",
        "α\n\nβ\n\n一\n\nmore\n===\n\n    indented\n\n    again\n\nend\n",
        "intro\n\n[a][b]\n\nmore\n\nlast\n\n[b]: https://a\n\n[a][b]",
    ] {
        let mut doc = Document::default();
        for n in 0..=source.len() {
            let prefix = String::from_utf8_lossy(&source.as_bytes()[..n]);
            let whole = Document::parse(&prefix, Checkpoint::default());
            if !source.is_char_boundary(n) {
                continue;
            }
            let start = doc.start(&prefix);
            let tail = Document::parse(&prefix[start.byte..], start);
            doc.replace(start, tail);
            assert_eq!(doc.rows, whole.rows, "at {n}: {prefix}");
        }
    }
}

#[test]
fn code_with_brackets_keeps_the_checkpoint() {
    let mut source = String::from("```\nfor x in items[1:]:\n{[key]: value}\n1[key]: x\n```\n\n");
    source.push_str(&"paragraph\n\n".repeat(2000));
    let doc = Document::parse(&source, Checkpoint::default());
    source.push('x');
    let start = doc.start(&source);
    assert_eq!(doc.start(&format!("{source}\n{{[key]: value}}")), start);
    assert_eq!(&source[start.byte..], "paragraph\n\nparagraph\n\nx");
    assert_eq!(Document::parse(&source[start.byte..], start).rows.len(), 3);
    for mark in ["", "> - ", "  1. ", "* > 2) "] {
        let prefix = format!("{source}\n\n{mark}[a]");
        let doc = Document::parse(&prefix, Checkpoint::default());
        assert_eq!(doc.start(&(prefix + ": b")), Checkpoint::default());
    }
}

#[test]
fn list_items_have_a_gap_after_code_and_tables() {
    for block in ["```\n  code\n  ```", "| h |\n  |---|\n  | v |"] {
        let doc = Document::parse(&format!("- {block}\n- next\n- last"), Checkpoint::default());
        let next = doc.rows.iter().find(|r| r.text.text == "next").unwrap();
        assert!(next.gap, "{block}");
        assert!(!doc.rows.last().unwrap().gap);
    }
}

#[test]
fn restarts_near_the_end_and_bounds_hostile_input() {
    let source = "paragraph\n\n".repeat(1000);
    let doc = Document::parse(&source, Checkpoint::default());
    assert_eq!(doc.resume.row, 998);
    let deep = format!("{}done", "> ".repeat(10_000));
    let doc = Document::parse(&deep, Checkpoint::default());
    assert!(doc.rows.iter().any(|s| s.text.text.contains("done")));
    assert!(doc.rows.iter().all(|s| s.quotes <= 32));
    let text = "🦀".repeat(262_144);
    let doc = Document::parse(&text, Checkpoint::default());
    assert!(doc.rows.iter().all(|r| r.text.text.len() <= 1536));
    assert_eq!(
        doc.rows.iter().map(|r| r.text.text.len()).sum::<usize>(),
        text.len()
    );
}

#[test]
fn only_known_fences_colour_code_in_answers_and_files() {
    use crate::code::Token::{Comment, Text, Word};
    for (tag, source, expected) in [
        ("rust", "/* x\n y */", vec![Comment, Comment]),
        ("rust,ignore", "let x", vec![Word]),
        ("src/main.rs", "let x", vec![Word]),
        ("python", "\"\"\"hello\n42\"\"\"", vec![Text, Text]),
        ("", "let x", vec![]),
        ("unknown", "let x", vec![]),
    ] {
        let source = format!("```{tag}\n{source}\n```");
        for doc in [
            Document::parse(&source, Checkpoint::default()),
            Document::file(&source),
        ] {
            let mut actual = vec![];
            for row in doc.rows {
                let Shape::Code { tokens, .. } = &row.shape else {
                    panic!("{row:?}")
                };
                assert!(row.text.spans.is_empty());
                actual.extend(tokens.iter().map(|s| s.token));
            }
            assert_eq!(actual, expected, "{tag}");
        }
    }
    let doc = Document::file("---\nkey: true\n---\n\n    fn code()\n");
    assert_eq!(doc.rows.len(), 2);
    for row in doc.rows {
        assert!(matches!(&row.shape, Shape::Code { tokens, .. } if tokens.is_empty()));
    }
}

#[test]
fn an_address_in_code_stays_within_its_piece() {
    let doc = Document::file("https://a`https://b`c [`https://d`](https://elsewhere)");
    let rich = &doc.rows[0].text;
    let found = rich
        .spans
        .iter()
        .filter_map(|(r, s)| Some((&rich.text[r.clone()], web(s)?, s.code)));
    assert_eq!(
        found.collect::<Vec<_>>(),
        [
            ("https://a", "https://a", false),
            ("https://b", "https://b", true),
            ("https://d", "https://elsewhere", true)
        ]
    );
    let url = format!("https://example.com/{}", "a".repeat(3000));
    let doc = Document::file(&url);
    assert!(doc.rows.len() > 1);
    for row in doc.rows {
        let style = &row.text.spans[0].1;
        assert!(style.literal);
        assert_eq!(web(style), Some(url.as_str()));
    }
}

#[test]
fn bare_names_need_inline_code_and_labels_keep_their_destinations() {
    let input = "main.rs `main.rs:2` src/a.rs `dir/` dir/ [src/x.rs](other.go) \
                 [`a.rs`](https://example.org) ![image](a.png) [src/b.rs](#nothing) [https://a.org](#x)\n\n\
                 ~~~\nsrc/a.rs\n~~~\n\n    src/a.rs";
    let doc = Document::parse(input, Checkpoint::default());
    let rich = &doc.rows[0].text;
    let links = rich
        .spans
        .iter()
        .filter_map(|(r, s)| Some((&rich.text[r.clone()], s.link.clone()?)));
    assert_eq!(
        links.collect::<Vec<_>>(),
        [
            ("main.rs:2", Link::to("main.rs:2").unwrap()),
            ("src/a.rs", Link::File("src/a.rs".into())),
            ("dir/", Link::File("dir/".into())),
            ("src/x.rs", Link::File("other.go".into())),
            ("a.rs", Link::Web("https://example.org".into())),
            ("image", Link::File("a.png".into())),
            ("src/b.rs", Link::File("src/b.rs".into())),
            ("https://a.org", Link::Web("https://a.org".into())),
        ]
    );
    for row in &doc.rows[1..] {
        assert!(matches!(row.shape, Shape::Code { .. }));
        assert!(row.text.spans.is_empty());
    }
}
